//! SketchyBar ring body: one ring per provider.
//!
//! Opt-in via `SHOWY_QUOTA_SKETCHYBAR_BODY=ring` (default `rows`, whose
//! behaviour, output, and tests are unchanged). The ring shows the provider’s
//! longest positional window; shorter windows are horizontal bars under the
//! label, shortest first. Equal-length positional windows are breakdown parts
//! of the ring’s own window (Cursor’s Cursor / Third Party split): they draw
//! as normal bars with no pace knob.
//!
//! Extra windows (`extraRateWindows`) are additional limits — model
//! sub-limits, other plans, overage — never copies of the positional slots,
//! so they never replace or hide one. They draw only when
//! `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` selects them, as bars after the
//! positional bars in the provider’s own unit. A provider whose extras are
//! its model pools (`codexbar::extras_are_model_pools`, today Antigravity)
//! is the one exception: its positional slots mix model families, so it draws
//! one pool unit per family (`render::extra_families`; Antigravity: G =
//! Gemini, C = Claude + GPT).
//!
//! A pace value is the percent of time left in the window, computed from the
//! same reset/window math as the rows’ elapsed markers — only windows with a
//! usable reset carry one.

use crate::cache::MISSING_AGE_SECONDS;
use crate::codexbar::{
    extras_are_model_pools, is_errored, is_renderable, NamedWindow, ProviderRecord,
};
use crate::config::RenderConfig;
use crate::metrics::{
    error_kind, prepare_records, sanitize_error_message, ErrorKind, PreparedProvider,
    PresentedWindow,
};
use crate::providers::display_name;
use crate::render::{
    extra_families, family_label, format_countdown, window_not_started, RenderError,
};
use crate::reset::{epoch_clock, minutes_until_epoch, reset_clock};
use crate::sketchybar::{sanitize_field, sort_records, SketchybarOptions};

/// One window in a ring unit: the ring itself or one bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingWindow {
    pub policy: crate::config::ThresholdPolicy,
    pub(crate) severity: crate::palette::Severity,
    /// Window name (`Weekly`, `Session`, `Total`, …).
    pub title: String,
    /// Window length in minutes, when CodexBar reports it.
    pub minutes: Option<i64>,
    /// Remaining quota percent, 0–100.
    pub remaining: i64,
    /// Percent of time left in the window. `None` draws no pace tick/knob.
    pub expected: Option<i64>,
    /// Raw reset string (`resetsAt // resetDescription // ""`).
    pub reset: String,
    /// Parsed once during native window preparation.
    pub minutes_until_reset: Option<i64>,
    /// Popup reset column (`2h 40m`, `idle`, `?`); the header says "resets in".
    pub reset_text: String,
    /// A part of the ring’s own window rather than a shorter window: no pace.
    pub breakdown: bool,
    /// CodexBar sent a placeholder (`usageKnown: false`): an empty track with
    /// no pace, never a full gauge, and `?` where the percent would go.
    pub unknown: bool,
    /// A shorter window that cannot be used because the ring or a longer bar
    /// is empty: drawn at the dim shade with no pace.
    pub blocked: bool,
    /// A window CodexBar no longer sends, kept by the fetcher: when it was
    /// last measured. Drawn grey with no pace, never blocked.
    pub last_known_at: Option<i64>,
}

/// A provider CodexBar could not measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingError {
    /// Strip label: `auth`, `net`, or the configured error glyph.
    pub kind_label: String,
    /// Sanitized `error.message`; empty when CodexBar withheld quota silently.
    pub message: String,
    /// Last-known ring-window remaining percent, when the cache kept usage.
    pub last_remaining: Option<i64>,
    /// Last-known usage clock (`HH:MM`), from `usage.updatedAt`.
    pub last_at: Option<String>,
}

/// A live provider whose status page reports an incident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingIncident {
    pub indicator: String,
    pub description: String,
    pub url: String,
}

/// Banked rate-limit resets: Codex `usage.codexResetCredits`, or the generic
/// `Limit Reset Credits` detail row CodexBar emits for Claude and Grok.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingBanked {
    pub count: i64,
    pub note: String,
}

/// One ring on the strip: `provider`, an Antigravity pool (`antigravity.g`),
/// or a selected extra window drawn as its own unit (`cursor.p0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingUnit {
    /// Item id segment: the provider, an Antigravity pool (`antigravity.g`),
    /// or a selected extra window's own unit (`cursor.p0`).
    pub unit: String,
    pub provider: String,
    pub title: String,
    /// Pool letter badge (`G` / `C`); none when [`Self::logo`] replaces it.
    pub pool: Option<char>,
    /// The pool's own name (`Gemini`, `Claude + GPT`, `Grok Bot`) when the
    /// unit is a model pool rather than the provider's main windows.
    pub pool_name: Option<String>,
    /// CodexBar icon id drawn in place of the provider's logo (`grok`), from
    /// a `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` entry's `@id`.
    pub logo: Option<String>,
    pub ring: RingWindow,
    /// Shorter windows, shortest first; at most two (three slots exist).
    pub bars: Vec<RingWindow>,
    /// Strip countdown label: the shortest window’s countdown, or, when that
    /// window is blocked, `↻` plus the refill of the window that blocks it.
    pub label: String,
    /// The label without its stale or severity glyph: the countdown, with
    /// the refill glyph when it counts to a blocking window's refill; the
    /// error kind for an errored unit.
    pub countdown: String,
    /// Countdown minutes behind the label, when the reset parses.
    pub label_minutes: Option<i64>,
    pub time_warn_minutes: i64,
    /// Title of the window the label counts down to.
    pub shortest_title: String,
    /// Grey note under the popup rows.
    pub note: String,
    /// Widest popup row name; the popup columns align to it (minimum 6).
    pub name_width: usize,
    /// Whole-strip or per-provider staleness: grey, no pace, never blocked.
    pub stale: bool,
    /// This provider’s own slice is stale (the cache itself is not): the
    /// label carries the stale glyph in the warning colour.
    pub stale_mark: bool,
    /// Popup row for a stale unit: the data age and last refresh clock. Set
    /// by [`apply_stale_ages`].
    pub stale_note: Option<String>,
    pub error: Option<RingError>,
    pub incident: Option<RingIncident>,
    pub banked: Option<RingBanked>,
}

impl RingUnit {
    /// The status indicator the rows carry (`none` without an incident).
    pub fn status(&self) -> &str {
        self.incident
            .as_ref()
            .map_or("none", |incident| incident.indicator.as_str())
    }
}

/// Prefix of a label that counts to the refill of a blocking window.
pub const REFILL_GLYPH: &str = "↻";

/// Per-tick numbers every window assembly needs.
#[derive(Debug, Clone, Copy)]
struct TickCtx {
    now_epoch: i64,
    stale: bool,
    stale_mark: bool,
}

/// The ring units for one tick, in pill order. Filters and sorts providers
/// exactly like the rows path; only the per-provider assembly differs.
pub fn ring_units(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    options: SketchybarOptions,
) -> Result<Vec<RingUnit>, RenderError> {
    let prepared = prepare_records(payload, config, now_epoch, options.bar_width, false)?;
    Ok(ring_units_prepared(
        &prepared.records,
        config,
        now_epoch,
        options,
    ))
}

/// Assemble rings without parsing or filtering the state payload again.
pub(crate) fn ring_units_prepared(
    prepared: &[PreparedProvider],
    config: &RenderConfig,
    now_epoch: i64,
    options: SketchybarOptions,
) -> Vec<RingUnit> {
    let mut visible: Vec<&PreparedProvider> = prepared
        .iter()
        .filter(|prepared| is_renderable(&prepared.record) || is_errored(&prepared.record))
        .collect();
    {
        let mut records: Vec<&ProviderRecord> =
            visible.iter().map(|prepared| &prepared.record).collect();
        sort_records(&mut records, config);
        let order: Vec<String> = records
            .iter()
            .map(|record| record.provider.clone())
            .collect();
        visible.sort_by_key(|prepared| {
            order
                .iter()
                .position(|provider| provider == &prepared.record.provider)
                .unwrap_or(usize::MAX)
        });
    }
    let mut units = Vec::new();
    for prepared in visible {
        units.extend(provider_units(prepared, config, now_epoch, &options));
    }
    units
}

fn provider_units(
    prepared: &PreparedProvider,
    config: &RenderConfig,
    now_epoch: i64,
    options: &SketchybarOptions,
) -> Vec<RingUnit> {
    let record = &prepared.record;
    let stale = options.stale_for(&record.provider);
    let stale_mark = stale && !options.stale;
    if is_errored(record) {
        return vec![error_unit(prepared, config, now_epoch, stale)];
    }
    let tick = TickCtx {
        now_epoch,
        stale,
        stale_mark,
    };
    if extras_are_model_pools(&record.provider) {
        let pools = pool_units(prepared, config, tick);
        if !pools.is_empty() {
            return pools;
        }
    }
    let mut windows = positional_windows(prepared);
    // A selected extra is a bar of the provider's unit while one of the
    // unit's three places (the ring and two bars) is free; positional
    // windows take them first. Otherwise, or when its entry names a logo, it
    // draws as its own unit beside the provider's. The choice depends on the
    // window count and the setting only, never on resets.
    let mut own: Vec<(RawWindow, String, Option<String>)> = Vec::new();
    if let Some(usage) = record.usage.as_ref() {
        for selected in config.selected_extras(&record.provider, &usage.extra_rate_windows) {
            let Some(raw) = extra_window(prepared, selected.window) else {
                continue;
            };
            if selected.logo.is_none() && windows.len() < UNIT_WINDOWS {
                windows.push(raw);
            } else {
                let title = selected
                    .window
                    .title
                    .as_deref()
                    .map(sanitize_field)
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| raw.title.clone());
                own.push((raw, title, selected.logo));
            }
        }
    }
    let provider_name = display_name(&record.provider);
    let mut units = vec![family_unit(
        &record.provider,
        &provider_name,
        None,
        windows,
        prepared,
        config,
        tick,
    )];
    for (index, (mut raw, title, logo)) in own.into_iter().enumerate() {
        // Its own unit's ring, not an extra beside other windows.
        raw.extra = false;
        // A kept window is this unit's whole data: the unit is stale, with
        // the stale glyph and its own age, while the provider's unit is not.
        let last_known_at = raw.last_known_at;
        let own_tick = match last_known_at {
            Some(_) => TickCtx {
                stale: true,
                stale_mark: !options.stale,
                ..tick
            },
            None => tick,
        };
        let mut unit = family_unit(
            &format!("{}.p{index}", record.provider),
            &format!("{provider_name} · {title}"),
            logo.is_none().then(|| family_label(Some(&title))),
            vec![raw],
            prepared,
            config,
            own_tick,
        );
        unit.pool_name = Some(title);
        unit.logo = logo;
        // Banked resets belong to the provider's main limit.
        unit.banked = None;
        if let Some(at) = last_known_at {
            unit.stale_note = Some(last_known_note(
                at,
                now_epoch,
                config.reset_description_timezone_offset_minutes,
            ));
        }
        units.push(unit);
    }
    units
}

/// Popup row for a window CodexBar no longer sends.
fn last_known_note(at: i64, now_epoch: i64, tz: Option<i16>) -> String {
    let ago = friendly_duration((now_epoch - at).max(0) / 60);
    let when = match epoch_clock(at, tz) {
        Some(clock) => format!("{ago} ago ({clock})"),
        None => format!("{ago} ago"),
    };
    format!("CodexBar stopped sending this window; last measured {when}. These are the last known values.")
}

/// The ring and its two bars: the windows one unit can draw.
const UNIT_WINDOWS: usize = 3;

/// A selected extra window as a bar of its provider’s unit.
fn extra_window(prepared: &PreparedProvider, extra: &NamedWindow) -> Option<RawWindow> {
    extra.window.as_ref()?.used_percent?;
    let facts = prepared.extra(extra)?;
    Some(RawWindow::new(
        facts,
        extra.usage_known == Some(false),
        true,
    ))
}

/// Positional windows with a numeric measurement, in original slot order.
fn positional_windows(prepared: &PreparedProvider) -> Vec<RawWindow> {
    prepared
        .positional
        .iter()
        .flatten()
        .map(|&index| &prepared.windows[index])
        .filter(|window| window.usage_known)
        .map(|window| RawWindow::new(window, false, false))
        .collect()
}

struct RawWindow {
    title: String,
    minutes: Option<i64>,
    remaining: i64,
    reset: String,
    reset_minutes: Option<i64>,
    expected: Option<i64>,
    policy: crate::config::ThresholdPolicy,
    severity: crate::palette::Severity,
    unknown: bool,
    extra: bool,
    last_known_at: Option<i64>,
}

impl RawWindow {
    fn new(facts: &PresentedWindow, unknown: bool, extra: bool) -> Self {
        Self {
            title: facts.ring_label.clone(),
            minutes: facts.ring_minutes,
            remaining: i64::from(facts.remaining_percent.unwrap_or(0)),
            reset: facts.reset.clone(),
            reset_minutes: facts.ring_reset_minutes,
            expected: facts
                .ring_timing
                .time_left_fraction
                .map(|fraction| (fraction * 100.0).round() as i64),
            policy: facts.policy,
            unknown,
            severity: facts.severity.unwrap_or_else(|| facts.policy.severity(0)),
            extra,
            last_known_at: facts.last_known_at,
        }
    }
}

fn family_unit(
    unit: &str,
    title: &str,
    pool: Option<char>,
    raws: Vec<RawWindow>,
    prepared: &PreparedProvider,
    config: &RenderConfig,
    tick: TickCtx,
) -> RingUnit {
    let record = &prepared.record;
    // Extras follow the positional windows; with no positional window at all
    // (not renderable in practice) they stand in as the unit’s own windows.
    let (raws, extra_raws): (Vec<RawWindow>, Vec<RawWindow>) =
        raws.into_iter().partition(|raw| !raw.extra);
    let (raws, extra_raws) = if raws.is_empty() {
        (extra_raws, Vec::new())
    } else {
        (raws, extra_raws)
    };
    // The ring is the longest window; ties keep slot order. Bars are the
    // rest, shortest first; windows as long as the ring are breakdown parts.
    let ring_index = (0..raws.len()).max_by(|&a, &b| {
        raws[a]
            .minutes
            .cmp(&raws[b].minutes)
            .then_with(|| b.cmp(&a))
    });
    let mut order: Vec<usize> = (0..raws.len()).collect();
    order.sort_by(|&a, &b| {
        raws[a]
            .minutes
            .cmp(&raws[b].minutes)
            .then_with(|| a.cmp(&b))
    });
    let ring_minutes = ring_index.and_then(|index| raws.get(index).and_then(|raw| raw.minutes));
    // Every shorter window, before the two-bar display cap: a window the
    // strip cannot show (Antigravity can carry more) still blocks the ones
    // it can.
    let mut all_bars: Vec<RingWindow> = order
        .into_iter()
        .filter(|index| Some(*index) != ring_index)
        .map(|index| {
            let breakdown = raws[index].minutes == ring_minutes;
            assemble(&raws[index], breakdown, tick)
        })
        .collect();
    // A lone window draws the ring only; a missing window draws nothing.
    let ring = match ring_index.and_then(|index| raws.get(index)) {
        Some(raw) => assemble(raw, false, tick),
        None => RingWindow {
            policy: config.policy(&record.provider, "", None),
            severity: config.policy(&record.provider, "", None).severity(0),
            title: String::new(),
            minutes: None,
            remaining: 0,
            expected: None,
            reset: String::new(),
            minutes_until_reset: None,
            reset_text: "idle".into(),
            breakdown: false,
            unknown: false,
            blocked: false,
            last_known_at: None,
        },
    };
    // Last-known data never claims a live empty window.
    let ring_empty = ring.remaining == 0 && !ring.unknown && ring.last_known_at.is_none();
    // A bar is blocked when the ring or a longer bar (later: bars run
    // shortest first) is empty. Breakdown parts neither block nor dim: they
    // are the ring's own window. Stale data never claims a blocked state.
    if !tick.stale {
        for index in 0..all_bars.len() {
            // Breakdown parts and kept windows (old data) are never blocked.
            if all_bars[index].breakdown || all_bars[index].last_known_at.is_some() {
                continue;
            }
            let blocked = ring_empty || all_bars[index + 1..].iter().any(blocks);
            if blocked {
                all_bars[index].blocked = true;
                all_bars[index].expected = None;
            }
        }
    }
    // A selected extra is a separate limit, so it never blocks anything. The
    // ring, or an empty positional bar longer than the extra, blocks it.
    let mut extra_bars: Vec<RingWindow> = extra_raws
        .iter()
        .map(|raw| assemble(raw, false, tick))
        .collect();
    if !tick.stale {
        for bar in extra_bars
            .iter_mut()
            .filter(|bar| bar.last_known_at.is_none())
        {
            let longer_empty = all_bars.iter().any(|positional| {
                blocks(positional)
                    && positional
                        .minutes
                        .zip(bar.minutes)
                        .is_some_and(|(positional, extra)| positional > extra)
            });
            if ring_empty || longer_empty {
                bar.blocked = true;
                bar.expected = None;
            }
        }
    }
    // The label counts to the shortest window. When that window is blocked,
    // it counts to the latest refill among the windows that block it, marked
    // with the refill glyph so the change of meaning is visible. The refill
    // uses the short form (`18h`, `6d`) so it fits the label slot; the popup
    // keeps the exact time. A blocker whose reset does not parse still marks
    // the label (`↻?`): falling back to the blocked window's own countdown
    // would read as "usable then".
    let shortest = all_bars.first().unwrap_or(&ring);
    let refill: Option<(&RingWindow, Option<i64>)> = if shortest.blocked {
        let blockers: Vec<&RingWindow> = std::iter::once(&ring)
            .filter(|_| ring_empty)
            .chain(all_bars[1..].iter().filter(|bar| blocks(bar)))
            .collect();
        blockers
            .iter()
            .filter_map(|window| {
                window
                    .minutes_until_reset
                    .map(|minutes| (*window, Some(minutes)))
            })
            .max_by_key(|(_, minutes)| *minutes)
            .or_else(|| blockers.first().map(|window| (*window, None)))
    } else {
        None
    };
    let (counted, countdown_text, label_minutes) = match refill {
        Some((window, Some(minutes))) => (window, short_age(minutes * 60), Some(minutes)),
        Some((window, None)) => (window, "?".to_owned(), None),
        None => {
            let (text, minutes) = countdown(shortest);
            (shortest, text, minutes)
        }
    };
    let shortest_title = counted.title.clone();
    let time_warn_minutes = counted.policy.time;
    let refill_glyph = if refill.is_some() { REFILL_GLYPH } else { "" };
    let label = if tick.stale_mark {
        format!("{}{countdown_text}", config.stale_glyph)
    } else if config.severity_glyphs && !tick.stale {
        format!(
            "{}{refill_glyph}{countdown_text}",
            counted.severity.marker()
        )
    } else {
        format!("{refill_glyph}{countdown_text}")
    };
    // Positional bars first; selected extras fill what the two-bar cap leaves.
    let bars: Vec<RingWindow> = all_bars
        .iter()
        .chain(&extra_bars)
        .take(2)
        .cloned()
        .collect();
    let note = unit_note(
        &countdown_text,
        &shortest_title,
        ring_empty,
        refill.is_some(),
        bars.iter().any(|bar| bar.blocked),
        // The label counts positional windows only, so a selected extra's bar
        // never makes it "the bar" of the note.
        !all_bars.is_empty(),
    );
    let name_width = std::iter::once(ring.title.len())
        .chain(bars.iter().map(|bar| bar.title.len()))
        .max()
        .unwrap_or(0)
        .max(6);

    RingUnit {
        unit: unit.to_owned(),
        provider: record.provider.clone(),
        title: title.to_owned(),
        pool,
        pool_name: None,
        logo: None,
        ring,
        bars,
        label,
        countdown: format!("{refill_glyph}{countdown_text}"),
        label_minutes,
        time_warn_minutes,
        shortest_title,
        note,
        name_width,
        stale: tick.stale,
        stale_mark: tick.stale_mark,
        stale_note: None,
        error: None,
        incident: incident_for(prepared),
        banked: banked_for(prepared, tick.now_epoch),
    }
}

/// An empty, known, time-window bar (not a breakdown part) blocks every
/// shorter window.
fn blocks(window: &RingWindow) -> bool {
    !window.breakdown && !window.unknown && window.last_known_at.is_none() && window.remaining == 0
}

/// Fill each stale unit's popup row: `whole_age` (seconds) for a stale
/// cache, the provider's own slice age for a stale-marked unit. Errored
/// units keep their error rows instead.
pub fn apply_stale_ages(
    units: &mut [RingUnit],
    whole_age: Option<i64>,
    provider_ages: &[(String, i64)],
    now_epoch: i64,
    tz: Option<i16>,
) {
    // A unit that already has its own row (a kept extra window) keeps it.
    for unit in units
        .iter_mut()
        .filter(|unit| unit.stale && unit.error.is_none() && unit.stale_note.is_none())
    {
        let age = if unit.stale_mark {
            provider_ages
                .iter()
                .find(|(provider, _)| provider == &unit.provider)
                .map(|(_, age)| *age)
        } else {
            whole_age
        };
        // The sentinel means "no readable mtime": there is no age to report.
        let Some(age) = age.filter(|age| (0..MISSING_AGE_SECONDS).contains(age)) else {
            continue;
        };
        let ago = friendly_duration(age / 60);
        unit.stale_note = Some(match epoch_clock(now_epoch - age, tz) {
            Some(clock) => {
                format!("Last refresh {ago} ago ({clock}). These are the last known values.")
            }
            None => format!("Last refresh {ago} ago. These are the last known values."),
        });
    }
}

/// `25m` / `3h` / `2d`: a data age short enough for the strip.
pub fn short_age(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 1440 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}d", minutes / 1440)
    }
}

fn assemble(raw: &RawWindow, breakdown: bool, tick: TickCtx) -> RingWindow {
    let expected = if tick.stale || breakdown || raw.unknown || raw.last_known_at.is_some() {
        None
    } else {
        raw.expected
    };
    RingWindow {
        policy: raw.policy,
        severity: raw.severity,
        title: sanitize_field(&raw.title),
        minutes: raw.minutes,
        remaining: raw.remaining,
        expected,
        reset: raw.reset.clone(),
        minutes_until_reset: raw.reset_minutes,
        reset_text: match raw.reset_minutes {
            Some(minutes) => friendly_duration(minutes),
            None if raw.reset.is_empty() => "idle".into(),
            None => "?".into(),
        },
        breakdown,
        unknown: raw.unknown,
        blocked: false,
        last_known_at: raw.last_known_at,
    }
}

fn countdown(window: &RingWindow) -> (String, Option<i64>) {
    match window.minutes_until_reset {
        Some(minutes) => (format_countdown(minutes), Some(minutes)),
        None if window_not_started(Some(window.reset.as_str()), window.remaining) => {
            ("idle".into(), None)
        }
        None => ("?".into(), None),
    }
}

fn unit_note(
    countdown: &str,
    counted_title: &str,
    ring_empty: bool,
    refill: bool,
    dim_bars: bool,
    has_bars: bool,
) -> String {
    if countdown == "idle" {
        return format!("idle = the {counted_title} window has not started");
    }
    // Short enough for the popup: SketchyBar clips a long note at its edge.
    // The refill clause already names the empty window, so it replaces the
    // "empty ring" clause rather than joining it.
    let mut parts: Vec<String> = Vec::new();
    if refill {
        // A fallback slot name (`Secondary`) reads like an account without
        // the word "window".
        let window = if matches!(counted_title, "Primary" | "Secondary" | "Tertiary") {
            format!("the {counted_title} window")
        } else {
            counted_title.to_owned()
        };
        parts.push(format!(
            "{REFILL_GLYPH}{countdown} = until {window} refills"
        ));
    } else if ring_empty && !has_bars {
        parts.push(format!(
            "empty ring = pool empty · {countdown} = until it refills"
        ));
    } else if has_bars {
        parts.push(format!("{countdown} = time until the bar resets"));
    } else {
        parts.push(format!("{countdown} = time until the ring resets"));
    }
    if dim_bars {
        parts.push("dim bar = blocked".into());
    }
    parts.join(" · ")
}

/// One unit per model family of a model-pool provider, from
/// [`extra_families`]. A family with no measured window draws nothing. The
/// family letter is the `ring.marker.badge` and the item id suffix
/// (`antigravity.g`).
fn pool_units(prepared: &PreparedProvider, config: &RenderConfig, tick: TickCtx) -> Vec<RingUnit> {
    let record = &prepared.record;
    let Some(usage) = record.usage.as_ref() else {
        return Vec::new();
    };
    let provider_name = display_name(&record.provider);
    extra_families(&record.provider, &usage.extra_rate_windows)
        .into_iter()
        .filter(|family| !family.windows.is_empty())
        .map(|family| {
            let windows = family
                .windows
                .iter()
                .filter_map(|extra| {
                    extra.window.as_ref()?.used_percent?;
                    let facts = prepared.extra(extra)?;
                    let mut raw = RawWindow::new(facts, extra.usage_known == Some(false), false);
                    // Untitled extras still name their family.
                    raw.title = extra
                        .title
                        .as_deref()
                        .map(sanitize_field)
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| family.title.to_owned());
                    Some(raw)
                })
                .collect();
            let pool = family_label(Some(family.title));
            let mut unit = family_unit(
                &format!("{}.{}", record.provider, pool.to_ascii_lowercase()),
                &format!("{provider_name} · {pool} = {} pool", family.title),
                Some(pool),
                windows,
                prepared,
                config,
                tick,
            );
            unit.pool_name = Some(family.title.to_owned());
            unit
        })
        .collect()
}

fn error_unit(
    prepared: &PreparedProvider,
    config: &RenderConfig,
    now_epoch: i64,
    stale: bool,
) -> RingUnit {
    let record = &prepared.record;
    let message = record
        .error
        .as_ref()
        .map(sanitize_error_message)
        .unwrap_or_default();
    let kind_label = if message.is_empty() {
        config.error_glyph.clone()
    } else {
        match error_kind(&message) {
            ErrorKind::Auth | ErrorKind::Cookies => "auth".into(),
            ErrorKind::Network => "net".into(),
            ErrorKind::Unknown => config.error_glyph.clone(),
        }
    };
    // The fetch keeps the previous cache’s usage beside a fresh error, so an
    // errored provider can still show its last-known arc, dimmed grey. The
    // arc is the longest window’s, like the live ring; ties keep slot order
    // (`max_by_key` returns the last maximum, hence the reversed walk).
    let last_remaining = prepared
        .positional
        .iter()
        .flatten()
        .map(|&index| &prepared.windows[index])
        .filter(|window| window.usage_known)
        .rev()
        .max_by_key(|window| window.window_minutes)
        .and_then(|window| window.remaining_percent)
        .map(i64::from);
    let last_at = last_remaining.and_then(|_| {
        record
            .usage
            .as_ref()
            .and_then(|usage| usage.updated_at.as_deref())
            .and_then(|at| {
                reset_clock(
                    at,
                    now_epoch,
                    config.reset_description_timezone_offset_minutes,
                )
            })
    });
    let note = match (last_remaining, &last_at) {
        (Some(remaining), Some(at)) => format!("last known {remaining}% at {at}"),
        (Some(remaining), None) => format!("last known {remaining}%"),
        _ => "no quota data · click opens CodexBar".into(),
    };
    RingUnit {
        unit: record.provider.clone(),
        provider: record.provider.clone(),
        title: display_name(&record.provider),
        pool: None,
        pool_name: None,
        logo: None,
        ring: RingWindow {
            policy: config.policy(&record.provider, "", None),
            severity: config
                .policy(&record.provider, "", None)
                .severity(last_remaining.unwrap_or(0) as i32),
            title: String::new(),
            minutes: None,
            remaining: last_remaining.unwrap_or(0),
            expected: None,
            reset: String::new(),
            minutes_until_reset: None,
            reset_text: "idle".into(),
            breakdown: false,
            unknown: false,
            blocked: false,
            last_known_at: None,
        },
        bars: Vec::new(),
        label: kind_label.clone(),
        countdown: kind_label.clone(),
        label_minutes: None,
        time_warn_minutes: config.policy(&record.provider, "", None).time,
        shortest_title: String::new(),
        note,
        name_width: 6,
        stale,
        stale_mark: false,
        stale_note: None,
        error: Some(RingError {
            kind_label,
            message,
            last_remaining,
            last_at,
        }),
        incident: incident_for(prepared),
        banked: None,
    }
}

/// Surface-specific incident text from the shared normalized metadata.
fn incident_for(prepared: &PreparedProvider) -> Option<RingIncident> {
    let status = prepared.status.as_ref()?;
    Some(RingIncident {
        indicator: status.indicator.clone(),
        description: status
            .description
            .clone()
            .unwrap_or_else(|| status.indicator.clone()),
        url: status.url.clone().unwrap_or_default(),
    })
}

/// CodexBar's label for the reset-inventory row in `usage.details`.
const RESET_CREDITS_DETAIL_LABEL: &str = "Limit Reset Credits";

fn banked_for(prepared: &PreparedProvider, now_epoch: i64) -> Option<RingBanked> {
    match prepared.extras.banked_resets.as_ref() {
        Some(credits) => codex_banked(credits, now_epoch),
        None => detail_banked(&prepared.extras.details),
    }
}

/// Claude and Grok carry no structured inventory in CLI/serve JSON; CodexBar
/// renders it as a `details` row (`value` "N available", `secondaryValue`
/// "Expires …" formatted at fetch time), so the expiry is shown verbatim.
fn detail_banked(details: &[crate::metrics::DetailFacts]) -> Option<RingBanked> {
    let row = details
        .iter()
        .find(|row| row.label == RESET_CREDITS_DETAIL_LABEL)?;
    let count = row.value.split_whitespace().next()?.parse::<i64>().ok()?;
    if count <= 0 {
        return None;
    }
    let plural = if count == 1 { "reset" } else { "resets" };
    let expiry = row.secondary_value.as_deref();
    let note = match expiry {
        Some(expiry) => match expiry.strip_prefix("Expires ") {
            Some(when) => format!("{count} free {plural} banked · next expires {when}"),
            None => format!("{count} free {plural} banked · {expiry}"),
        },
        None => format!("{count} free {plural} banked"),
    };
    Some(RingBanked { count, note })
}

fn codex_banked(credits: &crate::metrics::BankedResets, now_epoch: i64) -> Option<RingBanked> {
    let count = credits.available_count;
    if count <= 0 {
        return None;
    }
    let plural = if count == 1 { "reset" } else { "resets" };
    let next = credits
        .soonest_expires_at
        .and_then(|epoch| minutes_until_epoch(epoch, now_epoch).map(|minutes| (minutes, epoch)));
    let note = match next {
        Some((minutes, expires)) => match expiry_day(expires) {
            Some(day) => format!(
                "{count} free {plural} banked · next expires in {} ({day})",
                friendly_duration(minutes),
            ),
            None => format!(
                "{count} free {plural} banked · next expires in {}",
                friendly_duration(minutes),
            ),
        },
        None => format!("{count} free {plural} banked"),
    };
    Some(RingBanked { count, note })
}

/// UTC calendar day of the already parsed credit expiry.
fn expiry_day(epoch: i64) -> Option<String> {
    let date = time::OffsetDateTime::from_unix_timestamp(epoch)
        .ok()?
        .date();
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    Some(format!(
        "{} {}",
        date.day(),
        MONTHS
            .get(date.month() as usize - 1)
            .copied()
            .unwrap_or("?")
    ))
}

/// `2h 40m` / `6d 11h`, the popup duration shape.
pub(crate) fn friendly_duration(minutes: i64) -> String {
    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 1440 {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    } else {
        format!("{}d {}h", minutes / 1440, minutes % 1440 / 60)
    }
}

/// `30d` / `7d` / `5h` window-length labels.
pub(crate) fn friendly_length(minutes: Option<i64>) -> String {
    match minutes {
        Some(minutes) if minutes > 0 && minutes % 1440 == 0 => format!("{}d", minutes / 1440),
        Some(minutes) if minutes > 0 && minutes % 60 == 0 => format!("{}h", minutes / 60),
        Some(minutes) if minutes > 0 => format!("{minutes}m"),
        _ => "?".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_786_118_400; // 2026-08-07T16:00:00Z

    fn config() -> RenderConfig {
        RenderConfig::default()
    }

    fn utc_config() -> RenderConfig {
        RenderConfig {
            reset_description_timezone_offset_minutes: Some(0),
            ..Default::default()
        }
    }

    fn options() -> SketchybarOptions<'static> {
        SketchybarOptions {
            stale: false,
            degraded_cli: false,
            bar_width: 80,
            stale_providers: &[],
        }
    }

    fn units(payload: &str) -> Vec<RingUnit> {
        ring_units(payload.as_bytes(), &config(), NOW, options()).expect("units")
    }

    fn reset_at(minutes_from_now: i64) -> String {
        time::OffsetDateTime::from_unix_timestamp(NOW + minutes_from_now * 60)
            .expect("epoch")
            .format(time::macros::format_description!(
                "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
            ))
            .expect("format")
    }

    #[test]
    fn the_ring_is_the_longest_window_and_bars_run_shortest_first() {
        let payload = format!(
            r#"[{{"provider":"commandcode","usage":{{
                "primary":{{"usedPercent":0.0,"windowMinutes":300}},
                "secondary":{{"usedPercent":45.0,"resetsAt":"{}","windowMinutes":10080}},
                "tertiary":{{"usedPercent":52.0,"resetsAt":"{}","windowMinutes":43200}}}}}}]"#,
            reset_at(160),
            reset_at(20_000)
        );
        let units = units(&payload);
        assert_eq!(units.len(), 1);
        let unit = &units[0];
        assert_eq!(unit.unit, "commandcode");
        assert_eq!(unit.ring.minutes, Some(43200));
        assert_eq!(unit.ring.remaining, 48);
        assert_eq!(unit.bars.len(), 2);
        assert_eq!(unit.bars[0].minutes, Some(300));
        assert_eq!(unit.bars[1].minutes, Some(10080));
        assert!(!unit.bars.iter().any(|bar| bar.breakdown));
        // The label counts down to the shortest window, which never started.
        assert_eq!(unit.label, "idle");
    }

    #[test]
    fn a_missing_window_draws_nothing_and_the_label_stays_centred() {
        let payload = format!(
            r#"[{{"provider":"codex","usage":{{
                "primary":{{}},
                "secondary":{{"usedPercent":30.0,"resetsAt":"{}","windowMinutes":10080}},
                "tertiary":{{}}}}}}]"#,
            reset_at(9349)
        );
        let units = units(&payload);
        assert_eq!(units.len(), 1);
        assert!(units[0].bars.is_empty());
        assert_eq!(units[0].ring.minutes, Some(10080));
        assert_eq!(units[0].ring.remaining, 70);
    }

    #[test]
    fn equal_length_windows_are_breakdown_parts_with_no_pace() {
        let payload = format!(
            r#"[{{"provider":"cursor","usage":{{
                "primary":{{"usedPercent":43.0,"resetsAt":"{}","windowMinutes":43200}},
                "secondary":{{"usedPercent":45.0,"resetsAt":"{}","windowMinutes":43200}},
                "tertiary":{{"usedPercent":41.0,"resetsAt":"{}","windowMinutes":43200}}}}}}]"#,
            reset_at(20_000),
            reset_at(20_000),
            reset_at(20_000)
        );
        let units = units(&payload);
        assert_eq!(units.len(), 1);
        let unit = &units[0];
        assert_eq!(unit.ring.title, "Primary");
        assert_eq!(unit.bars.len(), 2);
        assert!(unit.bars.iter().all(|bar| bar.breakdown));
        assert!(unit.bars.iter().all(|bar| bar.expected.is_none()));
        assert!(unit.ring.expected.is_some());
    }

    #[test]
    fn antigravity_draws_one_unit_per_pool() {
        let payload = format!(
            r#"[{{"provider":"antigravity","usage":{{
                "primary":{{"usedPercent":87.0,"resetsAt":"{}","windowMinutes":300}},
                "secondary":{{"usedPercent":100.0,"resetsAt":"{}","windowMinutes":10080}},
                "extraRateWindows":[
                    {{"id":"antigravity-quota-summary-gemini-5h","title":"Gemini 5-hour",
                      "window":{{"usedPercent":87.0,"resetsAt":"{}","windowMinutes":300}}}},
                    {{"id":"antigravity-quota-summary-gemini-weekly","title":"Gemini weekly",
                      "window":{{"usedPercent":70.0,"resetsAt":"{}","windowMinutes":10080}}}},
                    {{"id":"antigravity-quota-summary-3p-5h","title":"Claude/GPT 5-hour","usageKnown":false,
                      "window":{{"usedPercent":0.0,"windowMinutes":300}}}},
                    {{"id":"antigravity-quota-summary-3p-weekly","title":"Claude/GPT weekly",
                      "window":{{"usedPercent":100.0,"resetsAt":"{}","windowMinutes":10080}}}}
                ]}}}}]"#,
            reset_at(109),
            reset_at(1085),
            reset_at(109),
            reset_at(8000),
            reset_at(1085)
        );
        let units = units(&payload);
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].unit, "antigravity.g");
        assert_eq!(units[0].pool, Some('G'));
        assert_eq!(units[0].ring.remaining, 30);
        assert_eq!(units[0].bars.len(), 1);
        assert_eq!(units[0].bars[0].remaining, 13);
        assert_eq!(units[1].unit, "antigravity.c");
        assert_eq!(units[1].pool, Some('C'));
        assert_eq!(units[1].ring.remaining, 0);
        // The unknown 5h pool draws an empty track with no pace, never full.
        assert_eq!(units[1].bars.len(), 1);
        assert!(units[1].bars[0].unknown);
        assert_eq!(units[1].bars[0].remaining, 0);
        assert_eq!(units[1].bars[0].expected, None);
        // The empty pool blocks the 5h window: the label counts to the
        // refill, marked so the change of meaning shows.
        assert!(units[1].bars[0].blocked);
        assert_eq!(units[1].label, "↻18h");
        assert!(
            units[1]
                .note
                .contains("↻18h = until Claude/GPT weekly refills"),
            "{}",
            units[1].note
        );
    }

    #[test]
    fn a_kept_empty_pool_ring_blocks_nothing() {
        // Gemini's weekly is kept (CodexBar stopped sending it) at 0 % left:
        // last-known data cannot block the live Gemini 5h bar.
        let payload = format!(
            r#"[{{"provider":"antigravity","usage":{{
                "primary":{{"usedPercent":40.0,"resetsAt":"{}","windowMinutes":300}},
                "extraRateWindows":[
                    {{"id":"antigravity-quota-summary-gemini-5h","title":"Gemini 5-hour",
                      "window":{{"usedPercent":40.0,"resetsAt":"{}","windowMinutes":300}}}},
                    {{"id":"antigravity-quota-summary-gemini-weekly","title":"Gemini weekly",
                      "showyQuotaLastKnownAt":{},
                      "window":{{"usedPercent":100.0,"resetsAt":"{}","windowMinutes":10080}}}}
                ]}}}}]"#,
            reset_at(109),
            reset_at(109),
            NOW - 600,
            reset_at(8000)
        );
        let units = units(&payload);
        let gemini = &units[0];
        assert_eq!(gemini.unit, "antigravity.g");
        assert_eq!(gemini.ring.last_known_at, Some(NOW - 600));
        assert_eq!(gemini.ring.expected, None);
        assert!(!gemini.bars[0].blocked, "the live 5h bar stays usable");
        assert!(gemini.bars[0].expected.is_some(), "and keeps its pace");
        assert!(!gemini.label.starts_with(REFILL_GLYPH), "{}", gemini.label);
    }

    fn commandcode(five_used: f64, week_used: f64, month_used: f64) -> String {
        format!(
            r#"[{{"provider":"commandcode","usage":{{
                "primary":{{"usedPercent":{five_used},"resetsAt":"{}","windowMinutes":300}},
                "secondary":{{"usedPercent":{week_used},"resetsAt":"{}","windowMinutes":10080}},
                "tertiary":{{"usedPercent":{month_used},"resetsAt":"{}","windowMinutes":43200}}}}}}]"#,
            reset_at(160),
            reset_at(8727),
            reset_at(31170)
        )
    }

    #[test]
    fn an_empty_longer_bar_blocks_only_the_shorter_bars() {
        let units = units(&commandcode(10.0, 100.0, 40.0));
        let unit = &units[0];
        assert!(unit.bars[0].blocked, "5h under an empty 7d bar");
        assert_eq!(unit.bars[0].expected, None, "a blocked bar has no pace");
        assert!(!unit.bars[1].blocked, "the empty bar itself is not blocked");
        assert!(unit.bars[1].expected.is_some());
        // Counts to the 7d refill, not the 5h reset.
        assert_eq!(unit.label, "↻6d");
        assert!(unit.note.contains("dim bar = blocked"), "{}", unit.note);
    }

    #[test]
    fn the_label_counts_to_the_latest_refill_among_the_blockers() {
        // Both the 30d ring and the 7d bar are empty: usable only after both.
        let units = units(&commandcode(10.0, 100.0, 100.0));
        let unit = &units[0];
        assert!(unit.bars[0].blocked && unit.bars[1].blocked);
        assert_eq!(unit.label, "↻21d");
    }

    #[test]
    fn a_blocker_with_no_parsable_reset_still_marks_the_label() {
        // The 7d bar is empty but its reset is unreadable: the 5h countdown
        // would say "usable in 2:40", which is false.
        let payload = format!(
            r#"[{{"provider":"commandcode","usage":{{
                "primary":{{"usedPercent":10.0,"resetsAt":"{}","windowMinutes":300}},
                "secondary":{{"usedPercent":100.0,"resetsAt":"soon","windowMinutes":10080}},
                "tertiary":{{"usedPercent":40.0,"resetsAt":"{}","windowMinutes":43200}}}}}}]"#,
            reset_at(160),
            reset_at(31170)
        );
        let units = units(&payload);
        assert!(units[0].bars[0].blocked);
        assert_eq!(units[0].label, "↻?");
    }

    #[test]
    fn a_window_past_the_two_bar_cap_still_blocks_the_shown_bars() {
        // Gemini pool: 7d ring, then 5h, 1d, 2d bars; only 5h and 1d show,
        // and the hidden 2d window is empty.
        let payload = format!(
            r#"[{{"provider":"antigravity","usage":{{
                "primary":{{"usedPercent":10.0,"resetsAt":"{a}","windowMinutes":300}},
                "extraRateWindows":[
                    {{"id":"gemini-5h","title":"Gemini 5h","window":{{"usedPercent":10.0,"resetsAt":"{a}","windowMinutes":300}}}},
                    {{"id":"gemini-1d","title":"Gemini 1d","window":{{"usedPercent":20.0,"resetsAt":"{b}","windowMinutes":1440}}}},
                    {{"id":"gemini-2d","title":"Gemini 2d","window":{{"usedPercent":100.0,"resetsAt":"{c}","windowMinutes":2880}}}},
                    {{"id":"gemini-weekly","title":"Gemini weekly","window":{{"usedPercent":30.0,"resetsAt":"{d}","windowMinutes":10080}}}}
                ]}}}}]"#,
            a = reset_at(160),
            b = reset_at(900),
            c = reset_at(2000),
            d = reset_at(8000)
        );
        let units = units(&payload);
        let gemini = &units[0];
        assert_eq!(gemini.bars.len(), 2);
        assert!(
            gemini.bars.iter().all(|bar| bar.blocked),
            "{:?}",
            gemini.bars
        );
        assert_eq!(gemini.label, format!("↻{}", short_age(2000 * 60)));
    }

    #[test]
    fn an_empty_shortest_bar_with_nothing_longer_empty_keeps_its_own_countdown() {
        let units = units(&commandcode(100.0, 40.0, 40.0));
        let unit = &units[0];
        assert!(unit.bars.iter().all(|bar| !bar.blocked));
        assert_eq!(unit.label, format_countdown(160));
    }

    #[test]
    fn stale_units_keep_their_countdown_and_never_claim_blocked() {
        let payload = commandcode(10.0, 100.0, 40.0);
        let own = vec![String::from("commandcode")];
        let marked = ring_units(
            payload.as_bytes(),
            &config(),
            NOW,
            SketchybarOptions {
                stale_providers: &own,
                ..options()
            },
        )
        .expect("units");
        assert!(marked[0].stale_mark);
        assert!(marked[0].bars.iter().all(|bar| !bar.blocked));
        // Stale glyph plus the plain 5h countdown: no refill substitution.
        assert_eq!(marked[0].label, format!("⚠{}", format_countdown(160)));

        let whole = ring_units(
            payload.as_bytes(),
            &config(),
            NOW,
            SketchybarOptions {
                stale: true,
                ..options()
            },
        )
        .expect("units");
        assert!(whole[0].stale && !whole[0].stale_mark);
        assert_eq!(
            whole[0].label,
            format_countdown(160),
            "the end mark carries the glyph"
        );
    }

    #[test]
    fn stale_ages_fill_the_popup_row_from_the_right_clock() {
        let payload = commandcode(10.0, 40.0, 40.0);
        let own = vec![String::from("commandcode")];
        let mut marked = ring_units(
            payload.as_bytes(),
            &utc_config(),
            NOW,
            SketchybarOptions {
                stale_providers: &own,
                ..options()
            },
        )
        .expect("units");
        let ages = vec![(String::from("commandcode"), 25 * 60)];
        apply_stale_ages(&mut marked, Some(30), &ages, NOW, Some(0));
        assert_eq!(
            marked[0].stale_note.as_deref(),
            Some("Last refresh 25m ago (15:35). These are the last known values.")
        );

        let mut fresh = units(&payload);
        apply_stale_ages(&mut fresh, Some(30), &ages, NOW, Some(0));
        assert_eq!(fresh[0].stale_note, None, "fresh units get no stale row");

        // No readable cache mtime: the sentinel age is not a real age.
        let mut whole = ring_units(
            payload.as_bytes(),
            &utc_config(),
            NOW,
            SketchybarOptions {
                stale: true,
                ..options()
            },
        )
        .expect("units");
        apply_stale_ages(&mut whole, Some(MISSING_AGE_SECONDS), &[], NOW, Some(0));
        assert_eq!(whole[0].stale_note, None);
    }

    #[test]
    fn an_error_without_last_known_usage_draws_the_kind_label() {
        let units =
            units(r#"[{"provider":"cursor","error":{"message":"Safari cookies not readable."}}]"#);
        assert_eq!(units.len(), 1);
        let unit = &units[0];
        let error = unit.error.as_ref().expect("error");
        assert_eq!(error.kind_label, "auth");
        assert_eq!(unit.label, "auth");
        assert!(unit.bars.is_empty());
        assert_eq!(error.last_remaining, None);
        assert!(unit.note.contains("no quota data"));
    }

    #[test]
    fn an_error_with_last_known_usage_keeps_the_arc_and_its_clock() {
        let payload = format!(
            r#"[{{"provider":"claude","error":{{"message":"connect timed out"}},
                "usage":{{"secondary":{{"usedPercent":27.0,"resetsAt":"{}","windowMinutes":10080}},
                           "updatedAt":"2026-08-03T21:40:00Z"}}}}]"#,
            reset_at(860)
        );
        let units = ring_units(payload.as_bytes(), &utc_config(), NOW, options()).expect("units");
        let error = units[0].error.as_ref().expect("error");
        assert_eq!(error.kind_label, "net");
        assert_eq!(error.last_remaining, Some(73));
        assert_eq!(error.last_at.as_deref(), Some("21:40"));
        assert!(units[0].note.contains("last known 73% at 21:40"));
    }

    #[test]
    fn an_errored_arc_is_the_window_the_live_ring_drew() {
        let usage = format!(
            r#""usage":{{
                "primary":{{"usedPercent":43.0,"resetsAt":"{r}","windowMinutes":43200}},
                "secondary":{{"usedPercent":45.0,"resetsAt":"{r}","windowMinutes":43200}},
                "tertiary":{{"usedPercent":0.0,"resetsAt":"{r}","windowMinutes":43200}}}}"#,
            r = reset_at(20_000)
        );
        let live = units(&format!(r#"[{{"provider":"cursor",{usage}}}]"#));
        let errored = units(&format!(
            r#"[{{"provider":"cursor","error":{{"message":"connect timed out"}},{usage}}}]"#
        ));
        assert_eq!(live[0].ring.remaining, 57);
        assert_eq!(errored[0].ring.remaining, live[0].ring.remaining);
        assert_eq!(errored[0].note, "last known 57%");
    }

    #[test]
    fn an_incident_tints_the_unit_and_reports_the_status_page() {
        let payload = format!(
            r#"[{{"provider":"codex","status":{{"indicator":"minor","description":"Elevated error rates","url":"https://status.openai.com/"}},
                "usage":{{"secondary":{{"usedPercent":30.0,"resetsAt":"{}","windowMinutes":10080}}}}}}]"#,
            reset_at(9349)
        );
        let units = units(&payload);
        let incident = units[0].incident.as_ref().expect("incident");
        assert_eq!(incident.indicator, "minor");
        assert_eq!(incident.description, "Elevated error rates");
        assert_eq!(incident.url, "https://status.openai.com/");
    }

    #[test]
    fn banked_resets_report_the_count_and_next_expiry() {
        let payload = format!(
            r#"[{{"provider":"codex","usage":{{
                "secondary":{{"usedPercent":30.0,"resetsAt":"{}","windowMinutes":10080}},
                "codexResetCredits":{{"availableCount":2,"credits":[
                    {{"expires_at":"2026-10-05T04:20:20Z","status":"available"}},
                    {{"expires_at":"2026-10-22T20:47:00Z","status":"available"}}]}}}}}}]"#,
            reset_at(9349)
        );
        let units = units(&payload);
        let banked = units[0].banked.as_ref().expect("banked");
        assert_eq!(banked.count, 2);
        assert!(
            banked.note.contains("2 free resets banked"),
            "{}",
            banked.note
        );
        assert!(banked.note.contains("(5 Oct)"), "{}", banked.note);
    }

    #[test]
    fn claude_detail_row_resets_report_the_count_and_expiry() {
        let payload = format!(
            r#"[{{"provider":"claude","usage":{{
                "secondary":{{"usedPercent":30.0,"resetsAt":"{}","windowMinutes":10080}},
                "details":[{{"rows":[
                    {{"label":"Other","value":"9 available"}},
                    {{"label":"Limit Reset Credits","value":"2 available",
                      "secondaryValue":"Expires Oct 23 at 12:00 AM"}}]}}]}}}}]"#,
            reset_at(9349)
        );
        let units = units(&payload);
        let banked = units[0].banked.as_ref().expect("banked");
        assert_eq!(banked.count, 2);
        assert_eq!(
            banked.note,
            "2 free resets banked · next expires Oct 23 at 12:00 AM"
        );
    }

    #[test]
    fn codex_inventory_wins_over_a_detail_row() {
        let payload = format!(
            r#"[{{"provider":"codex","usage":{{
                "secondary":{{"usedPercent":30.0,"resetsAt":"{}","windowMinutes":10080}},
                "codexResetCredits":{{"availableCount":0,"credits":[]}},
                "details":[{{"rows":[{{"label":"Limit Reset Credits","value":"3 available"}}]}}]}}}}]"#,
            reset_at(9349)
        );
        assert!(units(&payload)[0].banked.is_none());
    }

    /// Claude after Anthropic dropped the 5h window: the all-models Weekly in
    /// `secondary`, the "Fable only" sub-limit in `extraRateWindows`. Both
    /// reset at the same instant; CodexBar's whole-second `resetsAt` lands on
    /// either side of it, so `fable_offset_seconds` is -1 or 0 across fetches.
    fn claude_with_fable(
        five_hour_used: Option<f64>,
        weekly_used: f64,
        fable_used: f64,
        fable_offset_seconds: i64,
    ) -> String {
        let weekly_reset = NOW + 9_000 * 60;
        let stamp = |epoch: i64| {
            time::OffsetDateTime::from_unix_timestamp(epoch)
                .expect("epoch")
                .format(time::macros::format_description!(
                    "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
                ))
                .expect("format")
        };
        let primary = five_hour_used.map_or("null".to_owned(), |used| {
            format!(
                r#"{{"usedPercent":{used},"resetsAt":"{}","windowMinutes":300}}"#,
                reset_at(120)
            )
        });
        format!(
            r#"[{{"provider":"claude","rateWindowLabels":{{"primary":"Session","secondary":"Weekly"}},
                "usage":{{"primary":{primary},
                "secondary":{{"usedPercent":{weekly_used},"resetsAt":"{}","windowMinutes":10080}},
                "extraRateWindows":[{{"id":"claude-weekly-scoped-fable","title":"Fable only",
                    "window":{{"usedPercent":{fable_used},"resetsAt":"{}","windowMinutes":10080}}}}]}}}}]"#,
            stamp(weekly_reset),
            stamp(weekly_reset + fable_offset_seconds)
        )
    }

    fn fable_selected() -> RenderConfig {
        RenderConfig {
            sketchybar_extra_windows: vec!["claude.claude-weekly-scoped-*".into()],
            ..config()
        }
    }

    #[test]
    fn a_sub_limit_sharing_the_weekly_reset_never_hides_the_weekly_ring() {
        for offset in [0, -1] {
            let units = units(&claude_with_fable(None, 5.0, 0.0, offset));
            let readings: Vec<_> = units
                .iter()
                .map(|unit| {
                    (
                        unit.unit.as_str(),
                        unit.ring.title.as_str(),
                        unit.ring.remaining,
                        unit.bars.len(),
                    )
                })
                .collect();
            assert_eq!(
                readings,
                vec![("claude", "Weekly", 95, 0)],
                "offset {offset}"
            );
        }
    }

    #[test]
    fn a_selected_extra_is_a_paced_bar_of_its_provider_whatever_the_reset_jitter() {
        let read = |offset| {
            let units = ring_units(
                claude_with_fable(None, 5.0, 40.0, offset).as_bytes(),
                &fable_selected(),
                NOW,
                options(),
            )
            .expect("units");
            assert_eq!(units.len(), 1);
            assert_eq!(units[0].unit, "claude");
            assert_eq!(units[0].ring.title, "Weekly");
            // The reset text follows the data; the shape must not.
            units[0]
                .bars
                .iter()
                .map(|bar| {
                    (
                        bar.title.clone(),
                        bar.remaining,
                        bar.breakdown,
                        bar.expected.is_some(),
                        bar.blocked,
                    )
                })
                .collect::<Vec<_>>()
        };
        let bars = read(0);
        assert_eq!(bars, read(-1));
        // As long as the ring, yet a separate limit: not a breakdown part, so
        // it keeps its pace knob and is not blocked by a live ring.
        assert_eq!(
            bars,
            vec![("Fable only".to_owned(), 60, false, true, false)]
        );
    }

    #[test]
    fn the_note_explains_the_ring_countdown_beside_a_selected_extra() {
        // The label counts the Weekly ring: the only bar is Fable, a separate
        // limit the label never counts.
        let note = |weekly_used| {
            let units = ring_units(
                claude_with_fable(None, weekly_used, 40.0, 0).as_bytes(),
                &fable_selected(),
                NOW,
                options(),
            )
            .expect("units");
            assert_eq!(units[0].shortest_title, "Weekly");
            assert_eq!(units[0].bars.len(), 1);
            (units[0].label.clone(), units[0].note.clone())
        };
        let (label, live) = note(5.0);
        assert_eq!(live, format!("{label} = time until the ring resets"));
        let (label, empty) = note(100.0);
        assert_eq!(
            empty,
            format!("empty ring = pool empty · {label} = until it refills · dim bar = blocked")
        );
    }

    #[test]
    fn an_empty_weekly_blocks_the_selected_sub_limit_and_an_empty_sub_limit_blocks_nothing() {
        let cfg = fable_selected();
        let units =
            |payload: String| ring_units(payload.as_bytes(), &cfg, NOW, options()).expect("units");

        let weekly_empty = units(claude_with_fable(None, 100.0, 10.0, 0));
        assert!(
            weekly_empty[0].bars[0].blocked,
            "Fable is unusable without weekly quota"
        );
        assert_eq!(weekly_empty[0].bars[0].expected, None);

        let fable_empty = units(claude_with_fable(Some(30.0), 20.0, 100.0, 0));
        let bars: Vec<_> = fable_empty[0]
            .bars
            .iter()
            .map(|bar| (bar.title.as_str(), bar.blocked))
            .collect();
        // Positional bars come first; the empty sub-limit leaves Session usable.
        assert_eq!(bars, vec![("Session", false), ("Fable only", false)]);
        assert_eq!(
            fable_empty[0].label, "2h",
            "the label still counts the live 5h window"
        );
    }

    #[test]
    fn extra_selection_needs_the_provider_and_an_exact_id_or_prefix() {
        let payload = claude_with_fable(None, 5.0, 40.0, 0);
        for (entry, drawn) in [
            ("claude.claude-weekly-scoped-fable", true),
            ("claude.claude-weekly-scoped-*", true),
            ("claude.claude-weekly-scoped-", false),
            ("codex.claude-weekly-scoped-*", false),
            ("claude-weekly-scoped-fable", false),
            ("claude.*", true),
        ] {
            let cfg = RenderConfig {
                sketchybar_extra_windows: vec![entry.into()],
                ..config()
            };
            let units = ring_units(payload.as_bytes(), &cfg, NOW, options()).expect("units");
            assert_eq!(units[0].bars.len(), usize::from(drawn), "{entry}");
        }
    }

    /// Cursor's shape: three month windows fill the ring and both bars.
    const CURSOR_WITH_GROK: &str = r#"[{"provider":"cursor",
        "rateWindowLabels":{"primary":"Total","secondary":"Cursor","tertiary":"Third Party"},
        "usage":{
        "primary":{"usedPercent":40.0,"resetsAt":"2026-08-30T00:00:00Z","windowMinutes":44640},
        "secondary":{"usedPercent":50.0,"resetsAt":"2026-08-30T00:00:00Z","windowMinutes":44640},
        "tertiary":{"usedPercent":30.0,"resetsAt":"2026-08-30T00:00:00Z","windowMinutes":44640},
        "extraRateWindows":[{"id":"cursor-grok-bot","title":"Grok Bot",
            "window":{"usedPercent":10.0,"resetsAt":"2026-08-12T00:00:00Z","windowMinutes":10080}}]}}]"#;

    type UnitReading = (String, usize, String, Option<char>, Option<String>);

    fn cursor_units(entry: &str) -> Vec<UnitReading> {
        let cfg = RenderConfig {
            sketchybar_extra_windows: vec![entry.into()],
            ..config()
        };
        ring_units(CURSOR_WITH_GROK.as_bytes(), &cfg, NOW, options())
            .expect("units")
            .into_iter()
            .map(|unit| {
                (
                    unit.unit,
                    unit.bars.len(),
                    unit.ring.title,
                    unit.pool,
                    unit.logo,
                )
            })
            .collect()
    }

    #[test]
    fn a_selected_extra_with_no_free_place_draws_as_its_own_unit() {
        let cursor = ("cursor".to_owned(), 2, "Total".to_owned(), None, None);
        let grok = |pool, logo: Option<&str>| {
            (
                "cursor.p0".to_owned(),
                0,
                "Grok Bot".to_owned(),
                pool,
                logo.map(str::to_owned),
            )
        };
        assert_eq!(
            cursor_units("cursor.cursor-grok-bot"),
            vec![cursor.clone(), grok(Some('G'), None)],
            "never dropped: its own unit with a letter badge"
        );
        assert_eq!(
            cursor_units("cursor.cursor-grok-bot@grok"),
            vec![cursor.clone(), grok(None, Some("grok"))],
            "a logo replaces the badge"
        );
        assert_eq!(
            cursor_units("cursor.cursor-grok-bot@../grok"),
            vec![cursor, grok(Some('G'), None)],
            "an invalid logo id is ignored"
        );
    }

    #[test]
    fn a_logo_entry_draws_its_own_unit_even_with_a_free_place() {
        let cfg = RenderConfig {
            sketchybar_extra_windows: vec!["claude.claude-weekly-scoped-*@claude".into()],
            ..config()
        };
        let units = ring_units(
            claude_with_fable(None, 5.0, 40.0, 0).as_bytes(),
            &cfg,
            NOW,
            options(),
        )
        .expect("units");
        let readings: Vec<_> = units
            .iter()
            .map(|unit| {
                (
                    unit.unit.as_str(),
                    unit.ring.title.as_str(),
                    unit.bars.len(),
                )
            })
            .collect();
        assert_eq!(
            readings,
            vec![("claude", "Weekly", 0), ("claude.p0", "Fable only", 0)]
        );
    }

    /// Grok Bot as the fetcher keeps it after CodexBar stopped sending it,
    /// measured an hour before `NOW`.
    fn cursor_with_kept_grok() -> String {
        CURSOR_WITH_GROK.replace(
            r#""title":"Grok Bot","#,
            &format!(
                r#""title":"Grok Bot","showyQuotaLastKnownAt":{},"#,
                NOW - 3_600
            ),
        )
    }

    #[test]
    fn a_kept_extra_window_as_its_own_unit_is_stale_while_its_provider_is_not() {
        let cfg = RenderConfig {
            sketchybar_extra_windows: vec!["cursor.cursor-grok-bot@grok".into()],
            ..config()
        };
        let units =
            ring_units(cursor_with_kept_grok().as_bytes(), &cfg, NOW, options()).expect("units");
        let (cursor, grok) = (&units[0], &units[1]);
        assert!(
            !cursor.stale && cursor.ring.expected.is_some(),
            "the provider stays live"
        );
        assert_eq!(grok.unit, "cursor.p0");
        assert!(grok.stale && grok.stale_mark, "the kept unit is stale");
        assert_eq!(grok.ring.expected, None, "no pace on last-known data");
        assert!(grok.label.starts_with(&cfg.stale_glyph), "{}", grok.label);
        let note = grok.stale_note.as_deref().expect("its own age");
        assert!(
            note.contains("stopped sending") && note.contains("1h"),
            "{note}"
        );

        // The provider-age pass keeps the kept unit's own row.
        let mut marked = units.clone();
        apply_stale_ages(&mut marked, None, &[("cursor".into(), 30)], NOW, Some(0));
        assert_eq!(marked[1].stale_note, units[1].stale_note);
    }

    #[test]
    fn a_kept_extra_window_as_a_bar_has_no_pace_and_is_never_blocked() {
        // Total only: the ring, and Grok Bot fills a free bar.
        let payload = cursor_with_kept_grok()
            .replace(r#""usedPercent":40.0"#, r#""usedPercent":100.0"#)
            .replace(
                r#""secondary":{"usedPercent":50.0,"resetsAt":"2026-08-30T00:00:00Z","windowMinutes":44640},"#,
                "",
            )
            .replace(
                r#""tertiary":{"usedPercent":30.0,"resetsAt":"2026-08-30T00:00:00Z","windowMinutes":44640},"#,
                "",
            );
        let cfg = RenderConfig {
            sketchybar_extra_windows: vec!["cursor.cursor-grok-bot".into()],
            ..config()
        };
        let units = ring_units(payload.as_bytes(), &cfg, NOW, options()).expect("units");
        assert_eq!(units.len(), 1);
        let bar = &units[0].bars[0];
        assert_eq!(bar.title, "Grok Bot");
        assert_eq!(bar.last_known_at, Some(NOW - 3_600));
        assert_eq!(bar.expected, None);
        assert!(
            !bar.blocked,
            "an empty ring does not claim last-known data is blocked"
        );
        assert!(!units[0].stale, "the unit itself is live");
    }
}
