use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;
use unicode_width::UnicodeWidthStr;

use crate::codexbar::{
    extras_are_model_pools, is_errored, is_renderable, mirror_extras, mirrored_slots, NamedWindow,
    ProviderRecord, Usage, UsageWindow,
};
use crate::config::RenderConfig;
use crate::palette::{hex_to_rgb, normalized_hex, validated_hex, Severity};
use crate::reset::{minutes_until_epoch, reset_clock, reset_epoch};
use crate::sketchybar::measured_extra;

/// Snapshot metadata supplied by the data plane, not parsed from quota records.
#[derive(Debug, Clone, Copy)]
pub struct Freshness<'a> {
    pub age_seconds: i64,
    pub source: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct RenderOptions<'a> {
    pub color: bool,
    pub stale: bool,
    pub degraded_cli: bool,
    pub now_epoch: i64,
    pub freshness: Option<Freshness<'a>>,
    /// Providers whose own slice is older than the stale horizon while the
    /// snapshot as a whole is not — a record the data plane carried forward
    /// after its refresh failed. Such a chunk renders exactly like a wholly
    /// stale strip (stale colour, no pacing marker) so one preserved provider
    /// cannot pass itself off as live quota.
    pub stale_providers: &'a [String],
}

impl RenderOptions<'_> {
    /// The strip-wide stale flag, or this provider's own carried-forward
    /// state. Callers shadow `options` with the result so every downstream
    /// reader of `options.stale` sees the effective value for the chunk.
    fn for_provider(self, provider: &str) -> Self {
        if self.stale {
            return self;
        }
        RenderOptions {
            stale: self
                .stale_providers
                .iter()
                .any(|stale| stale.as_str() == provider),
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Zellij,
    Tmux,
}

impl OutputFormat {
    fn bar_width(self, config: &RenderConfig) -> usize {
        match self {
            OutputFormat::Zellij => config.zellij_bar_width,
            OutputFormat::Tmux => config.tmux_bar_width.unwrap_or(config.zellij_bar_width),
        }
        .clamp(8, 400)
    }
}

#[derive(Debug)]
pub enum RenderError {
    InvalidPayload,
}

pub fn render_zellij(
    payload: &[u8],
    config: &RenderConfig,
    options: RenderOptions,
) -> Result<String, RenderError> {
    render_with_format(payload, config, options, OutputFormat::Zellij)
}

pub fn render_tmux(
    payload: &[u8],
    config: &RenderConfig,
    options: RenderOptions,
) -> Result<String, RenderError> {
    render_with_format(payload, config, options, OutputFormat::Tmux)
}

fn render_with_format(
    payload: &[u8],
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
) -> Result<String, RenderError> {
    let mut records = parse_render_payload(payload).map_err(|_| RenderError::InvalidPayload)?;
    let total = records.len();
    config.filter_windows(&mut records);
    Ok(render_records(
        &records,
        total,
        config,
        options,
        output_format,
    ))
}

/// Parse the array transport. `render_records` filters per-record via
/// `is_renderable`/`is_errored`, and `slot()` already drops windows lacking
/// `usedPercent`, so this is a plain deserialize: only transport-level
/// failures (unparseable JSON, non-array top level) are fatal here.
fn parse_render_payload(payload: &[u8]) -> Result<Vec<ProviderRecord>, serde_json::Error> {
    let records: Vec<ProviderRecord> = serde_json::from_slice(payload)?;
    Ok(records)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRenderPlan {
    pub provider: String,
    pub requested_mode: String,
    pub effective_mode: String,
    pub collapse_reason: Option<String>,
    pub shared_cycle: bool,
    pub marker_slots: Vec<String>,
    pub families: Vec<PoolRenderPlan>,
    pub windows: Vec<WindowRenderPlan>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolRenderPlan {
    pub label: String,
    pub lanes: Vec<WindowRenderPlan>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRenderPlan {
    pub slot: String,
    pub remaining_percent: i32,
    pub window_minutes: Option<i64>,
    pub reset: Option<String>,
    pub severity: Severity,
    pub policy: crate::config::ThresholdPolicy,
}

fn planned_window(
    record: &ProviderRecord,
    window: &UsageWindow,
    slot: &str,
    config: &RenderConfig,
) -> WindowRenderPlan {
    let policy = match slot {
        "live" => config.policy(&record.provider, "primary", window.window_minutes()),
        "cap" => config.policy(&record.provider, "secondary", window.window_minutes()),
        _ => config.window_policy(record, Some(window)),
    };
    let remaining_percent = 100 - window.used_pct_floor();
    WindowRenderPlan {
        slot: slot.into(),
        remaining_percent,
        window_minutes: window.window_minutes(),
        reset: window.reset_value().map(str::to_owned),
        severity: policy.severity(remaining_percent),
        policy,
    }
}

/// Resolve mode, family assembly and marker deduplication without rendering or I/O.
pub fn render_plan(records: &[ProviderRecord], config: &RenderConfig) -> Vec<ProviderRenderPlan> {
    let mut filtered;
    let source = if filters_windows(config) {
        filtered = records.to_vec();
        config.filter_windows(&mut filtered);
        &filtered
    } else {
        records
    };
    let mut visible: Vec<&ProviderRecord> = source
        .iter()
        .filter(|record| is_renderable(record) || is_errored(record))
        .collect();
    filter_and_sort(&mut visible, config);
    visible
        .into_iter()
        .map(|record| {
            let Some(usage) = record.usage.as_ref().filter(|_| !is_errored(record)) else {
                return ProviderRenderPlan {
                    provider: record.provider.clone(),
                    requested_mode: config.terminal_bar_mode.clone(),
                    effective_mode: "error".into(),
                    collapse_reason: Some("quota-unavailable".into()),
                    shared_cycle: false,
                    marker_slots: Vec::new(),
                    families: Vec::new(),
                    windows: Vec::new(),
                };
            };
            let slots = usage.render_slots();
            let assembled = distinct_render_windows(&slots, &usage.extra_rate_windows, 4);
            let pooled = pooled_auto(&record.provider, &slots, &usage.extra_rate_windows);
            let requested = if config.terminal_bar_mode == "auto" {
                config
                    .mode_for(&record.provider)
                    .unwrap_or(if pooled { "dual2" } else { "dual" })
            } else {
                &config.terminal_bar_mode
            };
            let mut effective = terminal_mode_for_provider(
                config,
                &record.provider,
                slots[2].is_some(),
                pooled,
                assembled.len(),
            );
            let quaternary = fourth_lane(&effective, &assembled);
            let shared = shared_cycle(&[slots[0], slots[1], slots[2], quaternary]);
            let mut reason = (requested != effective).then(|| "insufficient-windows".to_owned());
            let family_data = family_windows(&record.provider, &slots, &usage.extra_rate_windows);
            if effective == "dual2" && family_data.len() < 2 {
                effective = "dual".into();
                reason = Some("single-family".into());
            }
            let families = family_data
                .into_iter()
                .map(|family| {
                    let mut lanes = vec![planned_window(record, &family.primary, "live", config)];
                    if let Some(window) = family.secondary.as_ref() {
                        lanes.push(planned_window(record, window, "cap", config));
                    }
                    PoolRenderPlan {
                        label: family.label.to_string(),
                        lanes,
                    }
                })
                .collect();
            let windows = assembled
                .iter()
                .enumerate()
                .map(|(index, window)| {
                    planned_window(
                        record,
                        window,
                        ["primary", "secondary", "tertiary", "quaternary"][index],
                        config,
                    )
                })
                .collect();
            let marker_slots = slots
                .iter()
                .enumerate()
                .filter(|&(index, window)| {
                    effective != "portable"
                        && window.is_some_and(|window| {
                            window.reset_value().is_some()
                                && window.window_minutes().is_some_and(|minutes| minutes > 0)
                        })
                        && (!shared || index == 0)
                        && ((effective == "dual" && index < 2)
                            || (effective != "dual"
                                && config.mono_markers.iter().any(|name| {
                                    name == ["primary", "secondary", "tertiary"][index]
                                })))
                })
                .map(|(index, _)| ["primary", "secondary", "tertiary"][index].to_owned())
                .collect();
            ProviderRenderPlan {
                provider: record.provider.clone(),
                requested_mode: requested.into(),
                effective_mode: effective,
                collapse_reason: reason,
                shared_cycle: shared,
                marker_slots,
                families,
                windows,
            }
        })
        .collect()
}

pub fn emit_plan(payload: &[u8], config: &RenderConfig) -> Result<String, RenderError> {
    let records = crate::metrics::parse_display_payload(payload)?;
    serde_json::to_string(&render_plan(&records, config)).map_err(|_| RenderError::InvalidPayload)
}

struct FinalMarkers<'a> {
    freshness: Option<String>,
    stale: Option<&'a str>,
    degraded: Option<&'a str>,
}

impl<'a> FinalMarkers<'a> {
    fn new(config: &'a RenderConfig, options: RenderOptions) -> Self {
        let portable = config.terminal_bar_mode == "portable";
        Self {
            freshness: if options.stale {
                None
            } else {
                freshness_suffix(config, options.freshness)
            },
            stale: options.stale.then_some(if portable {
                "stale"
            } else {
                &config.stale_glyph
            }),
            degraded: options.degraded_cli.then_some(if portable {
                "cli"
            } else {
                &config.degraded_cli_glyph
            }),
        }
    }

    fn iter(&self) -> impl Iterator<Item = (&str, bool)> {
        [
            (self.freshness.as_deref(), false),
            (self.stale, true),
            (self.degraded, true),
        ]
        .into_iter()
        .filter_map(|(text, state)| text.map(|text| (text, state)))
    }

    fn width(&self) -> usize {
        self.iter().map(|(text, _)| 1 + text.width()).sum()
    }
}

fn overflow_width(count: usize) -> usize {
    if count == 0 {
        0
    } else {
        2 + count.ilog10() as usize
    }
}

/// Tmux styles and escaped hashes do not occupy their source-text width.
fn terminal_cell_width(text: &str, format: OutputFormat) -> usize {
    if format == OutputFormat::Zellij {
        return text.width();
    }
    let mut rest = text;
    let mut width = 0;
    while let Some(index) = rest.find('#') {
        width += rest[..index].width();
        rest = &rest[index..];
        if rest.starts_with("##") {
            width += 1;
            rest = &rest[2..];
        } else if rest.starts_with("#[") {
            if let Some(end) = rest.find(']') {
                rest = &rest[end + 1..];
            } else {
                width += 1;
                rest = &rest[1..];
            }
        } else {
            width += 1;
            rest = &rest[1..];
        }
    }
    width + rest.width()
}

fn adaptive_records(
    records: &mut Vec<&ProviderRecord>,
    config: &RenderConfig,
    options: RenderOptions,
    format: OutputFormat,
    marker_width: usize,
) -> usize {
    if config.compact_provider_count == 0 && config.width_budget == 0 {
        return 0;
    }
    if config.compact_order == "urgency" {
        records.sort_by_key(|record| {
            record
                .usage
                .as_ref()
                .map(|usage| {
                    distinct_render_windows(
                        &usage.render_slots(),
                        &usage.extra_rate_windows,
                        usize::MAX,
                    )
                    .iter()
                    .map(|window| 100 - window.used_pct_floor())
                    .min()
                    .unwrap_or(100)
                })
                .unwrap_or(-1)
        });
    }
    let total = records.len();
    let limit = if config.compact_provider_count == 0 {
        total
    } else {
        config.compact_provider_count.min(total)
    };
    if config.width_budget == 0 {
        records.truncate(limit);
        return total - limit;
    }
    let mut width = 0;
    let mut kept = 0;
    for record in records.iter().take(limit) {
        let mut text = String::new();
        for (index, unit) in collect_units(&[*record], config).iter().enumerate() {
            if index > 0 {
                text.push(' ');
            }
            match unit {
                RenderUnit::Provider(record, sigil) => {
                    render_provider(
                        &mut text,
                        record,
                        sigil,
                        config,
                        RenderOptions {
                            color: false,
                            ..options
                        },
                        format,
                    );
                }
                RenderUnit::Error(record, sigil) => render_error_provider(
                    &mut text,
                    record,
                    sigil,
                    config,
                    RenderOptions {
                        color: false,
                        ..options
                    },
                    format,
                    &config.palette_bg,
                ),
            }
        }
        let next = width + usize::from(kept > 0) + terminal_cell_width(&text, format);
        let reserve = if kept + 1 < total {
            1 + overflow_width(total - kept - 1)
        } else {
            0
        };
        if next + reserve + marker_width > config.width_budget {
            break;
        }
        width = next;
        kept += 1;
    }
    records.truncate(kept);
    total - kept
}

enum RenderUnit<'a> {
    Provider(Box<Cow<'a, ProviderRecord>>, String),
    Error(&'a ProviderRecord, String),
}

/// One rendered chunk of the strip, kept separate instead of concatenated.
///
/// `text` is byte-identical to the chunk `render_zellij` / `render_tmux` emit
/// for the same provider, so a surface that stacks chunks as rows shows the
/// same glyphs, caps, markers and countdown as the single-line strip. Pooled
/// providers still expand into one row per family (`AGᴳ`, `AGᶜ`) and stacked
/// modes (mono3/mono4) still occupy exactly one row, because rows are the
/// renderer's own chunks rather than raw usage windows.
///
/// `severity` and `dim` report the band showy-quota coloured the chunk with, for
/// surfaces that cannot carry colour inside the text: a Herdr sidebar token
/// strips control bytes, so it needs the band by name. Strip-level state
/// (`stale`, `degraded_cli`) stays with the caller that supplied it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenderedRow {
    pub provider: String,
    pub sigil: String,
    pub text: String,
    /// `None` for a provider that reported an error: those chunks carry an
    /// error label rather than a usage bar.
    pub severity: Option<Severity>,
    pub dim: bool,
    /// The hex this chunk's band resolves to, so a surface needs no palette
    /// knowledge of its own. A stale strip greys its chunks; that override is
    /// the caller's to apply, since it also owns the `stale` flag.
    pub color: String,
    pub error: bool,
}

/// Serialise `render_rows` output as a JSON array, the transport shared by the
/// display emitters.
pub fn emit_rows(
    payload: &[u8],
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
) -> Result<String, RenderError> {
    let rows = render_rows(payload, config, options, output_format)?;
    serde_json::to_string(&rows).map_err(|_| RenderError::InvalidPayload)
}

/// Render the strip as one entry per chunk. An empty result means the same as
/// the strip's `AI idle`: no provider reported renderable usage.
pub fn render_rows(
    payload: &[u8],
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
) -> Result<Vec<RenderedRow>, RenderError> {
    let mut records = parse_render_payload(payload).map_err(|_| RenderError::InvalidPayload)?;
    config.filter_windows(&mut records);
    let mut records: Vec<&ProviderRecord> = records
        .iter()
        .filter(|record| is_renderable(record) || is_errored(record))
        .collect();
    filter_and_sort(&mut records, config);
    let overflow = adaptive_records(&mut records, config, options, output_format, 0);

    let chunk_bg = &config.palette_bg;
    let mut rows: Vec<RenderedRow> = collect_units(&records, config)
        .iter()
        .map(|unit| {
            let mut text = String::new();
            match unit {
                RenderUnit::Provider(record, sigil) => {
                    let band =
                        render_provider(&mut text, record, sigil, config, options, output_format);
                    let severity = band.severity;
                    RenderedRow {
                        provider: record.provider.clone(),
                        sigil: sigil.clone(),
                        text,
                        severity: Some(severity),
                        dim: band.dim,
                        color: config.severity_color(severity, band.dim),
                        error: false,
                    }
                }
                RenderUnit::Error(record, sigil) => {
                    render_error_provider(
                        &mut text,
                        record,
                        sigil,
                        config,
                        options,
                        output_format,
                        chunk_bg,
                    );
                    RenderedRow {
                        provider: record.provider.clone(),
                        sigil: sigil.clone(),
                        text,
                        severity: None,
                        dim: false,
                        color: normalized_hex(&config.palette_countdown_warn),
                        error: true,
                    }
                }
            }
        })
        .collect();
    if overflow > 0 {
        rows.push(RenderedRow {
            provider: String::new(),
            sigil: format!("+{overflow}"),
            text: format!("+{overflow}"),
            severity: None,
            dim: false,
            color: normalized_hex(&config.palette_countdown),
            error: false,
        });
    }
    Ok(rows)
}

/// One line per quota window, for a surface that owns vertical space (an SSH
/// pane on a phone, a tall sidebar) instead of a single status-bar line.
///
/// The horizontal strip packs two windows into one line with half blocks and
/// three or four into sextant/octant mosaics because it owns exactly one line
/// and pays for every column. Here the axis inverts: rows are cheap, so every
/// window gets its own full-height bar, horizon label, exact remaining percent
/// and countdown. Nothing is mosaic-encoded, so this view needs no
/// octant-capable terminal.
///
/// Two strip conventions are deliberately dropped. Long-horizon windows are not
/// dimmed: dim exists to say "this is a weekly/monthly cap" in a body with no
/// room to write it, and this view prints the horizon in its own column, so dim
/// would spend contrast restating a literal label. Pacing markers are drawn as a
/// `│` tick over the track rather than a colored cell, so a marker can never be
/// mistaken for usage or punch a hole in a full bar.
pub fn render_vertical(
    payload: &[u8],
    config: &RenderConfig,
    options: RenderOptions,
) -> Result<String, RenderError> {
    let portable = config.terminal_bar_mode == "portable";
    let mut records = parse_render_payload(payload).map_err(|_| RenderError::InvalidPayload)?;
    let total = records.len();
    config.filter_windows(&mut records);
    let mut records: Vec<&ProviderRecord> = records
        .iter()
        .filter(|record| is_renderable(record) || is_errored(record))
        .collect();
    let candidates = records.len();
    filter_and_sort(&mut records, config);

    let format = OutputFormat::Zellij;
    let width = config.vertical_bar_width.clamp(8, 400);
    let chunk_bg = &config.palette_bg;
    let mut out = String::new();

    if records.is_empty() {
        dim(&mut out, format, options.color && !portable);
        out.push_str(empty_reason(total, candidates, config).label());
        reset(&mut out, format, options.color && !portable);
        out.push('\n');
    }

    if portable {
        let overflow = adaptive_records(&mut records, config, options, format, 0);
        for record in records {
            let sigil = provider_sigil(&record.provider);
            if is_errored(record) {
                render_error_provider(&mut out, record, &sigil, config, options, format, chunk_bg);
            } else {
                render_provider(&mut out, record, &sigil, config, options, format);
            }
            out.push('\n');
        }
        if overflow > 0 {
            writeln!(out, "+{overflow}").unwrap();
        }
        vertical_markers(
            &mut out,
            config,
            RenderOptions {
                color: false,
                ..options
            },
        );
        return Ok(out);
    }

    // Units are bound rather than iterated inline: the window borrows below live
    // until every line is rendered, because the label and chip columns are
    // measured across all providers so each bar starts at the same column.
    let units = collect_units(&records, config);
    let mut groups: Vec<(&str, Vec<VerticalWindow<'_>>)> = Vec::new();
    for unit in &units {
        match unit {
            RenderUnit::Error(record, sigil) => {
                render_error_provider(&mut out, record, sigil, config, options, format, chunk_bg);
                out.push('\n');
            }
            RenderUnit::Provider(record, sigil) => {
                let windows = vertical_windows(
                    record,
                    config,
                    options.now_epoch,
                    options.for_provider(&record.provider).stale,
                );
                if !windows.is_empty() {
                    groups.push((sigil.as_str(), windows));
                }
            }
        }
    }

    let label_width = groups
        .iter()
        .flat_map(|(_, windows)| windows.iter())
        .map(|window| window.label.width())
        .max()
        .unwrap_or(0);
    // Pooled providers carry a family superscript (`AGᴳ`), so the chip column is
    // measured too: without it a three-cell chip would push one provider's bar
    // out of the shared column.
    let sigil_width = groups
        .iter()
        .map(|(sigil, _)| sigil.width())
        .max()
        .unwrap_or(2);

    // `urgency` answers "what is about to bite" by flattening the provider
    // blocks, so every line then carries its own chip and no blank separators
    // are drawn. `provider` keeps CodexBar's grouping with one blank line
    // between blocks, which is what makes the grouping readable at a glance.
    let mut lines: Vec<(&str, &VerticalWindow<'_>, bool)> = Vec::new();
    if config.vertical_sort == "urgency" {
        let mut flat: Vec<(usize, &str, &VerticalWindow<'_>)> = groups
            .iter()
            .enumerate()
            .flat_map(|(group_index, (sigil, windows))| {
                windows
                    .iter()
                    .map(move |window| (group_index, *sigil, window))
            })
            .collect();
        flat.sort_by(|a, b| {
            a.2.remaining
                .cmp(&b.2.remaining)
                .then_with(|| {
                    a.2.minutes
                        .unwrap_or(i64::MAX)
                        .cmp(&b.2.minutes.unwrap_or(i64::MAX))
                })
                // Ties keep the order the providers arrived in, which is
                // CodexBar's order as filtered by `provider_order`. Comparing
                // the sigil instead sorted alphabetically, so an urgency tie
                // put CL before CX under the default codex,claude order and
                // contradicted the documented behaviour.
                .then_with(|| a.0.cmp(&b.0))
                // Within one provider, fall back to its own window order.
                // Comparing labels would sort by superscript codepoint
                // (² before ¹) and scramble same-cycle pools.
                .then_with(|| a.2.order.cmp(&b.2.order))
        });
        lines.extend(
            flat.into_iter()
                .map(|(_, sigil, window)| (sigil, window, true)),
        );
    } else {
        for (sigil, windows) in &groups {
            for (index, window) in windows.iter().enumerate() {
                lines.push((sigil, window, index == 0));
            }
        }
    }

    let countdown_width = lines
        .iter()
        .map(|(_, window, _)| window.countdown.len())
        .max()
        .unwrap_or(0)
        .max(4);
    let group_breaks = config.vertical_sort != "urgency";
    for (index, (sigil, window, head)) in lines.iter().enumerate() {
        if group_breaks && *head && index > 0 {
            out.push('\n');
        }
        // The chip labels the provider block once. Continuation lines hold its
        // width but not its color: a tinted, letterless stub reads as the first
        // cells of the bar.
        let chip = if *head {
            format!(
                "{sigil}{:padding$}",
                "",
                padding = sigil_width - sigil.width()
            )
        } else {
            " ".repeat(sigil_width)
        };
        render_vertical_line(
            &mut out,
            config,
            options,
            VerticalLine {
                chip: &chip,
                chip_filled: *head,
                window,
                width,
                label_width,
                countdown_width,
            },
        );
        out.push('\n');
    }

    vertical_markers(&mut out, config, options);
    Ok(out)
}

// Freshness gets its own line; stale and degraded share a line.
fn vertical_markers(out: &mut String, config: &RenderConfig, options: RenderOptions) {
    let markers = FinalMarkers::new(config, options);
    let mut previous_state = false;
    for (text, state) in markers.iter() {
        if previous_state {
            out.push(' ');
        }
        style_text(
            out,
            text,
            Some(if state {
                &config.palette_countdown_warn
            } else {
                &config.palette_countdown
            }),
            Some(&config.palette_bg),
            if state { Weight::Bold } else { Weight::Normal },
            OutputFormat::Zellij,
            options.color,
        );
        if !state {
            out.push('\n');
        }
        previous_state = state;
    }
    if previous_state {
        out.push('\n');
    }
}

/// One window of the vertical view, already resolved to what a line needs.
struct VerticalWindow<'a> {
    label: String,
    countdown: String,
    remaining: i32,
    policy: crate::config::ThresholdPolicy,
    reset: Option<&'a str>,
    window: Option<i64>,
    /// Minutes until this window's own reset, for its countdown and for
    /// `urgency` ordering.
    minutes: Option<i64>,
    /// Position within the provider's own window list, so `urgency` ties keep
    /// CodexBar's ordering.
    order: usize,
    /// This provider's slice was carried forward and is past the stale
    /// horizon, even though the snapshot as a whole is current.
    stale: bool,
}

/// A window selected for the view, with the name it ended up carrying. A
/// positional slot starts nameless and can inherit the title of an extra that
/// republishes it.
struct PickedWindow<'a> {
    window: &'a UsageWindow,
    slot: Option<usize>,
    title: Option<&'a str>,
}

fn vertical_windows<'a>(
    record: &'a ProviderRecord,
    config: &RenderConfig,
    now_epoch: i64,
    stale: bool,
) -> Vec<VerticalWindow<'a>> {
    let Some(usage) = record.usage.as_ref() else {
        return Vec::new();
    };
    let slots = usage.render_slots();
    let extras = &usage.extra_rate_windows;

    // Positional slots are distinct measurements by definition and are never
    // deduplicated against each other: Cursor's Total/Auto/API report one
    // identical reset, horizon and usage, yet they are three separate pools.
    let mut picked: Vec<PickedWindow<'a>> = Vec::new();
    for (index, slot) in slots.iter().copied().enumerate() {
        if let Some(window) = slot {
            picked.push(PickedWindow {
                window,
                slot: Some(index),
                title: None,
            });
        }
    }
    // An extra that republishes a kept window does not earn a second line — but
    // it does carry the name CodexBar gave that measurement (Antigravity's
    // `Gemini weekly` / `Claude/GPT weekly`), so the title is transferred to the
    // slot instead of discarded with the duplicate.
    let present: Vec<&UsageWindow> = picked.iter().map(|slot| slot.window).collect();
    let known: Vec<(&NamedWindow, &UsageWindow)> = extras
        .iter()
        .filter(|named| has_known_extra_usage(named))
        .filter_map(|named| Some((named, named.window.as_ref()?)))
        .collect();
    let known_windows: Vec<&UsageWindow> = known.iter().map(|&(_, window)| window).collect();
    // Placeholders and kept windows draw no line, but one with a slot's exact
    // reset still claims that slot, so a near live extra is not its mirror.
    let quiet: Vec<&UsageWindow> = extras
        .iter()
        .filter(|named| measured_extra(named) && !has_known_extra_usage(named))
        .filter_map(|named| named.window.as_ref())
        .collect();
    let mirrors = mirror_extras(&record.provider, &present, &known_windows, &quiet);
    for (extra_index, &(named, window)) in known.iter().enumerate() {
        // Two slots can carry the same reading (both weekly pools unused), so
        // the next nameless match takes the title before a named one absorbs
        // the extra.
        let same = |kept: &PickedWindow<'_>| same_render_window(kept.window, window);
        if let Some(index) = picked
            .iter()
            .position(|kept| kept.title.is_none() && same(kept))
            .or_else(|| {
                // A model pool's mirror whose reset is a moment off its slot's.
                mirrors
                    .iter()
                    .position(|&mirror| mirror == Some(extra_index))
                    .filter(|&slot| present[slot].used_pct_floor() == window.used_pct_floor())
            })
            .or_else(|| picked.iter().position(same))
        {
            let kept = &mut picked[index];
            if kept.title.is_none() {
                kept.title = named.title.as_deref();
            }
            continue;
        }
        picked.push(PickedWindow {
            window,
            slot: None,
            title: named.title.as_deref(),
        });
    }

    let mut out: Vec<VerticalWindow<'a>> = Vec::with_capacity(picked.len());
    for (order, entry) in picked.iter().enumerate() {
        let horizon = horizon_label(entry.window.window_minutes());
        // A tag is only earned where the horizon alone cannot identify the
        // window. A named window sharing a horizon takes the strip's existing
        // superscript family tag (AGᴳ / AGᶜ), because the name is real
        // information. A nameless slot falls back to its slot ordinal, and only
        // when another nameless slot shares the horizon (Cursor's three monthly
        // pools): beside a named window the other tag already distinguishes it.
        let same_horizon =
            |other: &&PickedWindow<'_>| horizon_label(other.window.window_minutes()) == horizon;
        let shared_horizon = picked.iter().filter(same_horizon).count() > 1;
        let label = match (entry.title, entry.slot) {
            (Some(title), _) if shared_horizon => {
                format!("{horizon}{}", superscript(family_label(Some(title))))
            }
            (None, Some(index))
                if picked
                    .iter()
                    .filter(same_horizon)
                    .filter(|other| other.title.is_none() && other.slot.is_some())
                    .count()
                    > 1 =>
            {
                format!("{horizon}{}", ordinal_superscript(index))
            }
            _ => horizon,
        };
        let reset = entry.window.reset_value();
        let remaining = 100 - entry.window.used_pct_floor();
        let minutes = countdown_minutes(reset, now_epoch, stale, config);
        out.push(VerticalWindow {
            label,
            countdown: primary_label(minutes, remaining, reset),
            remaining,
            policy: config.window_policy(record, Some(entry.window)),
            reset,
            window: entry.window.window_minutes(),
            minutes,
            order,
            stale,
        });
    }
    out
}

/// Two records describe the same measured window: same horizon, same reset and
/// same usage. Usage is part of the identity because distinct pools legitimately
/// share a reset and horizon (Claude's weekly cap and its `Fable only` pool).
fn same_render_window(a: &UsageWindow, b: &UsageWindow) -> bool {
    a.window_minutes() == b.window_minutes()
        && a.reset_value() == b.reset_value()
        && a.used_pct_floor() == b.used_pct_floor()
}

/// Superscript digit for a positional slot, so same-cycle slots stay ordered
/// and distinguishable without inventing names CodexBar did not publish.
fn ordinal_superscript(index: usize) -> char {
    match index {
        0 => '¹',
        1 => '²',
        2 => '³',
        _ => '⁴',
    }
}

/// Compact horizon tag for a window length: `45m`, `5h`, `7d`, `1mo`. Cycles of
/// four weeks or more are labelled in months rather than raw days, because a 30d
/// and a 31d cycle are both "monthly" and printing the calendar length invites a
/// comparison that carries no meaning. Unknown lengths render `?` rather than a
/// guessed horizon.
fn horizon_label(minutes: Option<i64>) -> String {
    let Some(minutes) = minutes.filter(|minutes| *minutes > 0) else {
        return "?".into();
    };
    if minutes < 60 {
        return format!("{minutes}m");
    }
    if minutes < 1440 {
        return format!("{}h", minutes / 60);
    }
    let days = minutes / 1440;
    if days < 28 {
        return format!("{days}d");
    }
    format!("{}mo", (days + 15) / 30)
}

struct VerticalLine<'a> {
    chip: &'a str,
    /// A chip carrying a sigil is filled with the window's colour; a blank
    /// continuation chip stays on the page background, because a tinted,
    /// letterless stub reads as the leading cells of the bar.
    chip_filled: bool,
    window: &'a VerticalWindow<'a>,
    width: usize,
    label_width: usize,
    countdown_width: usize,
}

fn render_vertical_line(
    out: &mut String,
    config: &RenderConfig,
    options: RenderOptions,
    line: VerticalLine<'_>,
) {
    let format = OutputFormat::Zellij;
    let chunk_bg = &config.palette_bg;
    let surface = &config.palette_surface;
    let window = line.window;
    // The whole snapshot is old, or this provider's slice alone was carried
    // forward past the stale horizon.
    let stale = options.stale || window.stale;

    // No dim variant: the horizon is printed in its own column, so dimming would
    // restate a literal label at the cost of contrast.
    let color = if stale {
        config.palette_stale.clone()
    } else {
        config.severity_color(window.policy.severity(window.remaining), false)
    };
    // A stale snapshot cannot place a pacing marker, matching the strip's marker
    // suppression. The countdown still renders — it is the reading, not the
    // pacing — and its stale colour says the snapshot is old.
    let (marker_reset, marker_window) = if stale {
        (None, None)
    } else {
        (window.reset, window.window)
    };
    let time_color = if stale {
        config.palette_stale.as_str()
    } else if window
        .minutes
        .is_some_and(|value| value < window.policy.time)
    {
        config.palette_countdown_warn.as_str()
    } else {
        config.palette_countdown.as_str()
    };

    let chip_bg = if line.chip_filled { &color } else { chunk_bg };
    style_text(
        out,
        cap_text(format, &config.cap_left).as_ref(),
        Some(chip_bg),
        Some(chunk_bg),
        Weight::Normal,
        format,
        options.color,
    );
    style_text(
        out,
        line.chip,
        Some(chunk_bg),
        Some(chip_bg),
        Weight::Bold,
        format,
        options.color,
    );
    // Close the chip into a pill: with the numbers now outside the plate, the
    // right cap belongs to the chip, not to a trailing surface.
    style_text(
        out,
        cap_text(format, &config.cap_right).as_ref(),
        Some(chip_bg),
        Some(chunk_bg),
        Weight::Normal,
        format,
        options.color,
    );
    // The label sits outside the plate on the page background: sharing the
    // track's background hid where measurement begins.
    style_text(
        out,
        &format!(
            " {}{:padding$} ",
            window.label,
            "",
            padding = line.label_width - window.label.width()
        ),
        Some(&config.palette_countdown),
        Some(chunk_bg),
        Weight::Normal,
        format,
        options.color,
    );
    style_text(
        out,
        "▕",
        Some(chunk_bg),
        Some(surface),
        Weight::Normal,
        format,
        options.color,
    );

    let fill = filled_cells(window.remaining, line.width);
    let marker = elapsed_marker_cell(
        marker_reset,
        marker_window,
        line.width,
        options.now_epoch,
        config.reset_description_timezone_offset_minutes,
    );
    for cell in 0..line.width {
        let filled = cell < fill;
        // The pacing marker is a tick drawn *over* the track, so it never
        // consumes a measured cell: the cell it lands on keeps its fill state as
        // the background.
        let (glyph, fg) = if Some(cell) == marker {
            ("│", config.palette_elapsed.as_str())
        } else if filled {
            ("█", color.as_str())
        } else {
            ("█", surface.as_str())
        };
        let bg = if filled {
            color.as_str()
        } else {
            surface.as_str()
        };
        style_text(
            out,
            glyph,
            Some(fg),
            Some(bg),
            Weight::Normal,
            format,
            options.color,
        );
    }
    style_text(
        out,
        "▏",
        Some(chunk_bg),
        Some(surface),
        Weight::Normal,
        format,
        options.color,
    );

    if config.severity_glyphs {
        let marker = if stale {
            " "
        } else {
            window.policy.severity(window.remaining).marker()
        };
        style_text(
            out,
            marker,
            Some(&color),
            Some(chunk_bg),
            Weight::Bold,
            format,
            options.color,
        );
    }
    // The percentage is the primary reading, so it keeps full contrast and never
    // inherits a dimmed band.
    style_text(
        out,
        &format!(" {:>3}% ", window.remaining.clamp(0, 100)),
        Some(&color),
        Some(chunk_bg),
        Weight::Bold,
        format,
        options.color,
    );
    // Two-digit hours (`10:23`) need more room than `idle` or `1:23`.
    style_text(
        out,
        &format!("{:<width$}", window.countdown, width = line.countdown_width),
        Some(time_color),
        Some(chunk_bg),
        Weight::Bold,
        format,
        options.color,
    );
    // Four rows reading `1d` say nothing about *when*. This view has the columns
    // to answer it, so the clock is on unless the caller wants the line shorter.
    if config.vertical_reset_clock {
        let clock = window
            .reset
            .and_then(|value| {
                reset_clock(
                    value,
                    options.now_epoch,
                    config.reset_description_timezone_offset_minutes,
                )
            })
            .unwrap_or_else(|| "     ".into());
        style_text(
            out,
            &format!(" {clock}"),
            Some(&config.palette_countdown),
            Some(chunk_bg),
            Weight::Normal,
            format,
            options.color,
        );
    }
}

/// Model-pooled providers (auto-detected `dual2`) are split into one synthetic
/// per-family `dual` provider each (`AGᴳ`, `AGᶜ`); everything else renders
/// as-is. Each unit then flows through the normal dual path.
fn collect_units<'a>(records: &[&'a ProviderRecord], config: &RenderConfig) -> Vec<RenderUnit<'a>> {
    let mut units: Vec<RenderUnit<'a>> = Vec::new();
    for record in records {
        if is_errored(record) {
            units.push(RenderUnit::Error(record, provider_sigil(&record.provider)));
            continue;
        }
        match expand_pooled(record, config) {
            Some(families) => {
                for (sigil, synthetic) in families {
                    units.push(RenderUnit::Provider(Box::new(Cow::Owned(synthetic)), sigil));
                }
            }
            None => units.push(RenderUnit::Provider(
                Box::new(Cow::Borrowed(record)),
                provider_sigil(&record.provider),
            )),
        }
    }
    units
}

/// Why the strip has nothing to draw. The three cases need three different
/// user actions — enable a provider in CodexBar, fix the allow/exclude
/// lists, or simply wait — and collapsing them into one `AI idle` left the
/// most common first-run failure looking like healthy, unused quota.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyReason {
    /// Providers reported usable quota; none of it is consumed yet.
    Idle,
    /// CodexBar published no providers at all.
    NoProviders,
    /// Providers exist, but `providers`/`providers_exclude` removed them all.
    Filtered,
}

impl EmptyReason {
    /// The strip label. Kept to the `AI <word>` shape and width class of the
    /// existing idle label, because this text occupies a status bar. The
    /// machine-readable counterpart is `showy-quota-state`'s `emptyReason`.
    pub fn label(self) -> &'static str {
        match self {
            EmptyReason::Idle => "AI idle",
            EmptyReason::NoProviders => "AI none",
            EmptyReason::Filtered => "AI filtered",
        }
    }

    /// The `showy-quota-state` `emptyReason` token.
    pub fn token(self) -> &'static str {
        match self {
            EmptyReason::Idle => "idle",
            EmptyReason::NoProviders => "no-providers",
            EmptyReason::Filtered => "filtered",
        }
    }
}

fn filters_windows(config: &RenderConfig) -> bool {
    config.window_mode != "all"
        || ["primary", "secondary", "tertiary"]
            .iter()
            .any(|slot| !config.window_enabled(slot, None))
}

/// Classify an empty strip. `candidates` are the records that could have been
/// drawn (renderable or errored) before the provider filters ran.
pub(crate) fn empty_reason(total: usize, candidates: usize, config: &RenderConfig) -> EmptyReason {
    if total == 0 {
        return EmptyReason::NoProviders;
    }
    let filtering = !config.providers.is_empty() || !config.providers_exclude.is_empty();
    if (candidates > 0 && filtering) || filters_windows(config) {
        return EmptyReason::Filtered;
    }
    EmptyReason::Idle
}

fn render_records(
    records: &[ProviderRecord],
    total: usize,
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
) -> String {
    let mut records: Vec<&ProviderRecord> = records
        .iter()
        .filter(|record| is_renderable(record) || is_errored(record))
        .collect();
    let candidates = records.len();
    filter_and_sort(&mut records, config);
    let markers = FinalMarkers::new(config, options);
    let overflow = adaptive_records(
        &mut records,
        config,
        options,
        output_format,
        markers.width(),
    );
    let empty_label = (records.is_empty() && overflow == 0)
        .then(|| empty_reason(total, candidates, config).label());
    if records.is_empty() && config.width_budget > 0 {
        let body_width = empty_label.map_or_else(|| overflow_width(overflow), str::width);
        let marker_width = if empty_label.is_some() && output_format == OutputFormat::Tmux {
            0
        } else {
            markers.width()
        };
        if body_width + marker_width > config.width_budget {
            // Never truncate a provider, overflow count, or state marker.
            // An impossibly small budget produces an empty strip.
            return if output_format == OutputFormat::Zellij {
                "\n".into()
            } else {
                String::new()
            };
        }
    }

    let chunk_bg = &config.palette_bg;
    let countdown_warn = &config.palette_countdown_warn;
    let mut out = String::new();

    if let Some(label) = empty_label {
        dim(&mut out, output_format, options.color);
        match output_format {
            OutputFormat::Zellij => {
                out.push_str(label);
                reset(&mut out, output_format, options.color);
            }
            OutputFormat::Tmux => {
                style_text(
                    &mut out,
                    label,
                    Some(&config.palette_primary_unknown),
                    None,
                    Weight::Normal,
                    output_format,
                    options.color,
                );
                return out;
            }
        }
    } else {
        let units = collect_units(&records, config);
        for (idx, unit) in units.iter().enumerate() {
            if idx > 0 {
                separator_space(&mut out, output_format, chunk_bg, options.color);
            }
            match unit {
                RenderUnit::Provider(record, sigil) => {
                    render_provider(&mut out, record, sigil, config, options, output_format);
                }
                RenderUnit::Error(record, sigil) => render_error_provider(
                    &mut out,
                    record,
                    sigil,
                    config,
                    options,
                    output_format,
                    chunk_bg,
                ),
            }
        }
        if overflow > 0 {
            if !units.is_empty() {
                separator_space(&mut out, output_format, chunk_bg, options.color);
            }
            style_text(
                &mut out,
                &format!("+{overflow}"),
                Some(&config.palette_countdown),
                Some(chunk_bg),
                Weight::Normal,
                output_format,
                options.color,
            );
        }
    }

    for (text, state) in markers.iter() {
        separator_space(&mut out, output_format, chunk_bg, options.color);
        style_text(
            &mut out,
            text,
            Some(if state {
                countdown_warn
            } else {
                &config.palette_countdown
            }),
            Some(chunk_bg),
            if state { Weight::Bold } else { Weight::Normal },
            output_format,
            options.color,
        );
    }
    if output_format == OutputFormat::Zellij {
        out.push('\n');
    }
    out
}

fn freshness_suffix(config: &RenderConfig, freshness: Option<Freshness<'_>>) -> Option<String> {
    let freshness = freshness?;
    let age = match config.freshness.as_str() {
        "age" | "age+source" => {
            let seconds = freshness.age_seconds.max(0);
            Some(if seconds < 60 {
                format!("{seconds}s")
            } else if seconds < 3600 {
                format!("{}m", seconds / 60)
            } else if seconds < 86_400 {
                format!("{}h", seconds / 3600)
            } else {
                format!("{}d", seconds / 86_400)
            })
        }
        _ => None,
    };
    let source = match config.freshness.as_str() {
        "source" | "age+source" => match freshness.source {
            "serve" => Some("serve"),
            "cli" => Some("cli"),
            _ => None,
        },
        _ => None,
    };
    match (age, source) {
        (Some(age), Some(source)) => Some(format!("{age} {source}")),
        (Some(age), None) => Some(age),
        (None, Some(source)) => Some(source.into()),
        (None, None) => None,
    }
}

fn filter_and_sort(records: &mut Vec<&ProviderRecord>, config: &RenderConfig) {
    records.retain(|record| {
        (config.providers.is_empty() || contains(&config.providers, &record.provider))
            && !contains(&config.providers_exclude, &record.provider)
    });

    if !config.providers.is_empty() {
        let allow = &config.providers;
        records.sort_by(|a, b| provider_cmp(a, b, allow));
    } else if !config.provider_order.is_empty() {
        let order = &config.provider_order;
        records.sort_by(|a, b| provider_cmp(a, b, order));
    }
}

fn provider_cmp(a: &ProviderRecord, b: &ProviderRecord, order: &[String]) -> Ordering {
    let a_pos = position(order, &a.provider);
    let b_pos = position(order, &b.provider);
    a_pos.cmp(&b_pos).then_with(|| a.provider.cmp(&b.provider))
}

fn position(items: &[String], provider: &str) -> usize {
    items
        .iter()
        .position(|item| item == provider)
        .unwrap_or(1_000_000)
}

fn contains(items: &[String], provider: &str) -> bool {
    items.iter().any(|item| item == provider)
}

fn render_error_provider(
    out: &mut String,
    record: &ProviderRecord,
    sigil: &str,
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
    chunk_bg: &str,
) {
    debug_assert!(is_errored(record));
    if config.terminal_bar_mode == "portable"
        || config.mode_for(&record.provider) == Some("portable")
    {
        out.extend(sigil.chars().filter(char::is_ascii));
        out.push_str(" err");
        return;
    }
    let error_color = &config.palette_countdown_warn;
    let cap_left = cap_text(output_format, &config.cap_left);
    style_text(
        out,
        cap_left.as_ref(),
        Some(error_color),
        Some(chunk_bg),
        Weight::Normal,
        output_format,
        options.color,
    );
    style_text(
        out,
        sigil,
        Some(chunk_bg),
        Some(error_color),
        Weight::Bold,
        output_format,
        options.color,
    );
    let label = center_pad(
        &format!("{}err", config.error_glyph),
        output_format.bar_width(config),
    );
    style_text(
        out,
        &label,
        Some(error_color),
        Some(chunk_bg),
        Weight::Normal,
        output_format,
        options.color,
    );
    let cap_right = cap_text(output_format, &config.cap_right);
    style_text(
        out,
        cap_right.as_ref(),
        Some(chunk_bg),
        Some(chunk_bg),
        Weight::Normal,
        output_format,
        options.color,
    );
}

/// Center `text` within a field of `width` terminal cells by padding both sides
/// with spaces, so a short label (e.g. the error chunk) occupies the same
/// visual footprint as the indicator bar it replaces. Text at or beyond
/// `width` is returned unpadded.
fn center_pad(text: &str, width: usize) -> String {
    let len = text.width();
    if len >= width {
        return text.to_string();
    }
    let pad = width - len;
    let left = pad / 2;
    let right = pad - left;
    format!("{:left$}{text}{:right$}", "", "")
}

/// Colour for a provider's CodexBar incident indicator, or `None` when the
/// provider reports no incident. Mirrors the SketchyBar adapter's
/// `status_color_for_indicator` token for token, including its
/// case-sensitivity: an indicator CodexBar does not publish must leave the
/// chunk alone rather than guess a severity.
fn status_color<'a>(config: &'a RenderConfig, record: &ProviderRecord) -> Option<&'a str> {
    match crate::metrics::normalized_status_indicator(record)?.as_str() {
        "minor" | "maintenance" => Some(config.palette_primary_warn.as_str()),
        "major" | "critical" => Some(config.palette_primary_bad.as_str()),
        "unknown" => Some(config.palette_primary_unknown.as_str()),
        _ => None,
    }
}

/// The severity band a chunk was coloured with, reported so surfaces that
/// cannot carry colour inside the text itself can reproduce showy-quota's own
/// choice. See `RenderedRow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowBand {
    remaining: i32,
    dim: bool,
    severity: Severity,
}

fn render_provider(
    out: &mut String,
    record: &ProviderRecord,
    sigil: &str,
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
) -> RowBand {
    // A provider whose slice was carried forward greys exactly like a stale
    // strip, so every `options.stale` reader below — colours, markers,
    // countdown — sees the effective state for this chunk.
    let options = options.for_provider(&record.provider);
    let chunk_bg = &config.palette_bg;
    let stale_color = &config.palette_stale;
    let usage = record
        .usage
        .as_ref()
        .expect("renderable provider has usage");
    // Slots are semantic: primary/secondary/tertiary map to fixed rows and
    // roles. A window occupies a slot only when it reports a numeric
    // usedPercent. When the primary slot is absent the present windows
    // left-compact upward so the live window drives the primary row and
    // countdown (see Usage::render_slots).
    let slots = usage.render_slots();
    let [primary, secondary, tertiary] = slots;
    let primary_policy = config.window_policy(record, primary);
    let secondary_policy = config.window_policy(record, secondary);
    if config.terminal_bar_mode == "portable"
        || config.mode_for(&record.provider) == Some("portable")
    {
        let mut remaining = 100;
        let mut severity = primary_policy.severity(remaining);
        out.extend(sigil.chars().filter(char::is_ascii));
        for window in distinct_render_windows(&slots, &usage.extra_rate_windows, usize::MAX) {
            let value = 100 - window.used_pct_floor();
            if value <= remaining {
                remaining = value;
                severity = config.window_policy(record, Some(window)).severity(value);
            }
            let minutes = countdown_minutes(
                window.reset_value(),
                options.now_epoch,
                options.stale,
                config,
            );
            out.push_str(&format!(
                " {}%/{}",
                value.clamp(0, 100),
                primary_label(minutes, value, window.reset_value())
            ));
        }
        return RowBand {
            remaining,
            dim: false,
            severity,
        };
    }

    // Cursor-style shared-cycle pools (Total/Auto/API) report one resetsAt and
    // windowMinutes across their slots: parallel usage categories within a
    // single monthly budget, not a live tier over a longer cap. Keep them at
    // full brightness and draw a single pacing marker instead of dimming every
    // row and repeating the identical marker.
    let assembled_windows = distinct_render_windows(&slots, &usage.extra_rate_windows, 4);
    let bar_mode = terminal_mode_for_provider(
        config,
        &record.provider,
        tertiary.is_some(),
        pooled_auto(&record.provider, &slots, &usage.extra_rate_windows),
        assembled_windows.len(),
    );
    let quaternary = fourth_lane(&bar_mode, &assembled_windows);
    let shared = shared_cycle(&[primary, secondary, tertiary, quaternary]);

    let p_used = primary.map_or(-1, UsageWindow::used_pct_floor);
    let s_used = secondary.map_or(-1, UsageWindow::used_pct_floor);
    let p_remaining = if p_used >= 0 { 100 - p_used } else { 0 };
    let s_remaining = if s_used >= 0 { 100 - s_used } else { 0 };

    let p_reset = primary.and_then(UsageWindow::reset_value);
    let minutes = countdown_minutes(p_reset, options.now_epoch, options.stale, config);
    let countdown = if primary.is_some() {
        primary_label(minutes, p_remaining, p_reset)
    } else {
        // No primary window at all (e.g. Antigravity): nothing consumed and
        // nothing to count down, which is the existing "idle" contract.
        String::from("idle")
    };

    let time_color = if options.stale {
        config.palette_stale.as_str()
    } else if minutes.is_some_and(|m| m < primary_policy.time) {
        config.palette_countdown_warn.as_str()
    } else {
        config.palette_countdown.as_str()
    };

    let surface_color = &config.palette_surface;
    let p_long = !shared && is_long_window(primary, config.dim_window_minutes);
    let s_long = !shared && is_long_window(secondary, config.dim_window_minutes);
    // Only mono4 still assembles per-pool family lanes here; dual2 pooled
    // providers are pre-expanded into standalone dual records upstream.
    let families = if bar_mode == "mono4" {
        pool_families(
            &record.provider,
            &slots,
            &usage.extra_rate_windows,
            config,
            options.stale,
        )
    } else {
        Vec::new()
    };
    let mut primary_color = config.severity_color(primary_policy.severity(p_remaining), p_long);
    let mut secondary_color = config.severity_color(secondary_policy.severity(s_remaining), s_long);

    // Lanes for the single-color stacked bodies. mono3 uses the three positional
    // slots (absent slots stay empty and never shift up); mono4 uses the
    // assembled per-pool windows.
    let mut mono_lanes: Vec<Lane> = match bar_mode.as_str() {
        "mono4" if assembled_windows.len() >= 4 => {
            let family_lanes: Vec<Lane> = families
                .iter()
                .take(2)
                .flat_map(|family| [family.top, family.bottom])
                .collect();
            if family_lanes.iter().filter(|lane| lane.present).count() >= 4 {
                family_lanes
            } else {
                assembled_windows
                    .iter()
                    .take(4)
                    .map(|window| Lane::from_window(window, config, options.stale))
                    .collect()
            }
        }
        // The shell mono3 fallback refreshes its assembled-window reset fields
        // after the stale marker-clearing branch; preserve that byte contract.
        // The mono4 fallback above passes the effective stale flag so a stale
        // provider clears its pacing markers; this branch must do the same,
        // or a stale mono3 provider keeps markers while its chunk is grey.
        "mono3" if tertiary.is_none() && assembled_windows.len() >= 3 => assembled_windows
            .iter()
            .take(3)
            .map(|window| Lane::from_window(window, config, options.stale))
            .collect(),
        "mono3" => [primary, secondary, tertiary]
            .into_iter()
            .map(|slot| Lane::from_slot(slot, config, options.stale))
            .collect(),
        _ => Vec::new(),
    };
    if shared {
        for lane in &mut mono_lanes {
            lane.is_long = false;
        }
    }
    let mut band = RowBand {
        remaining: p_remaining,
        dim: p_long,
        severity: primary_policy.severity(p_remaining),
    };
    let mut mono_color = if mono_lanes.is_empty() {
        String::new()
    } else {
        let (remaining, dim) = mono_chunk_band(config, &mono_lanes);
        let representative = if config.mono_color_mode == "primary" {
            mono_lanes.first()
        } else {
            mono_lanes
                .iter()
                .filter(|lane| lane.present)
                .min_by_key(|lane| lane.remaining)
        };
        let policy = config.window_policy(record, representative.and_then(|lane| lane.source));
        let severity = policy.severity(remaining);
        band = RowBand {
            remaining,
            dim,
            severity,
        };
        let color = config.severity_color(severity, dim);
        primary_color.clone_from(&color);
        color
    };
    if options.stale {
        primary_color = stale_color.to_string();
        secondary_color = stale_color.to_string();
        mono_color = stale_color.to_string();
    }

    // The sigil pill (cap, chip, separator) carries PROVIDER state; the bars
    // carry quota state. An active CodexBar incident therefore recolours the
    // pill and leaves the bars reading their real remaining percentages, so
    // "the provider is down" never looks like "you are out of quota". Stale
    // wins: a snapshot too old to trust cannot vouch for an incident either.
    let pill_color = match status_color(config, record) {
        Some(color) if !options.stale => color.to_string(),
        _ => primary_color.clone(),
    };
    let separator_fg = chunk_bg;
    let cap_left = cap_text(output_format, &config.cap_left);
    style_text(
        out,
        cap_left.as_ref(),
        Some(&pill_color),
        Some(chunk_bg),
        Weight::Normal,
        output_format,
        options.color,
    );
    style_text(
        out,
        sigil,
        Some(chunk_bg),
        Some(&pill_color),
        Weight::Bold,
        output_format,
        options.color,
    );
    style_text(
        out,
        "▕",
        Some(separator_fg),
        Some(&pill_color),
        Weight::Normal,
        output_format,
        options.color,
    );

    let marker_primary_reset = if options.stale { None } else { p_reset };
    let marker_primary_window = if options.stale {
        None
    } else {
        primary.and_then(UsageWindow::window_minutes)
    };
    let marker_secondary_reset = if options.stale || shared {
        None
    } else {
        secondary.and_then(UsageWindow::reset_value)
    };
    let marker_secondary_window = if options.stale || shared {
        None
    } else {
        secondary.and_then(UsageWindow::window_minutes)
    };
    if !mono_lanes.is_empty() {
        let markers = mono_marker_cells(
            config,
            &mono_lanes,
            output_format.bar_width(config),
            options.now_epoch,
        );
        mono_lane_bar(
            out,
            config,
            options,
            output_format,
            &mono_lanes,
            &mono_color,
            &markers,
        );
    } else if primary.is_some() && secondary.is_none() && tertiary.is_none() {
        // Exactly one live window (a lone primary, e.g. Codex once the 5h
        // limit is dropped): one full-height bar, no empty second row. A
        // middle gap ([primary, None, tertiary]) keeps the dual body so the
        // tertiary is not dropped.
        single_metric_bar(
            out,
            config,
            options,
            output_format,
            SingleArgs {
                remaining: p_remaining,
                reset: marker_primary_reset,
                window: marker_primary_window,
                color: &primary_color,
            },
        );
    } else {
        dual_metric_bar(
            out,
            config,
            options,
            output_format,
            DualArgs {
                p_remaining,
                s_remaining,
                p_reset: marker_primary_reset,
                p_window: marker_primary_window,
                s_reset: marker_secondary_reset,
                s_window: marker_secondary_window,
                primary_color: &primary_color,
                secondary_color: &secondary_color,
            },
        );
    }

    if config.severity_glyphs && !options.stale {
        style_text(
            out,
            band.severity.marker(),
            Some(&primary_color),
            Some(surface_color),
            Weight::Bold,
            output_format,
            options.color,
        );
    }
    style_text(
        out,
        &countdown,
        Some(time_color),
        Some(surface_color),
        Weight::Bold,
        output_format,
        options.color,
    );
    let cap_right = cap_text(output_format, &config.cap_right);
    style_text(
        out,
        cap_right.as_ref(),
        Some(surface_color),
        Some(chunk_bg),
        Weight::Normal,
        output_format,
        options.color,
    );
    band
}

/// A window is "long-horizon" (a weekly/monthly cap, rendered dimmed) when it
/// reports a windowMinutes at or beyond the dim threshold. Windows without a
/// known horizon stay bright.
fn is_long_window(window: Option<&UsageWindow>, dim_window_minutes: i64) -> bool {
    window
        .and_then(UsageWindow::window_minutes)
        .is_some_and(|minutes| minutes >= dim_window_minutes)
}

/// The fourth assembled window when the body draws it. Only `mono4` has a
/// fourth lane; elsewhere an extra window is not on the strip, so it must not
/// change how the drawn pools look.
fn fourth_lane<'a>(mode: &str, assembled: &[&'a UsageWindow]) -> Option<&'a UsageWindow> {
    (mode == "mono4")
        .then(|| assembled.get(3).copied())
        .flatten()
}

/// True when at least two present render slots share one billing cycle:
/// identical non-null resetsAt/resetDescription and windowMinutes. Cursor's
/// Total/Auto/API pools are parallel usage categories inside a single monthly
/// budget rather than a live tier over a longer cap, so renderers keep them at
/// full brightness and draw a single pacing marker. Any present slot missing a
/// reset/window, or differing from the others, disqualifies the set.
fn shared_cycle(slots: &[Option<&UsageWindow>]) -> bool {
    let mut reference: Option<(&str, i64)> = None;
    let mut count = 0u32;
    for window in slots.iter().copied().flatten() {
        let (Some(reset), Some(minutes)) = (window.reset_value(), window.window_minutes()) else {
            return false;
        };
        match reference {
            None => reference = Some((reset, minutes)),
            Some(prev) if prev == (reset, minutes) => {}
            Some(_) => return false,
        }
        count += 1;
    }
    count >= 2
}

struct DualArgs<'a> {
    p_remaining: i32,
    s_remaining: i32,
    p_reset: Option<&'a str>,
    p_window: Option<i64>,
    s_reset: Option<&'a str>,
    s_window: Option<i64>,
    primary_color: &'a str,
    secondary_color: &'a str,
}

fn dual_metric_bar(
    out: &mut String,
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
    args: DualArgs<'_>,
) {
    let width = output_format.bar_width(config);
    let surface_color = &config.palette_surface;
    let elapsed_color = &config.palette_elapsed;
    let p_fill = filled_cells(args.p_remaining, width);
    let s_fill = filled_cells(args.s_remaining, width);
    let p_marker = elapsed_marker_cell(
        args.p_reset,
        args.p_window,
        width,
        options.now_epoch,
        config.reset_description_timezone_offset_minutes,
    );
    let s_marker = elapsed_marker_cell(
        args.s_reset,
        args.s_window,
        width,
        options.now_epoch,
        config.reset_description_timezone_offset_minutes,
    );

    for i in 0..width {
        // Top half = primary window, bottom half = secondary window. Each row
        // shows its own pacing marker via the elapsed color: primary on the
        // foreground of the upper-half-block, secondary on the background.
        let top_color = if Some(i) == p_marker {
            elapsed_color
        } else if i < p_fill {
            args.primary_color
        } else {
            surface_color
        };
        let bottom_color = if Some(i) == s_marker {
            elapsed_color
        } else if i < s_fill {
            args.secondary_color
        } else {
            surface_color
        };
        style_text(
            out,
            "▀",
            Some(top_color),
            Some(bottom_color),
            Weight::Normal,
            output_format,
            options.color,
        );
    }
    style_text(
        out,
        "▏",
        Some(&config.palette_bg),
        Some(surface_color),
        Weight::Normal,
        output_format,
        options.color,
    );
}

/// Arguments for the single full-height bar body.
struct SingleArgs<'a> {
    remaining: i32,
    reset: Option<&'a str>,
    window: Option<i64>,
    color: &'a str,
}

/// Render a single full-height bar (`█`) for a provider with exactly one live
/// window — e.g. Codex once OpenAI removed the 5h limit, leaving only the
/// weekly cap. One limit is one bar: this avoids a half-empty dual row or a
/// lone sextant lane stranded above empty rows.
fn single_metric_bar(
    out: &mut String,
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
    args: SingleArgs<'_>,
) {
    let width = output_format.bar_width(config);
    let surface_color = &config.palette_surface;
    let elapsed_color = &config.palette_elapsed;
    let fill = filled_cells(args.remaining, width);
    let marker = elapsed_marker_cell(
        args.reset,
        args.window,
        width,
        options.now_epoch,
        config.reset_description_timezone_offset_minutes,
    );
    for i in 0..width {
        let cell_color = if Some(i) == marker {
            elapsed_color
        } else if i < fill {
            args.color
        } else {
            surface_color
        };
        style_text(
            out,
            "█",
            Some(cell_color),
            Some(surface_color),
            Weight::Normal,
            output_format,
            options.color,
        );
    }
    style_text(
        out,
        "▏",
        Some(&config.palette_bg),
        Some(surface_color),
        Weight::Normal,
        output_format,
        options.color,
    );
}

#[derive(Clone, Copy)]
struct Lane<'a> {
    remaining: i32,
    source: Option<&'a UsageWindow>,
    reset: Option<&'a str>,
    window: Option<i64>,
    is_long: bool,
    present: bool,
}

impl<'a> Lane<'a> {
    fn empty() -> Lane<'a> {
        Lane {
            remaining: 0,
            source: None,
            reset: None,
            window: None,
            is_long: false,
            present: false,
        }
    }

    fn from_window(window: &'a UsageWindow, config: &RenderConfig, stale: bool) -> Lane<'a> {
        Lane {
            remaining: 100 - window.used_pct_floor(),
            source: Some(window),
            reset: if stale { None } else { window.reset_value() },
            window: if stale { None } else { window.window_minutes() },
            is_long: window
                .window_minutes()
                .is_some_and(|minutes| minutes >= config.dim_window_minutes),
            present: true,
        }
    }

    fn from_slot(slot: Option<&'a UsageWindow>, config: &RenderConfig, stale: bool) -> Lane<'a> {
        match slot {
            Some(window) => Lane::from_window(window, config, stale),
            None => Lane {
                remaining: 0,
                source: None,
                reset: None,
                window: None,
                is_long: false,
                present: false,
            },
        }
    }

    fn from_named(named: &'a NamedWindow, config: &RenderConfig, stale: bool) -> Lane<'a> {
        match named.window.as_ref() {
            // A kept window (see `has_known_extra_usage`) reads as unknown.
            Some(window) if named.usage_known != Some(false) && named.last_known_at.is_none() => {
                Lane::from_window(window, config, stale)
            }
            _ => Lane {
                remaining: 0,
                source: None,
                reset: None,
                window: None,
                is_long: false,
                present: false,
            },
        }
    }
}

/// The representative window for a stacked chunk (mono3/mono4): its remaining
/// percentage, and whether every present lane is a long-horizon cap (which is
/// what dims the chunk).
fn mono_chunk_band(config: &RenderConfig, lanes: &[Lane<'_>]) -> (i32, bool) {
    let remaining = if config.mono_color_mode == "primary" {
        lanes.first().map_or(0, |lane| lane.remaining)
    } else {
        lanes
            .iter()
            .filter(|lane| lane.present)
            .map(|lane| lane.remaining)
            .min()
            .unwrap_or(0)
    };
    let mut any = false;
    let mut all_long = true;
    for lane in lanes.iter().filter(|lane| lane.present) {
        any = true;
        all_long &= lane.is_long;
    }
    (remaining, any && all_long)
}

/// Resolve the configured marker slots to (column, color) pairs. The first
/// marker uses `palette_elapsed`, the rest `palette_elapsed_long`; markers whose
/// window has no parseable reset (or are stale) are dropped.
fn mono_marker_cells<'a>(
    config: &'a RenderConfig,
    lanes: &[Lane<'_>],
    width: usize,
    now_epoch: i64,
) -> Vec<(usize, &'a str)> {
    let colors = [
        config.palette_elapsed.as_str(),
        config.palette_elapsed_long.as_str(),
    ];
    let mut cells = Vec::new();
    let mut emitted = 0usize;
    for name in &config.mono_markers {
        let index = match name.as_str() {
            "primary" => 0,
            "secondary" => 1,
            "tertiary" => 2,
            "quaternary" => 3,
            _ => continue,
        };
        let Some(lane) = lanes.get(index) else {
            continue;
        };
        if !lane.present {
            continue;
        }
        let Some(col) = elapsed_marker_cell(
            lane.reset,
            lane.window,
            width,
            now_epoch,
            config.reset_description_timezone_offset_minutes,
        ) else {
            continue;
        };
        cells.push((col, colors[emitted.min(colors.len() - 1)]));
        emitted += 1;
    }
    cells
}

/// Render the single-color stacked body: three lanes pack into sextants, four
/// into octants. Each configured marker replaces its column with a colored `│`.
fn mono_lane_bar(
    out: &mut String,
    config: &RenderConfig,
    options: RenderOptions,
    output_format: OutputFormat,
    lanes: &[Lane<'_>],
    mono_color: &str,
    markers: &[(usize, &str)],
) {
    let width = output_format.bar_width(config);
    let surface_color = &config.palette_surface;
    let fills: Vec<usize> = lanes
        .iter()
        .map(|lane| filled_cells(lane.remaining, width))
        .collect();
    let octant = lanes.len() >= 4;
    for i in 0..width {
        if let Some((_, color)) = markers.iter().find(|(col, _)| *col == i) {
            style_text(
                out,
                "│",
                Some(color),
                Some(surface_color),
                Weight::Normal,
                output_format,
                options.color,
            );
            continue;
        }
        let mut mask = 0i32;
        for (index, &fill) in fills.iter().enumerate() {
            if i < fill {
                mask |= 1 << index;
            }
        }
        let glyph = if octant {
            octant_mask_char(mask)
        } else {
            sextant_mask_char(mask)
        };
        let cell_color = if mask == 0 { surface_color } else { mono_color };
        style_text(
            out,
            glyph,
            Some(cell_color),
            Some(surface_color),
            Weight::Normal,
            output_format,
            options.color,
        );
    }
    style_text(
        out,
        "▏",
        Some(&config.palette_bg),
        Some(surface_color),
        Weight::Normal,
        output_format,
        options.color,
    );
}

/// 4-lane (2x4) octant glyph for a full-width row mask: bit0 = top lane ...
/// bit3 = bottom lane. Combinations absent from the Unicode 16 octant block fall
/// back to the matching quarter/half/full block element.
fn octant_mask_char(mask: i32) -> &'static str {
    match mask & 0b1111 {
        0b0000 => " ",
        0b0001 => "\u{1FB82}",
        0b0010 => "\u{1CD06}",
        0b0011 => "\u{2580}",
        0b0100 => "\u{1CD27}",
        0b0101 => "\u{1CD2A}",
        0b0110 => "\u{1CD33}",
        0b0111 => "\u{1FB85}",
        0b1000 => "\u{2582}",
        0b1001 => "\u{1CDAE}",
        0b1010 => "\u{1CDB7}",
        0b1011 => "\u{1CDBA}",
        0b1100 => "\u{2584}",
        0b1101 => "\u{1CDDD}",
        0b1110 => "\u{2586}",
        _ => "\u{2588}",
    }
}

struct Family<'a> {
    top: Lane<'a>,
    bottom: Lane<'a>,
}

/// Group semantic model families into short/live and long/cap lanes.
/// Positional slots not carried by a measured extra form a leading main family.
/// Unknown extras keep their empty lane but cannot replace a measured slot.
fn pool_families<'a>(
    provider: &str,
    slots: &[Option<&'a UsageWindow>; 3],
    extras: &'a [NamedWindow],
    config: &RenderConfig,
    stale: bool,
) -> Vec<Family<'a>> {
    let mut families: Vec<Family<'a>> = Vec::new();
    let unmatched = unmatched_slots(provider, slots, extras);
    if let Some(main) = main_family(&unmatched, config, stale) {
        families.push(main);
    }
    for family in extra_families(provider, extras) {
        let Some(first) = family.windows.first() else {
            continue;
        };
        families.push(Family {
            top: Lane::from_named(first, config, stale),
            bottom: if family.windows.len() > 1 {
                Lane::from_named(family.windows.last().unwrap(), config, stale)
            } else {
                Lane::empty()
            },
        });
    }
    families
}

/// True when an extra carries a numeric, measured usage value that CodexBar
/// still sends. The terminal strips have no per-window stale style, so a
/// window the fetcher kept after CodexBar stopped sending it
/// (`showyQuotaLastKnownAt`) reads as unknown there, like a `usageKnown:false`
/// placeholder: an empty lane, never last-known numbers drawn as live.
pub(crate) fn has_known_extra_usage(named: &NamedWindow) -> bool {
    named.usage_known != Some(false)
        && named.last_known_at.is_none()
        && named
            .window
            .as_ref()
            .is_some_and(|window| window.used_percent.is_some())
}

/// Present positional slots that no known extra window carries
/// ([`mirrored_slots`]).
fn unmatched_slots<'a>(
    provider: &str,
    slots: &[Option<&'a UsageWindow>; 3],
    extras: &[NamedWindow],
) -> Vec<&'a UsageWindow> {
    let present: Vec<&'a UsageWindow> = slots.iter().flatten().copied().collect();
    let known: Vec<&UsageWindow> = extras
        .iter()
        .filter(|named| has_known_extra_usage(named))
        .filter_map(|named| named.window.as_ref())
        .collect();
    let mirrored = mirrored_slots(provider, &present, &known);
    present
        .into_iter()
        .zip(mirrored)
        .filter_map(|(slot, mirrored)| (!mirrored).then_some(slot))
        .collect()
}

/// First alphanumeric of a title, uppercased, as the per-family tag.
pub(crate) fn family_label(title: Option<&str>) -> char {
    title
        .and_then(|title| title.chars().find(|c| c.is_alphanumeric()))
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or('?')
}

/// Build the leading "main" family from positional slots not represented in the
/// extras: shortest horizon on top (live), longest on the bottom (cap). `None`
/// when every slot is subsumed.
fn main_family<'a>(
    unmatched: &[&'a UsageWindow],
    config: &RenderConfig,
    stale: bool,
) -> Option<Family<'a>> {
    let mut sorted = unmatched.to_vec();
    sorted.sort_by_key(|window| window.window_minutes().unwrap_or(i64::MAX));
    let top = *sorted.first()?;
    let bottom = *sorted.last()?;
    Some(Family {
        top: Lane::from_window(top, config, stale),
        bottom: if std::ptr::eq(top, bottom) {
            Lane::empty()
        } else {
            Lane::from_window(bottom, config, stale)
        },
    })
}

/// Up to `max` renderable windows for collapse decisions and non-pooled
/// mono4/mono3 fallback lanes: positional slots first, then extra rate windows
/// with known usage. This mirrors the shell jq row builder byte-for-byte,
/// including preserving duplicate render-window keys.
fn distinct_render_windows<'a>(
    slots: &[Option<&'a UsageWindow>; 3],
    extras: &'a [NamedWindow],
    max: usize,
) -> Vec<&'a UsageWindow> {
    let mut out: Vec<&'a UsageWindow> = Vec::new();
    for window in slots.iter().copied().flatten() {
        out.push(window);
        if out.len() >= max {
            return out;
        }
    }
    for named in extras {
        if !has_known_extra_usage(named) {
            continue;
        }
        let Some(window) = named.window.as_ref() else {
            continue;
        };
        out.push(window);
        if out.len() >= max {
            return out;
        }
    }
    out
}

/// A provider is model-pooled in `auto` mode when known `extraRateWindows`
/// carry every present positional slot (matched on windowMinutes + canonical
/// reset): the extras are then the canonical, complete dataset, so per-pool
/// families drive the bar instead of the (possibly cross-family) positional
/// slots.
fn pooled_auto(provider: &str, slots: &[Option<&UsageWindow>; 3], extras: &[NamedWindow]) -> bool {
    let present_extras = extras
        .iter()
        .filter(|named| has_known_extra_usage(named))
        .count();
    if present_extras == 0 {
        return false;
    }
    // A coincidental (windowMinutes, reset) collision between a positional slot
    // and a single extra (e.g. Codex's main weekly vs its Spark weekly) is not
    // model pooling. Require the extras to carry MORE pools than the positional
    // view exposes, so they are genuinely the canonical superset rather than a
    // same-shaped parallel pool.
    let present_positional = slots.iter().flatten().count();
    if present_extras <= present_positional {
        return false;
    }
    unmatched_slots(provider, slots, extras).is_empty()
}

/// Keep every named family, including families whose windows visibility hides.
/// Stable semantic order preserves pool item identities across horizon filters.
pub(crate) struct ExtraFamily<'a> {
    pub title: &'a str,
    pub windows: Vec<&'a NamedWindow>,
}

pub(crate) fn extra_families<'a>(
    provider: &str,
    extras: &'a [NamedWindow],
) -> Vec<ExtraFamily<'a>> {
    let mut families: BTreeMap<String, ExtraFamily<'a>> = BTreeMap::new();
    for (index, extra) in extras.iter().enumerate() {
        let title = extra.title.as_deref().map(family_stem).unwrap_or_default();
        let id = extra.id.as_deref().map(family_stem).unwrap_or_default();
        let (key, title) = if extras_are_model_pools(provider) {
            if [extra.id.as_deref(), extra.title.as_deref()]
                .into_iter()
                .flatten()
                .any(|value| {
                    value
                        .as_bytes()
                        .windows(6)
                        .any(|part| part.eq_ignore_ascii_case(b"gemini"))
                })
            {
                ("0-gemini".to_owned(), "Gemini")
            } else {
                ("1-other".to_owned(), "Claude + GPT")
            }
        } else if !title.is_empty() {
            (title.to_lowercase(), title)
        } else if !id.is_empty() {
            (id.to_lowercase(), id)
        } else {
            (format!("~{index}"), "Model pool")
        };
        let family = families.entry(key).or_insert_with(|| ExtraFamily {
            title,
            windows: Vec::new(),
        });
        if extra
            .window
            .as_ref()
            .is_some_and(|window| window.used_percent.is_some())
        {
            family.windows.push(extra);
        }
    }
    families
        .into_values()
        .map(|mut family| {
            family.windows.sort_by(|a, b| {
                a.window
                    .as_ref()
                    .and_then(UsageWindow::window_minutes)
                    .cmp(&b.window.as_ref().and_then(UsageWindow::window_minutes))
                    .then_with(|| a.id.cmp(&b.id))
                    .then_with(|| a.title.cmp(&b.title))
            });
            family
        })
        .collect()
}

/// Strip only trailing horizon words; never pair unrelated adjacent extras.
fn family_stem(mut value: &str) -> &str {
    value = value.trim();
    while let Some((index, separator)) = value
        .char_indices()
        .rev()
        .find(|(_, c)| matches!(*c, ' ' | '-' | '_'))
    {
        let suffix = &value[index + separator.len_utf8()..];
        let horizon = [
            "session", "cap", "weekly", "daily", "monthly", "window", "week", "day", "month",
        ]
        .iter()
        .any(|word| suffix.eq_ignore_ascii_case(word))
            || suffix
                .strip_suffix(['m', 'h', 'd', 'w'])
                .is_some_and(|number| {
                    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
                });
        if !horizon {
            break;
        }
        value = value[..index].trim_end_matches([' ', '-', '_']);
    }
    value
}

/// Owned per-family windows for the split: a model-pooled provider becomes one
/// synthetic `dual` provider per pool (top = short/live, bottom = long/cap).
/// Mirrors `pool_families` grouping but yields cloned `UsageWindow`s so each
/// record flows through the normal `dual` path. `usageKnown:false` placeholders
/// keep their visual pairing slot but cannot replace a positional measurement.
struct FamilyWindows {
    label: char,
    primary: UsageWindow,
    secondary: Option<UsageWindow>,
}

fn family_windows(
    provider: &str,
    slots: &[Option<&UsageWindow>; 3],
    extras: &[NamedWindow],
) -> Vec<FamilyWindows> {
    let mut families: Vec<FamilyWindows> = Vec::new();
    let mut unmatched = unmatched_slots(provider, slots, extras);
    if !unmatched.is_empty() {
        unmatched.sort_by_key(|window| window.window_minutes().unwrap_or(i64::MAX));
        let secondary = if unmatched.len() > 1 {
            Some(unmatched[unmatched.len() - 1].clone())
        } else {
            None
        };
        families.push(FamilyWindows {
            label: family_label(Some(provider)),
            primary: unmatched[0].clone(),
            secondary,
        });
    }
    for family in extra_families(provider, extras) {
        let Some(first) = family.windows.first() else {
            continue;
        };
        families.push(FamilyWindows {
            label: family_label(Some(family.title)),
            primary: named_window(first),
            secondary: (family.windows.len() > 1)
                .then(|| named_window(family.windows.last().unwrap())),
        });
    }
    families
}

/// Clone a named extra's window, clearing `usedPercent` for `usageKnown:false`
/// placeholders so the lane renders empty rather than as fake live quota.
fn named_window(named: &NamedWindow) -> UsageWindow {
    let mut window = named.window.clone().unwrap_or(UsageWindow {
        used_percent: None,
        resets_at: None,
        reset_description: None,
        window_minutes: None,
    });
    if !has_known_extra_usage(named) {
        window.used_percent = None;
    }
    window
}

/// Superscript form of a family initial for the split sigil (`AG` -> `AGᴳ`),
/// falling back to the plain letter where no modifier-letter glyph exists.
fn superscript(label: char) -> char {
    match label.to_ascii_uppercase() {
        'A' => 'ᴬ',
        'B' => 'ᴮ',
        'C' => 'ᶜ',
        'D' => 'ᴰ',
        'E' => 'ᴱ',
        'F' => 'ᶠ',
        'G' => 'ᴳ',
        'H' => 'ᴴ',
        'I' => 'ᴵ',
        'J' => 'ᴶ',
        'K' => 'ᴷ',
        'L' => 'ᴸ',
        'M' => 'ᴹ',
        'N' => 'ᴺ',
        'O' => 'ᴼ',
        'P' => 'ᴾ',
        'R' => 'ᴿ',
        'S' => 'ˢ',
        'T' => 'ᵀ',
        'U' => 'ᵁ',
        'W' => 'ᵂ',
        'X' => 'ˣ',
        'Z' => 'ᶻ',
        other => other,
    }
}

/// Expand a model-pooled provider into one synthetic `dual` provider per pool
/// (`AGᴳ`, `AGᶜ`). `Some` only when the resolved mode is `dual2` with >=2
/// families; a single pool (or any other mode, e.g. `mono4`) renders normally.
fn expand_pooled(
    record: &ProviderRecord,
    config: &RenderConfig,
) -> Option<Vec<(String, ProviderRecord)>> {
    let usage = record.usage.as_ref()?;
    let slots = usage.render_slots();
    let pooled = pooled_auto(&record.provider, &slots, &usage.extra_rate_windows);
    let mode = terminal_mode_for_provider(
        config,
        &record.provider,
        slots[2].is_some(),
        pooled,
        distinct_render_windows(&slots, &usage.extra_rate_windows, 4).len(),
    );
    if mode != "dual2" {
        return None;
    }
    let families = family_windows(&record.provider, &slots, &usage.extra_rate_windows);
    if families.len() < 2 {
        return None;
    }
    let base = provider_sigil(&record.provider);
    Some(
        families
            .into_iter()
            .take(2)
            .map(|family| {
                let sigil = format!("{base}{}", superscript(family.label));
                let synthetic = ProviderRecord {
                    provider: record.provider.clone(),
                    error: None,
                    usage: Some(Usage {
                        primary: Some(family.primary),
                        secondary: family.secondary,
                        tertiary: None,
                        ..Usage::default()
                    }),
                    // The pooled chunk is still this provider's slice: carry
                    // the incident so the tint follows the expansion.
                    status: record.status.clone(),
                    ..ProviderRecord::default()
                };
                (sigil, synthetic)
            })
            .collect(),
    )
}

fn filled_cells(remaining: i32, width: usize) -> usize {
    let remaining = remaining.clamp(0, 100) as usize;
    let mut filled = remaining * width / 100;
    if remaining > 0 && filled == 0 {
        filled = 1;
    }
    filled
}

fn sextant_mask_char(mask: i32) -> &'static str {
    match mask {
        0 => " ",
        1 => "🬂",
        2 => "🬋",
        3 => "🬎",
        4 => "🬭",
        5 => "🬰",
        6 => "🬹",
        7 => "█",
        _ => " ",
    }
}

fn elapsed_marker_cell(
    reset_at: Option<&str>,
    window_minutes: Option<i64>,
    width: usize,
    now_epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<usize> {
    let window_minutes = window_minutes?;
    if window_minutes <= 0 || width == 0 {
        return None;
    }
    let reset_epoch = reset_epoch(reset_at?, now_epoch, reset_description_offset_minutes)?;
    let duration = window_minutes.checked_mul(60)?;
    let start_epoch = reset_epoch.checked_sub(duration)?;
    // Widen to i128 before the subtraction: `now_epoch` is externally settable
    // (SHOWY_QUOTA_NOW_EPOCH) and `start_epoch` can be a large negative i64, so a
    // plain i64 subtraction could overflow (panic in debug, wrap in release).
    let elapsed = ((now_epoch as i128 - start_epoch as i128).clamp(0, duration as i128)) as i64;
    // Compute in u64 so a large window_minutes does not truncate/overflow when
    // cast to a 32-bit usize on wasm32; the quotient is <= width and fits usize.
    let remaining = (duration - elapsed) as u64;
    let mut marker = (remaining.saturating_mul(width as u64) / duration as u64) as usize;
    if marker >= width {
        marker = width - 1;
    }
    Some(marker)
}

fn terminal_mode_for_provider(
    config: &RenderConfig,
    provider: &str,
    has_tertiary: bool,
    pooled: bool,
    assembled_window_count: usize,
) -> String {
    if config.terminal_bar_mode == "portable" || config.mode_for(provider) == Some("portable") {
        return "portable".into();
    }
    let requested = match config.terminal_bar_mode.as_str() {
        "dual" => "dual",
        "dual2" => "dual2",
        "mono3" => "mono3",
        "mono4" => "mono4",
        // `auto`: explicit per-provider override, else the family body for an
        // auto-detected model-pooled provider, else the positional dual.
        _ => config
            .mode_for(provider)
            .unwrap_or(if pooled { "dual2" } else { "dual" }),
    };
    // mono4 is an explicit four-lane body: render it only when the assembled
    // distinct-window set has all four lanes. With three assembled windows,
    // collapse to mono3; with fewer, follow the existing mono3→dual chain.
    let mode = match requested {
        "mono4" if assembled_window_count >= 4 => "mono4",
        "mono4" if assembled_window_count == 3 => "mono3",
        "mono4" => "dual",
        "mono3" if has_tertiary => "mono3",
        "mono3" => "dual",
        "dual2" => "dual2",
        _ => "dual",
    };
    mode.to_string()
}

pub(crate) fn provider_sigil(provider: &str) -> String {
    crate::providers::sigil(provider).map_or_else(
        || {
            provider
                .chars()
                .take(2)
                .flat_map(char::to_uppercase)
                .collect()
        },
        str::to_owned,
    )
}

// A stale reading cannot tell us the window has reset. A future reset
// less than one minute away still legitimately rounds down to `now`.
fn countdown_minutes(
    reset: Option<&str>,
    now_epoch: i64,
    stale: bool,
    config: &RenderConfig,
) -> Option<i64> {
    let epoch = reset_epoch(
        reset?,
        now_epoch,
        config.reset_description_timezone_offset_minutes,
    )?;
    if stale && epoch <= now_epoch {
        return None;
    }
    minutes_until_epoch(epoch, now_epoch)
}

fn primary_label(minutes: Option<i64>, remaining: i32, reset_value: Option<&str>) -> String {
    if let Some(minutes) = minutes {
        return format_countdown(minutes);
    }
    if window_not_started(reset_value, i64::from(remaining)) {
        return "idle".into();
    }
    "?".into()
}

/// A measured window that has not started: nothing used and no reset to
/// count down to. Every surface labels it `idle`.
pub(crate) fn window_not_started(reset_value: Option<&str>, remaining: i64) -> bool {
    reset_value.is_none_or(str::is_empty) && remaining >= 100
}

pub(crate) fn format_countdown(minutes: i64) -> String {
    if minutes <= 0 {
        return "now".into();
    }
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    let mins = minutes % 60;
    if hours < 24 {
        if mins == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}:{mins:02}")
        }
    } else {
        let days = hours / 24;
        if days < 14 {
            format!("{days}d")
        } else {
            format!("{}w", days / 7)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    Normal,
    Bold,
}

fn style_text(
    out: &mut String,
    text: &str,
    fg_hex: Option<&str>,
    bg_hex: Option<&str>,
    weight: Weight,
    output_format: OutputFormat,
    color: bool,
) {
    match output_format {
        OutputFormat::Zellij => {
            if color {
                if weight == Weight::Bold {
                    out.push_str("\x1b[1m");
                }
                if let Some(hex) = fg_hex {
                    ansi_fg(out, hex);
                }
                if let Some(hex) = bg_hex {
                    ansi_bg(out, hex);
                }
            }
            out.push_str(text);
            reset(out, output_format, color);
        }
        OutputFormat::Tmux => {
            let mut sep = "";
            out.push_str("#[");
            if let Some(hex) = fg_hex {
                out.push_str("fg=#");
                out.push_str(validated_hex(hex));
                sep = ",";
            }
            if let Some(hex) = bg_hex {
                out.push_str(sep);
                out.push_str("bg=#");
                out.push_str(validated_hex(hex));
                sep = ",";
            }
            if weight == Weight::Bold {
                out.push_str(sep);
                out.push_str("bold");
            }
            out.push(']');
            push_tmux_text(out, text);
            reset(out, output_format, color);
        }
    }
}

fn separator_space(out: &mut String, output_format: OutputFormat, bg_hex: &str, color: bool) {
    match output_format {
        OutputFormat::Zellij => out.push(' '),
        OutputFormat::Tmux => style_text(
            out,
            " ",
            Some(bg_hex),
            Some(bg_hex),
            Weight::Normal,
            output_format,
            color,
        ),
    }
}

fn cap_text(_output_format: OutputFormat, text: &str) -> Cow<'_, str> {
    Cow::Borrowed(text)
}

fn push_tmux_text(out: &mut String, text: &str) {
    let mut start = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'#' {
            out.push_str(&text[start..index]);
            out.push_str("##");
            start = index + 1;
        }
    }
    out.push_str(&text[start..]);
}

fn ansi_fg(out: &mut String, hex: &str) {
    let (r, g, b) = hex_to_rgb(hex);
    write!(out, "\x1b[38;2;{r};{g};{b}m").unwrap();
}

fn ansi_bg(out: &mut String, hex: &str) {
    let (r, g, b) = hex_to_rgb(hex);
    write!(out, "\x1b[48;2;{r};{g};{b}m").unwrap();
}

fn reset(out: &mut String, output_format: OutputFormat, color: bool) {
    match output_format {
        OutputFormat::Zellij if color => out.push_str("\x1b[0m"),
        OutputFormat::Tmux => out.push_str("#[default]"),
        OutputFormat::Zellij => {}
    }
}

fn dim(out: &mut String, output_format: OutputFormat, color: bool) {
    match output_format {
        OutputFormat::Zellij if color => out.push_str("\x1b[2m"),
        OutputFormat::Tmux => out.push_str("#[dim]"),
        OutputFormat::Zellij => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn render_idle(stale: bool, degraded_cli: bool) -> String {
        render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-empty.json"),
            &RenderConfig::default(),
            RenderOptions {
                color: false,
                stale,
                degraded_cli,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered idle fixture")
    }

    fn base_options(color: bool) -> RenderOptions<'static> {
        RenderOptions {
            color,
            stale: false,
            degraded_cli: false,
            now_epoch: 4_070_908_800,
            freshness: None,
            stale_providers: &[],
        }
    }

    #[test]
    fn render_plan_keeps_valid_providers_beside_malformed_records() {
        let plan = emit_plan(
            br#"[
                {"provider":"codex","usage":{"primary":{"usedPercent":25}}},
                {"provider":"gemini","usage":3},
                {"provider":"bad/id","usage":{"primary":{"usedPercent":5}}}
            ]"#,
            &RenderConfig::default(),
        )
        .expect("mixed-validity render plan");
        let plan: serde_json::Value = serde_json::from_str(&plan).expect("plan JSON");
        assert_eq!(plan.as_array().expect("plan array").len(), 1);
        assert_eq!(plan[0]["provider"], "codex");
    }

    const CLAUDE_RENDERABLE: &[u8] = br#"[
        {
            "provider": "claude",
            "usage": {
                "primary": {
                    "usedPercent": 10,
                    "resetsAt": "2099-01-01T01:00:00Z",
                    "windowMinutes": 300
                },
                "secondary": {"usedPercent": 20}
            }
        }
    ]"#;

    const CLAUDE_THEN_CURSOR_ERROR: &[u8] = br#"[
        {
            "provider": "claude",
            "usage": {
                "primary": {
                    "usedPercent": 10,
                    "resetsAt": "2099-01-01T01:00:00Z",
                    "windowMinutes": 300
                },
                "secondary": {"usedPercent": 20}
            }
        },
        {
            "provider": "cursor",
            "error": {"message": "network failed"}
        }
    ]"#;

    #[test]
    fn zellij_error_only_renders_error_chunks_instead_of_idle() {
        let output = render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-error-only.json"),
            &RenderConfig::default(),
            base_options(false),
        )
        .expect("rendered error-only fixture");

        assert_eq!(
            output,
            "\u{e0b6}CR    ⚠err    \u{e0b4} \u{e0b6}FA    ⚠err    \u{e0b4}\n"
        );
        assert!(!output.contains("AI idle"), "{output}");
    }

    #[test]
    fn tmux_error_only_renders_error_chunks_instead_of_idle() {
        let output = render_tmux(
            include_bytes!("../../../test/fixtures/codexbar-error-only.json"),
            &RenderConfig::default(),
            base_options(false),
        )
        .expect("rendered error-only fixture");

        assert!(
            output.contains(
                "#[fg=#161616,bg=#ee5396,bold]CR#[default]#[fg=#ee5396,bg=#161616]    ⚠err    #[default]"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "#[fg=#161616,bg=#ee5396,bold]FA#[default]#[fg=#ee5396,bg=#161616]    ⚠err    #[default]"
            ),
            "{output}"
        );
        assert!(!output.contains("AI idle"), "{output}");
    }

    const TWO_FRESH_PROVIDERS: &[u8] = br#"[
        {
            "provider": "codex",
            "usage": {"primary": {"usedPercent": 10,
                "resetsAt": "2099-01-01T01:00:00Z", "windowMinutes": 300}}
        },
        {
            "provider": "claude",
            "usage": {"primary": {"usedPercent": 20,
                "resetsAt": "2099-01-01T01:00:00Z", "windowMinutes": 300}}
        }
    ]"#;

    #[test]
    fn carried_forward_provider_greys_only_its_own_chunk() {
        // The cache file is current, so the strip carries no global stale
        // marker — but `claude`'s slice was preserved from an older fetch and
        // must not read as live quota.
        let config = RenderConfig::default();
        let stale_providers = vec![String::from("claude")];
        let output = render_zellij(
            TWO_FRESH_PROVIDERS,
            &config,
            RenderOptions {
                stale_providers: &stale_providers,
                ..base_options(true)
            },
        )
        .expect("rendered mixed-freshness payload");

        let fresh = render_zellij(TWO_FRESH_PROVIDERS, &config, base_options(true))
            .expect("rendered all-fresh payload");
        // Chunks are separated by a plain space, and neither fixture chunk
        // contains one, so the split isolates each provider's styling —
        // including the leading cap colour, which precedes its glyph.
        let split_chunks = |rendered: &str| -> (String, String) {
            let (left, right) = rendered.split_once(' ').expect("two provider chunks");
            (left.to_string(), right.to_string())
        };

        let (codex_chunk, claude_chunk) = split_chunks(&output);
        let (fresh_codex, fresh_claude) = split_chunks(&fresh);
        let stale = "108;112;134"; // palette_stale 6c7086

        assert_eq!(
            codex_chunk, fresh_codex,
            "the fresh provider renders byte-identically"
        );
        assert_ne!(claude_chunk, fresh_claude);
        assert!(claude_chunk.contains(stale), "{claude_chunk}");
        assert!(
            !claude_chunk.contains("37;190;106"),
            "a carried-forward slice must not keep its good band: {claude_chunk}"
        );
        assert!(
            !output.contains(&config.stale_glyph),
            "a fresh cache carries no strip-wide stale marker: {output}"
        );
    }

    #[test]
    fn strip_wide_stale_needs_no_per_provider_list() {
        let config = RenderConfig::default();
        let listed = vec![String::from("claude")];
        let whole = render_zellij(
            TWO_FRESH_PROVIDERS,
            &config,
            RenderOptions {
                stale: true,
                ..base_options(true)
            },
        )
        .expect("rendered stale strip");
        let whole_and_listed = render_zellij(
            TWO_FRESH_PROVIDERS,
            &config,
            RenderOptions {
                stale: true,
                stale_providers: &listed,
                ..base_options(true)
            },
        )
        .expect("rendered stale strip with a redundant list");

        assert_eq!(whole, whole_and_listed);
    }

    #[test]
    fn empty_strip_says_why_it_is_empty() {
        let config = RenderConfig::default();
        // CodexBar answered for the provider but withheld every window (Muse
        // Code while its server hides quota): it stays on the strip greyed,
        // not collapsed into an idle strip that hides it.
        let unavailable = br#"[{"provider": "codex", "usage": {"primary": null}}]"#;
        let output = render_zellij(unavailable, &config, base_options(false))
            .expect("rendered windowless payload");
        assert!(
            output.contains("err") && !output.contains("AI idle"),
            "a provider without quota windows draws as unavailable: {output}"
        );
        let idle = br#"[{"provider": "codex", "usage": {"primary": {"usedPercent": null}}}]"#;
        assert!(
            render_zellij(idle, &config, base_options(false))
                .expect("rendered idle payload")
                .contains("AI idle"),
            "a window with no consumed quota is idle"
        );
        let all = RenderConfig {
            windows: vec!["all".into()],
            ..RenderConfig::default()
        };
        assert_eq!(
            render_zellij(idle, &all, base_options(false)).unwrap(),
            "AI idle\n"
        );

        assert!(
            render_zellij(b"[]", &config, base_options(false))
                .expect("rendered empty inventory")
                .contains("AI none"),
            "CodexBar published no providers at all"
        );

        let filtered = RenderConfig {
            providers_exclude: vec!["claude".into()],
            ..RenderConfig::default()
        };
        let output = render_zellij(CLAUDE_RENDERABLE, &filtered, base_options(false))
            .expect("rendered filtered payload");
        assert!(
            output.contains("AI filtered"),
            "the user's own filters emptied the strip: {output}"
        );
    }

    #[test]
    fn incident_tints_the_pill_and_leaves_the_bars_reading_quota() {
        let config = RenderConfig::default();
        let payload = br#"[{
            "provider": "codex",
            "usage": {"primary": {"usedPercent": 10,
                "resetsAt": "2099-01-01T01:00:00Z", "windowMinutes": 300}},
            "status": {"indicator": "major", "url": "https://status.example.com"}
        }]"#;
        let output = render_zellij(payload, &config, base_options(true))
            .expect("rendered provider with an incident");

        let bad = "238;83;150"; // palette_primary_bad ee5396
        let good = "37;190;106";
        assert!(
            output.contains(&format!("48;2;{bad}m")),
            "the sigil pill carries the incident: {output}"
        );
        assert!(
            output.contains(good),
            "the bars still report real remaining quota: {output}"
        );

        let healthy = render_zellij(TWO_FRESH_PROVIDERS, &config, base_options(true))
            .expect("rendered healthy providers");
        assert!(
            !healthy.contains(&format!("48;2;{bad}m")),
            "no incident, no tint: {healthy}"
        );
    }

    #[test]
    fn unknown_incident_indicators_leave_the_chunk_alone() {
        let config = RenderConfig::default();
        let payload = br#"[{
            "provider": "codex",
            "usage": {"primary": {"usedPercent": 10,
                "resetsAt": "2099-01-01T01:00:00Z", "windowMinutes": 300}},
            "status": {"indicator": "wobbly"}
        }]"#;
        let plain = br#"[{
            "provider": "codex",
            "usage": {"primary": {"usedPercent": 10,
                "resetsAt": "2099-01-01T01:00:00Z", "windowMinutes": 300}}
        }]"#;

        assert_eq!(
            render_zellij(payload, &config, base_options(true)).expect("rendered"),
            render_zellij(plain, &config, base_options(true)).expect("rendered"),
        );
    }

    #[test]
    fn mixed_render_keeps_provider_chunk_before_error_chunk() {
        let config = RenderConfig::default();
        let renderable = render_zellij(CLAUDE_RENDERABLE, &config, base_options(false))
            .expect("rendered renderable provider");
        let mixed = render_zellij(CLAUDE_THEN_CURSOR_ERROR, &config, base_options(false))
            .expect("rendered mixed provider/error payload");
        let renderable_chunk = renderable.trim_end_matches('\n');

        let suffix = mixed
            .strip_prefix(renderable_chunk)
            .expect("mixed output keeps renderable chunk prefix unchanged");
        assert_eq!(suffix, " \u{e0b6}CR    ⚠err    \u{e0b4}\n");
    }

    #[test]
    fn custom_error_glyph_is_honored() {
        let config = RenderConfig {
            error_glyph: "!!".into(),
            ..RenderConfig::default()
        };
        let output = render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-error-only.json"),
            &config,
            base_options(false),
        )
        .expect("rendered error-only fixture");

        assert!(output.contains("!!err"), "{output}");
        assert!(!output.contains("⚠err"), "{output}");
    }

    #[test]
    fn center_pad_centers_short_text_and_leaves_long_text_untouched() {
        assert_eq!(center_pad("ab", 6), "  ab  ");
        assert_eq!(center_pad("abc", 6), " abc  ");
        assert_eq!(center_pad("abcdefgh", 6), "abcdefgh");
        assert_eq!(center_pad("⚠err", 12), "    ⚠err    ");
        assert_eq!(center_pad("界err", 9), "  界err  ");
        assert_eq!(center_pad("e\u{301}err", 8), "  e\u{301}err  ");
    }

    #[test]
    fn invalid_id_errored_records_are_dropped_to_idle() {
        let output = render_zellij(
            br#"[{"provider": "bad/id", "error": {"message": "nope"}}]"#,
            &RenderConfig::default(),
            base_options(false),
        )
        .expect("rendered invalid-id error payload");

        assert_eq!(output, "AI idle\n");
    }

    #[test]
    fn window_missing_used_percent_on_one_record_does_not_block_the_other() {
        // A sibling record with a present-but-empty window object (no
        // usedPercent) must not fail the whole payload: `slot()` drops that
        // window from its record, leaving the other provider's strip intact.
        let output = render_zellij(
            br#"[
                {"provider": "codex", "usage": {"primary": {"usedPercent": 42}}},
                {"provider": "claude", "usage": {"secondary": {"resetsAt": "2099-01-01T00:00:00Z"}}}
            ]"#,
            &RenderConfig::default(),
            base_options(false),
        )
        .expect("malformed sibling window must not fail the whole payload");

        assert!(output.contains("CX"), "{output}");
    }

    #[test]
    fn tmux_style_text_emits_markup_chunk() {
        let mut out = String::new();

        style_text(
            &mut out,
            "CL",
            Some("161616"),
            Some("25be6a"),
            Weight::Bold,
            OutputFormat::Tmux,
            false,
        );

        assert_eq!(out, "#[fg=#161616,bg=#25be6a,bold]CL#[default]");
    }

    #[test]
    fn tmux_accepts_prefixed_colors_and_replaces_invalid_overrides() {
        let config = RenderConfig {
            palette_bg: "#123456".into(),
            palette_countdown_warn: "bad".into(),
            ..RenderConfig::default()
        };
        let output = render_tmux(
            br#"[{"provider":"claude","error":"offline"}]"#,
            &config,
            base_options(false),
        )
        .unwrap();
        assert!(
            output.contains("#[fg=#123456,bg=#6c7086,bold]CL"),
            "{output}"
        );
    }

    #[test]
    fn tmux_style_text_doubles_hash_in_text() {
        let mut out = String::new();

        style_text(
            &mut out,
            "#(",
            Some("161616"),
            Some("25be6a"),
            Weight::Normal,
            OutputFormat::Tmux,
            false,
        );

        assert_eq!(out, "#[fg=#161616,bg=#25be6a]##(#[default]");
    }

    #[test]
    fn tmux_idle_is_dim_unknown_and_omits_trailing_markers() {
        let output = render_tmux(
            include_bytes!("../../../test/fixtures/codexbar-empty.json"),
            &RenderConfig::default(),
            RenderOptions {
                color: false,
                stale: true,
                degraded_cli: true,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered tmux idle fixture");

        assert_eq!(output, "#[dim]#[fg=#6c7086]AI none#[default]");
    }

    #[test]
    fn tmux_gap_and_cap_hash_escaping_match_shell_markup() {
        let mut out = String::new();

        separator_space(&mut out, OutputFormat::Tmux, "161616", false);
        let cap = cap_text(OutputFormat::Tmux, "#R#");
        style_text(
            &mut out,
            cap.as_ref(),
            Some("25be6a"),
            Some("161616"),
            Weight::Normal,
            OutputFormat::Tmux,
            false,
        );

        assert_eq!(
            out,
            "#[fg=#161616,bg=#161616] #[default]#[fg=#25be6a,bg=#161616]##R###[default]"
        );
    }

    #[test]
    fn mono_marker_colors_use_visible_rank_after_gap() {
        let config = RenderConfig {
            mono_markers: vec!["primary".into(), "secondary".into()],
            ..RenderConfig::default()
        };
        let lanes = [
            Lane::empty(),
            Lane {
                remaining: 90,
                source: None,
                reset: Some("2024-01-01T02:00:00Z"),
                window: Some(120),
                is_long: false,
                present: true,
            },
        ];

        let cells = mono_marker_cells(&config, &lanes, 8, 1_704_067_200);

        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].1, config.palette_elapsed.as_str());
    }

    #[test]
    fn idle_render_appends_degraded_marker() {
        assert_eq!(render_idle(false, true), "AI none ⚠cli\n");
    }

    #[test]
    fn idle_render_appends_stale_marker() {
        assert_eq!(render_idle(true, false), "AI none ⚠\n");
    }

    #[test]
    fn idle_render_appends_stale_and_degraded_markers() {
        assert_eq!(render_idle(true, true), "AI none ⚠ ⚠cli\n");
    }

    #[test]
    fn idle_render_uses_configured_degraded_marker() {
        let config = RenderConfig {
            degraded_cli_glyph: "CLI".into(),
            ..RenderConfig::default()
        };

        let output = render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-empty.json"),
            &config,
            RenderOptions {
                color: false,
                stale: false,
                degraded_cli: true,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered idle fixture");

        assert_eq!(output, "AI none CLI\n");
    }

    #[test]
    fn countdown_format_matches_shell_contract() {
        assert_eq!(format_countdown(0), "now");
        assert_eq!(format_countdown(12), "12m");
        assert_eq!(format_countdown(60), "1h");
        assert_eq!(format_countdown(271), "4:31");
        assert_eq!(format_countdown(60 * 24 * 2), "2d");
        assert_eq!(format_countdown(60 * 24 * 35), "5w");
    }

    #[test]
    fn parses_reset_description_time_only() {
        // Pin the offset to UTC so the result is deterministic regardless of the
        // host timezone. now = 2024-01-01 00:00:00 UTC; "11:59 PM" resolves to the
        // same UTC day at 23:59:00.
        assert_eq!(
            reset_epoch("Resets 11:59 PM", 1_704_067_200, Some(0)),
            Some(1_704_153_540)
        );
        // When the parsed time is earlier than now, it rolls to the next day.
        // now = 2024-01-01 23:00:00 UTC; "1:00 AM" rolls forward to 2024-01-02.
        assert_eq!(
            reset_epoch("Resets 1:00 AM", 1_704_150_000, Some(0)),
            Some(1_704_157_200)
        );
    }

    #[test]
    fn parses_reset_description_meridiem_boundary() {
        // `12 AM` and `12 PM` are the two special-cased arms of the meridiem
        // conversion: 12 AM means hour 0, 12 PM means hour 12. Every other hour
        // takes the third arm, which the test above already covers. Pin the
        // offset to UTC; now = 2024-01-01 06:00:00 UTC.
        //
        // 12 PM is noon on the same day, four hours ahead of now. Dropping the
        // `hour != 12` guard would push it to hour 24, which `Time::from_hms`
        // rejects, so the arm would return None instead of a later time.
        assert_eq!(
            reset_epoch("Resets 12:00 PM", 1_704_088_800, Some(0)),
            Some(1_704_110_400)
        );
        // 12 AM is midnight, which is already behind now, so it rolls to the
        // next day. Dropping the `hour == 12` arm would read it as noon and
        // return 1_704_110_400 — the same value as 12 PM above, and no roll.
        assert_eq!(
            reset_epoch("Resets 12:00 AM", 1_704_088_800, Some(0)),
            Some(1_704_153_600)
        );
    }

    #[test]
    fn parses_colonless_iso8601_offset() {
        assert_eq!(
            reset_epoch("2099-01-01T01:40:00+0000", 0, None),
            reset_epoch("2099-01-01T01:40:00+00:00", 0, None)
        );
        assert_eq!(
            reset_epoch("2099-01-01T01:40:00.123-0730", 0, None),
            reset_epoch("2099-01-01T01:40:00.123-07:30", 0, None)
        );
    }

    #[test]
    fn reset_description_uses_configured_timezone_offset() {
        assert_eq!(
            reset_epoch("Resets Jun 2, 2026 4:30 PM", 1_780_401_600, Some(0)),
            Some(1_780_417_800)
        );
        assert_eq!(
            reset_epoch("Resets Jun 2, 2026 4:30 PM", 1_780_401_600, Some(-420)),
            Some(1_780_443_000)
        );
    }

    #[test]
    fn elapsed_marker_cell_does_not_overflow_at_extreme_now_epoch() {
        // now_epoch near i64::MAX with a window whose start_epoch is deeply
        // negative must not overflow the elapsed subtraction (panic in debug,
        // wrap in release). A tiny reset epoch with a large window drives
        // start_epoch negative. The marker is still clamped into [0, width).
        let marker = elapsed_marker_cell(
            Some("1970-01-02T00:00:00Z"),
            Some(10_080),
            10,
            i64::MAX,
            Some(0),
        );
        assert!(matches!(marker, Some(m) if m < 10));
    }

    #[test]
    fn no_color_render_contains_no_ansi_escapes() {
        let output = render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-mixed.json"),
            &RenderConfig::default(),
            RenderOptions {
                color: false,
                stale: false,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered fixture");

        assert!(!output.contains('\x1b'), "{output:?}");
        assert!(output.contains("CL"));
    }

    #[test]
    fn promotes_live_window_when_primary_absent() {
        // OpenAI temporarily removed Codex's 5h limit: usage.primary is null
        // and the weekly cap is the live window. It must drive the primary row
        // and countdown (a real reset, not an empty top + idle), and the
        // coincidental Spark weekly must not make Codex look model-pooled.
        let config = RenderConfig::default();
        let output = render_zellij(
            br#"[
                {
                    "provider": "codex",
                    "usage": {
                        "primary": null,
                        "secondary": {"usedPercent": 0, "windowMinutes": 10080, "resetsAt": "2099-01-07T00:00:00Z"},
                        "tertiary": null,
                        "extraRateWindows": [
                            {"id": "codex-spark-weekly", "title": "Codex Spark Weekly", "window": {"usedPercent": 0, "windowMinutes": 10080, "resetsAt": "2099-01-07T00:00:00Z"}}
                        ]
                    }
                }
            ]"#,
            &config,
            RenderOptions {
                color: true,
                stale: false,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered promoted-primary provider");

        assert!(output.contains("CX"), "{output}");
        // The promoted weekly counts down instead of showing an idle top row.
        assert!(output.contains("6d"), "{output}");
        assert!(!output.contains("idle"), "{output}");
        // Not model-pooled: a single CX chunk, never a per-family split.
        assert!(!output.contains('ˢ') && !output.contains('ᶜ'), "{output}");
        // One live window renders as a single full-height bar (`█`): dim-good
        // fill over the empty surface. There is no half-block (`▀`) split and
        // therefore no empty second row.
        assert!(
            output.contains("\u{1b}[38;2;20;104;58m\u{1b}[48;2;42;42;42m\u{2588}"),
            "weekly must render as a full-height fill: {output}"
        );
        assert!(
            !output.contains('\u{2580}'),
            "single window must not use a half-block: {output}"
        );
    }

    #[test]
    fn middle_gap_keeps_dual_body_not_single_bar() {
        // [primary, None, tertiary]: two live windows with a missing secondary.
        // The single-bar path is only for exactly one window, so this must keep
        // the dual body (half-blocks) and not collapse — dropping the tertiary.
        let config = RenderConfig {
            terminal_bar_mode: "dual".into(),
            zellij_bar_width: 8,
            ..RenderConfig::default()
        };
        let output = render_zellij(
            br#"[
                {
                    "provider": "codex",
                    "usage": {
                        "primary": {"usedPercent": 20, "windowMinutes": 300, "resetsAt": "2099-01-01T05:00:00Z"},
                        "secondary": null,
                        "tertiary": {"usedPercent": 40, "windowMinutes": 10080, "resetsAt": "2099-01-07T00:00:00Z"}
                    }
                }
            ]"#,
            &config,
            RenderOptions {
                color: false,
                stale: false,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered middle-gap provider");
        assert!(
            output.contains('\u{2580}'),
            "middle gap must keep the dual half-block body: {output}"
        );
        assert!(
            !output.contains('\u{2588}'),
            "middle gap must not collapse to a single full bar: {output}"
        );
    }

    fn cycle_window(reset: &str, minutes: i64) -> UsageWindow {
        UsageWindow {
            used_percent: Some(10.0),
            resets_at: Some(reset.to_string()),
            reset_description: None,
            window_minutes: Some(minutes),
        }
    }

    #[test]
    fn slot_match_uses_reset_description_when_timestamp_is_absent() {
        let slot = UsageWindow {
            used_percent: Some(10.0),
            resets_at: None,
            reset_description: Some("Resets Monday at noon".into()),
            window_minutes: Some(10_080),
        };
        let different_reset = NamedWindow {
            id: None,
            title: None,
            window: Some(UsageWindow {
                used_percent: Some(20.0),
                resets_at: None,
                reset_description: Some("Resets Friday at noon".into()),
                window_minutes: Some(10_080),
            }),
            usage_known: None,
            last_known_at: None,
            prepared_index: None,
        };
        let matching_reset = NamedWindow {
            id: None,
            title: None,
            window: Some(UsageWindow {
                used_percent: Some(30.0),
                resets_at: None,
                reset_description: Some("Resets Monday at noon".into()),
                window_minutes: Some(10_080),
            }),
            usage_known: None,
            last_known_at: None,
            prepared_index: None,
        };

        let lone = [Some(&slot), None, None];
        assert_eq!(
            unmatched_slots("antigravity", &lone, std::slice::from_ref(&different_reset)).len(),
            1
        );
        assert!(
            unmatched_slots("antigravity", &lone, std::slice::from_ref(&matching_reset)).is_empty()
        );

        let other_slot = UsageWindow {
            used_percent: Some(15.0),
            resets_at: None,
            reset_description: Some("Resets Tuesday at noon".into()),
            window_minutes: Some(10_080),
        };
        let unrelated_one = NamedWindow {
            id: None,
            title: None,
            window: Some(UsageWindow {
                used_percent: Some(40.0),
                resets_at: None,
                reset_description: Some("Resets Wednesday at noon".into()),
                window_minutes: Some(10_080),
            }),
            usage_known: None,
            last_known_at: None,
            prepared_index: None,
        };
        let unrelated_two = NamedWindow {
            id: None,
            title: None,
            window: Some(UsageWindow {
                used_percent: Some(50.0),
                resets_at: None,
                reset_description: Some("Resets Thursday at noon".into()),
                window_minutes: Some(10_080),
            }),
            usage_known: None,
            last_known_at: None,
            prepared_index: None,
        };
        let slots = [Some(&slot), Some(&other_slot), None];
        let extras = vec![matching_reset, unrelated_one, unrelated_two];

        assert!(!pooled_auto("antigravity", &slots, &extras));
    }

    #[test]
    fn unknown_extra_cannot_pool_or_replace_measured_slot() {
        let measured = cycle_window("2099-01-15T00:00:00Z", 300);
        let unknown_duplicate = NamedWindow {
            id: None,
            title: Some("Unknown".into()),
            window: Some(measured.clone()),
            usage_known: Some(false),
            last_known_at: None,
            prepared_index: None,
        };
        let known_other_pool = NamedWindow {
            id: None,
            title: Some("Known".into()),
            window: Some(cycle_window("2099-01-22T00:00:00Z", 10_080)),
            usage_known: None,
            last_known_at: None,
            prepared_index: None,
        };
        let slots = [Some(&measured), None, None];
        let extras = vec![unknown_duplicate, known_other_pool];

        assert!(!pooled_auto("antigravity", &slots, &extras));

        let families = family_windows("antigravity", &slots, &extras);
        assert_eq!(families[0].primary.used_percent, Some(10.0));
        assert_eq!(families[1].primary.used_percent, None);
    }

    #[test]
    fn shared_cycle_requires_uniform_reset_and_window() {
        let a = cycle_window("2099-01-15T00:00:00Z", 43200);
        let b = cycle_window("2099-01-15T00:00:00Z", 43200);
        assert!(shared_cycle(&[Some(&a), Some(&b), None]));

        // Different reset disqualifies (independent cycles).
        let other_reset = cycle_window("2099-01-16T00:00:00Z", 43200);
        assert!(!shared_cycle(&[Some(&a), Some(&other_reset), None]));

        // Different horizon disqualifies (live tier vs longer cap).
        let short = cycle_window("2099-01-15T00:00:00Z", 300);
        assert!(!shared_cycle(&[Some(&a), Some(&short), None]));

        // A single present slot is not a shared cycle.
        assert!(!shared_cycle(&[Some(&a), None, None]));

        // A present slot missing reset/window disqualifies the set.
        let bare = UsageWindow {
            used_percent: Some(5.0),
            resets_at: None,
            reset_description: None,
            window_minutes: None,
        };
        assert!(!shared_cycle(&[Some(&a), Some(&bare)]));
    }

    #[test]
    fn shared_cycle_false_when_fourth_lane_reset_differs() {
        let config = RenderConfig {
            terminal_bar_mode: "mono4".into(),
            zellij_bar_width: 8,
            palette_dim_good: Some("010203".into()),
            mono_markers: Vec::new(),
            ..RenderConfig::default()
        };
        let output = render_zellij(
            br#"[
                {
                    "provider": "codex",
                    "usage": {
                        "primary": {
                            "usedPercent": 10,
                            "resetsAt": "2099-01-15T00:00:00Z",
                            "windowMinutes": 43200
                        },
                        "secondary": {
                            "usedPercent": 10,
                            "resetsAt": "2099-01-15T00:00:00Z",
                            "windowMinutes": 43200
                        },
                        "tertiary": {
                            "usedPercent": 10,
                            "resetsAt": "2099-01-15T00:00:00Z",
                            "windowMinutes": 43200
                        },
                        "extraRateWindows": [
                            {
                                "window": {
                                    "usedPercent": 10,
                                    "resetsAt": "2099-01-16T00:00:00Z",
                                    "windowMinutes": 43200
                                }
                            }
                        ]
                    }
                }
            ]"#,
            &config,
            RenderOptions {
                color: true,
                stale: false,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered mono4 fixture");

        assert!(output.contains("38;2;1;2;3"), "{output}");
    }

    #[test]
    fn an_undrawn_extra_window_does_not_dim_shared_cycle_pools() {
        // Cursor also sends its weekly Grok Bot window. Only mono4 draws a
        // fourth lane; in every other body the extra is not on the strip, so
        // the strip must not change with it.
        let cursor = r#"[{"provider":"cursor","usage":{
            "primary":{"usedPercent":12,"windowMinutes":43200,"resetsAt":"2099-01-15T00:00:00Z"},
            "secondary":{"usedPercent":25,"windowMinutes":43200,"resetsAt":"2099-01-15T00:00:00Z"},
            "tertiary":{"usedPercent":0,"windowMinutes":43200,"resetsAt":"2099-01-15T00:00:00Z"},
            "extraRateWindows":[EXTRA]}}]"#;
        let grok = r#"{"id":"cursor-grok-bot","title":"Grok Bot","window":
            {"usedPercent":10,"windowMinutes":10080,"resetsAt":"2099-01-04T00:00:00Z"}}"#;
        for mode in ["auto", "dual", "mono3"] {
            let config = RenderConfig {
                terminal_bar_mode: mode.into(),
                ..RenderConfig::default()
            };
            let render = |extra: &str| {
                let payload = cursor.replace("EXTRA", extra);
                let shared = serde_json::from_str::<serde_json::Value>(
                    &emit_plan(payload.as_bytes(), &config).expect("plan"),
                )
                .expect("plan json")[0]["sharedCycle"]
                    .clone();
                let strip =
                    render_zellij(payload.as_bytes(), &config, base_options(true)).expect("strip");
                (shared, strip)
            };
            let alone = render("");
            assert_eq!(alone.0, true, "{mode}");
            assert_eq!(render(grok), alone, "{mode}");
        }
    }

    #[test]
    fn shared_cycle_pools_render_bright_with_single_marker() {
        // Cursor's Total/Auto/API share one billing cycle (same resetsAt +
        // windowMinutes), so a forced dual body keeps both rows at full
        // brightness (no long-horizon dimming) and draws only the primary
        // pacing marker rather than the identical secondary one.
        let config = RenderConfig {
            terminal_bar_mode: "dual".into(),
            zellij_bar_width: 8,
            ..RenderConfig::default()
        };
        let output = render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-cursor.json"),
            &config,
            RenderOptions {
                color: true,
                stale: false,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        )
        .expect("rendered cursor fixture");

        // Fills are bright "good" (25be6a); without shared-cycle handling the
        // 30-day horizon (43200 >= dim threshold) would dim this color away.
        assert!(output.contains("38;2;37;190;106"), "{output}");
        // Primary pacing marker (be95ff) drawn as a foreground...
        assert!(output.contains("38;2;190;149;255"), "{output}");
        // ...but the redundant secondary marker (same column, drawn as a
        // background) is suppressed.
        assert!(!output.contains("48;2;190;149;255"), "{output}");
    }
    fn row_options(now_epoch: i64) -> RenderOptions<'static> {
        RenderOptions {
            color: false,
            stale: false,
            degraded_cli: false,
            now_epoch,
            freshness: None,
            stale_providers: &[],
        }
    }

    #[test]
    fn rows_are_the_renderer_own_chunks_not_raw_windows() {
        let config = RenderConfig::default();
        let options = row_options(4_070_908_800);

        // A model-pooled provider expands to one row per family, even though it
        // is a single record with several windows.
        let pooled = render_rows(
            include_bytes!("../../../test/fixtures/codexbar-antigravity-quad.json"),
            &config,
            options,
            OutputFormat::Zellij,
        )
        .expect("rendered rows");
        let sigils: Vec<&str> = pooled.iter().map(|row| row.sigil.as_str()).collect();
        assert_eq!(sigils, vec!["AGᴳ", "AGᶜ"]);

        // A stacked-mode provider keeps every lane inside one chunk, so it must
        // not be split into a row per window.
        let stacked = render_rows(
            include_bytes!("../../../test/fixtures/codexbar-cursor.json"),
            &config,
            options,
            OutputFormat::Zellij,
        )
        .expect("rendered rows");
        assert_eq!(stacked.len(), 1, "{stacked:?}");
        assert!(stacked[0].text.contains('│'), "{stacked:?}");
        assert!(stacked.iter().all(|row| !row.text.contains('\x1b')));
    }
    #[test]
    fn rows_rejoin_into_the_single_line_strip() {
        let payload = include_bytes!("../../../test/fixtures/codexbar-realistic.json");
        let config = RenderConfig::default();
        let options = row_options(4_070_908_800);

        let rows = render_rows(payload, &config, options, OutputFormat::Zellij)
            .expect("rendered rows")
            .iter()
            .map(|row| row.text.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let strip = render_zellij(payload, &config, options).expect("rendered strip");

        // Rows must be the strip's own chunks: same glyphs, caps and countdown,
        // only the separator and trailing newline belong to the strip.
        assert_eq!(format!("{rows}\n"), strip);
    }

    #[test]
    fn rows_report_the_band_used_to_colour_each_chunk() {
        let payload = include_bytes!("../../../test/fixtures/codexbar-low.json");
        let config = RenderConfig::default();
        let plain = render_rows(
            payload,
            &config,
            row_options(4_070_908_800),
            OutputFormat::Zellij,
        )
        .expect("rendered rows");
        let colored = render_rows(
            payload,
            &config,
            RenderOptions {
                color: true,
                stale: false,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
            OutputFormat::Zellij,
        )
        .expect("rendered rows");

        assert!(!plain.is_empty());
        assert_eq!(plain.len(), colored.len());
        for (row, drawn) in plain.iter().zip(&colored) {
            let severity = row.severity.expect("usage chunk carries a band");
            assert_eq!(row.color, config.severity_color(severity, row.dim));
            // The reported colour is the one actually drawn: the sigil cell uses
            // the chunk colour as its background.
            let (r, g, b) = hex_to_rgb(&row.color);
            assert!(
                drawn.text.contains(&format!("48;2;{r};{g};{b}")),
                "{drawn:?} missing {r};{g};{b}"
            );
        }
        assert!(
            plain.iter().any(|row| row.severity == Some(Severity::Bad)),
            "{plain:?}"
        );
    }

    #[test]
    fn error_rows_carry_no_band() {
        let rows = render_rows(
            include_bytes!("../../../test/fixtures/codexbar-error-only.json"),
            &RenderConfig::default(),
            row_options(4_070_908_800),
            OutputFormat::Zellij,
        )
        .expect("rendered rows");

        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.error && row.severity.is_none()));
    }

    #[test]
    fn rows_are_empty_when_nothing_is_renderable() {
        let rows = render_rows(
            include_bytes!("../../../test/fixtures/codexbar-empty.json"),
            &RenderConfig::default(),
            row_options(4_070_908_800),
            OutputFormat::Zellij,
        )
        .expect("rendered rows");

        // The strip would print an empty-state label; rows leave that
        // affordance to the surface instead of inventing a provider row.
        assert!(rows.is_empty(), "{rows:?}");
        assert!(render_zellij(
            include_bytes!("../../../test/fixtures/codexbar-empty.json"),
            &RenderConfig::default(),
            row_options(4_070_908_800),
        )
        .expect("rendered strip")
        .contains("AI none"));
    }

    #[test]
    fn stale_rows_keep_their_band_for_the_surface_to_override() {
        let payload = include_bytes!("../../../test/fixtures/codexbar-realistic.json");
        let config = RenderConfig::default();
        let rows = render_rows(
            payload,
            &config,
            RenderOptions {
                color: false,
                stale: true,
                degraded_cli: false,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
            OutputFormat::Zellij,
        )
        .expect("rendered rows");

        // Staleness greys the strip, but the band still describes the usage, so
        // a surface can pick its own stale styling without losing the reading.
        assert!(rows.iter().any(|row| row.severity.is_some()), "{rows:?}");
    }

    // One live 5h window, one weekly cap, and a distinct weekly pool that
    // shares the cap's reset — the shape that made the horizontal strip pack
    // windows into half blocks in the first place.
    const VERTICAL_CLAUDE: &[u8] = br#"[
        {
            "provider": "claude",
            "usage": {
                "primary": {
                    "usedPercent": 10,
                    "resetsAt": "2099-01-01T01:00:00Z",
                    "windowMinutes": 300
                },
                "secondary": {
                    "usedPercent": 20,
                    "resetsAt": "2099-01-03T00:00:00Z",
                    "windowMinutes": 10080
                },
                "extraRateWindows": [
                    {
                        "title": "Fable only",
                        "window": {
                            "usedPercent": 28,
                            "resetsAt": "2099-01-03T00:00:00Z",
                            "windowMinutes": 10080
                        }
                    }
                ]
            }
        }
    ]"#;

    // Cursor's Total/Auto/API: three separate pools reporting one identical
    // reset, horizon and usage on a single monthly cycle.
    const VERTICAL_SHARED_CYCLE: &[u8] = br#"[
        {
            "provider": "cursor",
            "usage": {
                "primary": {
                    "usedPercent": 90,
                    "resetsAt": "2099-01-20T00:00:00Z",
                    "windowMinutes": 44640
                },
                "secondary": {
                    "usedPercent": 90,
                    "resetsAt": "2099-01-20T00:00:00Z",
                    "windowMinutes": 44640
                },
                "tertiary": {
                    "usedPercent": 90,
                    "resetsAt": "2099-01-20T00:00:00Z",
                    "windowMinutes": 44640
                }
            }
        }
    ]"#;

    fn vertical_lines(
        payload: &[u8],
        config: &RenderConfig,
        options: RenderOptions,
    ) -> Vec<String> {
        render_vertical(payload, config, options)
            .expect("rendered vertical view")
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Cells inside the plate, so a bar's width can be measured without caring
    /// which glyph a cell drew (a pacing tick is a cell too).
    fn plate_cells(line: &str) -> usize {
        let body = line
            .split_once('▕')
            .and_then(|(_, rest)| rest.split_once('▏'))
            .map(|(body, _)| body)
            .unwrap_or_default();
        body.chars().count()
    }

    #[test]
    fn vertical_gives_every_window_its_own_line_with_its_own_reading() {
        let lines = vertical_lines(
            VERTICAL_CLAUDE,
            &RenderConfig::default(),
            base_options(false),
        );

        // Three windows, three lines: no half-block packing, and each line
        // carries the percent and countdown of its own window rather than the
        // provider's primary.
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("\u{e0b6}CL\u{e0b4} 5h"), "{lines:?}");
        assert!(lines[0].contains(" 90% 1h"), "{lines:?}");
        assert!(lines[1].contains(" 80% 2d"), "{lines:?}");
        assert!(lines[2].contains(" 72% 2d"), "{lines:?}");
        // The chip labels the block once, and a continuation chip carries no
        // colour: a tinted letterless stub reads as the first cells of the bar.
        assert!(lines[1].starts_with("\u{e0b6}  \u{e0b4}"), "{lines:?}");
        assert!(lines[2].starts_with("\u{e0b6}  \u{e0b4}"), "{lines:?}");
    }

    #[test]
    fn vertical_keeps_the_label_outside_the_plate() {
        let lines = vertical_lines(
            VERTICAL_CLAUDE,
            &RenderConfig::default(),
            base_options(false),
        );

        // The label precedes the plate edge. Inside the plate it shared the
        // track's background, which hid where measurement begins.
        for line in &lines {
            let (head, _) = line.split_once('▕').expect("plate edge");
            assert!(head.contains('d') || head.contains('h'), "{lines:?}");
        }
        assert!(lines[0].contains(" 5h  ▕"), "{lines:?}");
        assert!(lines[1].contains(" 7d  ▕"), "{lines:?}");
        assert!(lines[2].contains(" 7dᶠ ▕"), "{lines:?}");
    }

    #[test]
    fn vertical_tags_only_the_windows_a_horizon_cannot_identify() {
        let lines = vertical_lines(
            VERTICAL_CLAUDE,
            &RenderConfig::default(),
            base_options(false),
        );

        // The 5h window is alone on its horizon, and the weekly slot is the only
        // nameless slot on its own, so only the named extra earns a tag.
        assert!(lines[0].contains(" 5h  "), "{lines:?}");
        assert!(lines[1].contains(" 7d  "), "{lines:?}");
        assert!(lines[2].contains(" 7dᶠ "), "{lines:?}");
    }

    #[test]
    fn vertical_names_a_slot_from_the_extra_that_republishes_it() {
        // Antigravity's shape: two weekly slots whose only distinguishing
        // information is the title CodexBar publishes on the matching extras.
        const POOLED: &[u8] = br#"[
            {
                "provider": "antigravity",
                "usage": {
                    "primary": {
                        "usedPercent": 100,
                        "resetsAt": "2099-01-03T00:00:00Z",
                        "windowMinutes": 10080
                    },
                    "secondary": {
                        "usedPercent": 100,
                        "resetsAt": "2099-01-05T00:00:00Z",
                        "windowMinutes": 10080
                    },
                    "extraRateWindows": [
                        {
                            "title": "Gemini weekly",
                            "window": {
                                "usedPercent": 100,
                                "resetsAt": "2099-01-03T00:00:00Z",
                                "windowMinutes": 10080
                            }
                        },
                        {
                            "title": "Claude/GPT weekly",
                            "window": {
                                "usedPercent": 100,
                                "resetsAt": "2099-01-05T00:00:00Z",
                                "windowMinutes": 10080
                            }
                        }
                    ]
                }
            }
        ]"#;

        let lines = vertical_lines(POOLED, &RenderConfig::default(), base_options(false));

        // The duplicate extras add no lines, but their names beat slot ordinals:
        // the distinction the reader cares about is the model family.
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains(" 7dᴳ "), "{lines:?}");
        assert!(lines[1].contains(" 7dᶜ "), "{lines:?}");
    }

    /// Two weekly model-pool slots plus the named extras that republish them.
    fn weekly_pools(slots: [(i32, &str); 2], extras: [(i32, &str); 2]) -> String {
        let window = |(used, reset): (i32, &str)| {
            format!(r#"{{"usedPercent":{used},"resetsAt":"{reset}","windowMinutes":10080}}"#)
        };
        format!(
            r#"[{{"provider":"antigravity","usage":{{"primary":{},"secondary":{},
                "extraRateWindows":[{{"title":"Gemini weekly","window":{}}},
                    {{"title":"Claude/GPT weekly","window":{}}}]}}}}]"#,
            window(slots[0]),
            window(slots[1]),
            window(extras[0]),
            window(extras[1])
        )
    }

    #[test]
    fn vertical_names_each_of_two_slots_with_the_same_reading() {
        let same = (100, "2099-01-03T00:00:00Z");
        let lines = vertical_lines(
            weekly_pools([same, same], [same, same]).as_bytes(),
            &RenderConfig::default(),
            base_options(false),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains(" 7dᴳ "), "{lines:?}");
        assert!(lines[1].contains(" 7dᶜ "), "{lines:?}");
    }

    #[test]
    fn vertical_pairs_a_pool_mirror_across_reset_jitter() {
        let slots = [(40, "2099-01-03T00:00:00Z"), (70, "2099-01-05T00:00:00Z")];
        let jittered = [(40, "2099-01-02T23:59:59Z"), (70, "2099-01-05T00:00:01Z")];
        let lines = vertical_lines(
            weekly_pools(slots, jittered).as_bytes(),
            &RenderConfig::default(),
            base_options(false),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains(" 7dᴳ "), "{lines:?}");
        assert!(lines[1].contains(" 7dᶜ "), "{lines:?}");
    }

    #[test]
    fn vertical_keeps_a_near_pool_beside_a_placeholder_with_the_slots_reset() {
        let lines = vertical_lines(
            br#"[{"provider":"antigravity","usage":{
                "primary":{"usedPercent":0,"resetsAt":"2099-01-03T00:00:00Z","windowMinutes":10080},
                "extraRateWindows":[
                    {"title":"Gemini weekly","usageKnown":false,
                     "window":{"usedPercent":0,"resetsAt":"2099-01-03T00:00:00Z","windowMinutes":10080}},
                    {"title":"Claude/GPT weekly",
                     "window":{"usedPercent":0,"resetsAt":"2099-01-03T00:00:30Z","windowMinutes":10080}}
                ]}}]"#,
            &RenderConfig::default(),
            base_options(false),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
    }

    #[test]
    fn vertical_names_both_slots_whose_mirrors_share_one_reset() {
        let slots = [(40, "2099-01-03T00:00:00Z"), (40, "2099-01-03T00:00:01Z")];
        let extras = [(40, "2099-01-03T00:00:00Z"), (40, "2099-01-03T00:00:00Z")];
        let lines = vertical_lines(
            weekly_pools(slots, extras).as_bytes(),
            &RenderConfig::default(),
            base_options(false),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains(" 7dᴳ "), "{lines:?}");
        assert!(lines[1].contains(" 7dᶜ "), "{lines:?}");
    }

    #[test]
    fn vertical_keeps_same_cycle_slots_as_separate_ordinal_lines() {
        let lines = vertical_lines(
            VERTICAL_SHARED_CYCLE,
            &RenderConfig::default(),
            base_options(false),
        );

        // Identical reset, horizon and usage do not make these one window: they
        // are three pools, so they keep three lines, ordered by slot. With no
        // titles to borrow, ordinals are the only honest distinction.
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].contains(" 1mo¹ "), "{lines:?}");
        assert!(lines[1].contains(" 1mo² "), "{lines:?}");
        assert!(lines[2].contains(" 1mo³ "), "{lines:?}");
    }

    #[test]
    fn vertical_labels_a_monthly_cycle_in_months_not_calendar_days() {
        // 44640 minutes is 31 days and 43200 is 30; both are one monthly cycle,
        // and printing the day count invites a comparison that means nothing.
        assert_eq!(horizon_label(Some(44640)), "1mo");
        assert_eq!(horizon_label(Some(43200)), "1mo");
        assert_eq!(horizon_label(Some(10080)), "7d");
        assert_eq!(horizon_label(Some(300)), "5h");
        assert_eq!(horizon_label(Some(45)), "45m");
        assert_eq!(horizon_label(None), "?");
    }

    #[test]
    fn vertical_never_dims_a_long_horizon_window() {
        let config = RenderConfig::default();
        let lines = vertical_lines(VERTICAL_CLAUDE, &config, base_options(true));

        // The weekly window (80% remaining, `dim_window_minutes` reached) prints
        // the bright band: this view writes the horizon in its own column, so dim
        // would only cost contrast on the row's most important glyphs.
        let (r, g, b) = hex_to_rgb(&config.severity_color(Severity::Good, false));
        assert!(
            lines[1].contains(&format!("38;2;{r};{g};{b}m")),
            "{lines:?}"
        );
        let (r, g, b) = hex_to_rgb(&config.severity_color(Severity::Good, true));
        assert!(
            !lines[1].contains(&format!("38;2;{r};{g};{b}m")),
            "{lines:?}"
        );
    }

    #[test]
    fn vertical_pacing_marker_never_consumes_a_measured_cell() {
        const FULL: &[u8] = br#"[
            {
                "provider": "claude",
                "usage": {
                    "primary": {
                        "usedPercent": 0,
                        "resetsAt": "2099-01-01T02:30:00Z",
                        "windowMinutes": 300
                    }
                }
            }
        ]"#;

        let config = RenderConfig::default();
        let lines = vertical_lines(FULL, &config, base_options(true));

        // A full bar with a marker mid-body used to show a coloured hole. The
        // tick is drawn over the track, so the cell keeps its fill as background.
        assert!(lines[0].contains('│'), "{lines:?}");
        let (r, g, b) = hex_to_rgb(&config.severity_color(Severity::Good, false));
        // Count inside the plate only: the sigil chip is painted with the same
        // fill colour and would otherwise be counted as a bar cell.
        let plate = lines[0]
            .split_once('▕')
            .and_then(|(_, rest)| rest.split_once('▏'))
            .map(|(body, _)| body)
            .expect("plate body");
        let filled = plate.matches(&format!("48;2;{r};{g};{b}m")).count();
        assert_eq!(filled, config.vertical_bar_width, "{lines:?}");
    }

    #[test]
    fn vertical_bar_width_sets_the_body_and_is_clamped_to_a_readable_floor() {
        let mut config = RenderConfig {
            vertical_bar_width: 8,
            ..RenderConfig::default()
        };
        let lines = vertical_lines(VERTICAL_CLAUDE, &config, base_options(false));
        assert_eq!(plate_cells(&lines[0]), 8, "{lines:?}");

        // A width below the floor would render a bar too coarse to read a
        // percentage from; the strip clamps the same way.
        config.vertical_bar_width = 1;
        let lines = vertical_lines(VERTICAL_CLAUDE, &config, base_options(false));
        assert_eq!(plate_cells(&lines[0]), 8, "{lines:?}");
    }

    #[test]
    fn vertical_separates_provider_blocks_with_one_blank_line() {
        let payload = [
            String::from_utf8(VERTICAL_CLAUDE.to_vec()).expect("utf8"),
            String::from_utf8(VERTICAL_SHARED_CYCLE.to_vec()).expect("utf8"),
        ]
        .join(",")
        .replace("],[", ",");
        let lines = vertical_lines(
            payload.as_bytes(),
            &RenderConfig::default(),
            base_options(false),
        );

        // Grouping is otherwise carried only by which chip has letters, which is
        // too subtle to parse at a glance on a phone.
        assert_eq!(lines.len(), 7, "{lines:?}");
        assert_eq!(lines[3], "", "{lines:?}");
        assert!(lines[4].starts_with("\u{e0b6}CR\u{e0b4}"), "{lines:?}");
    }

    #[test]
    fn vertical_urgency_order_puts_the_window_about_to_run_out_first() {
        let payload = [
            String::from_utf8(VERTICAL_CLAUDE.to_vec()).expect("utf8"),
            String::from_utf8(VERTICAL_SHARED_CYCLE.to_vec()).expect("utf8"),
        ]
        .join(",")
        .replace("],[", ",");
        let config = RenderConfig {
            vertical_sort: "urgency".into(),
            ..RenderConfig::default()
        };
        let lines = vertical_lines(payload.as_bytes(), &config, base_options(false));

        // Provider blocks are flattened, so every line carries its own chip and
        // no blank separators are drawn.
        assert_eq!(lines.len(), 6, "{lines:?}");
        assert!(lines.iter().all(|line| !line.is_empty()), "{lines:?}");
        assert!(lines[0].contains("CR"), "{lines:?}");
        assert!(lines[0].contains(" 10%"), "{lines:?}");
        assert!(lines[5].contains("CL"), "{lines:?}");
        assert!(lines[5].contains(" 90%"), "{lines:?}");
        // Same-cycle ties keep CodexBar's own slot order rather than sorting by
        // superscript codepoint.
        assert!(lines[0].contains("1mo¹"), "{lines:?}");
        assert!(lines[1].contains("1mo²"), "{lines:?}");
        assert!(lines[2].contains("1mo³"), "{lines:?}");
    }

    #[test]
    fn vertical_reset_clock_answers_when_by_default() {
        let config = RenderConfig {
            reset_description_timezone_offset_minutes: Some(0),
            ..RenderConfig::default()
        };
        let lines = vertical_lines(VERTICAL_CLAUDE, &config, base_options(false));

        // Rows that all read `2d` say nothing about *when*; the clock answers it
        // in six columns without replacing the relative countdown. Countdowns are
        // padded to the widest form, so `1h` carries trailing space.
        assert!(lines[0].contains(" 90% 1h "), "{lines:?}");
        assert!(lines[0].ends_with(" 01:00"), "{lines:?}");
        assert!(lines[1].ends_with(" 00:00"), "{lines:?}");
    }

    #[test]
    fn vertical_aligns_clocks_across_wide_labels_and_two_digit_hours() {
        let payload = r#"[{"provider":"claude","usage":{
            "primary":{"usedPercent":10,"windowMinutes":1440,"resetsAt":"2099-01-01T01:00:00Z"},
            "extraRateWindows":[{"title":"界","window":{
                "usedPercent":20,"windowMinutes":1440,"resetsAt":"2099-01-01T10:23:00Z"}}]
        }}]"#;
        let config = RenderConfig {
            reset_description_timezone_offset_minutes: Some(0),
            ..RenderConfig::default()
        };
        let lines = vertical_lines(payload.as_bytes(), &config, base_options(false));
        assert!(lines[0].ends_with(" 01:00"), "{lines:?}");
        assert!(lines[1].ends_with(" 10:23 10:23"), "{lines:?}");
        assert_eq!(lines[0].width(), lines[1].width(), "{lines:?}");
    }

    #[test]
    fn vertical_reset_clock_can_be_traded_back_for_six_columns() {
        let plain = RenderConfig {
            vertical_reset_clock: false,
            reset_description_timezone_offset_minutes: Some(0),
            ..RenderConfig::default()
        };
        let lines = vertical_lines(VERTICAL_CLAUDE, &plain, base_options(false));
        let clocked = vertical_lines(
            VERTICAL_CLAUDE,
            &RenderConfig {
                reset_description_timezone_offset_minutes: Some(0),
                ..RenderConfig::default()
            },
            base_options(false),
        );

        // Opting out costs the wall time but nothing else: the countdown stays,
        // and the six columns are the only difference in the line.
        assert!(lines[0].contains(" 90% 1h"), "{lines:?}");
        assert!(!lines[0].contains("01:00"), "{lines:?}");
        assert_eq!(
            clocked[0].chars().count() - lines[0].chars().count(),
            6,
            "{lines:?} {clocked:?}"
        );
    }

    #[test]
    fn vertical_puts_strip_level_state_on_its_own_trailing_line() {
        let config = RenderConfig::default();
        let lines = vertical_lines(
            VERTICAL_CLAUDE,
            &config,
            RenderOptions {
                color: false,
                stale: true,
                degraded_cli: true,
                now_epoch: 4_070_908_800,
                freshness: None,
                stale_providers: &[],
            },
        );

        // Stale/degraded are properties of the snapshot, not of one window, and
        // a vertical view has no shared line to trail them on.
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(
            lines[3],
            format!("{} {}", config.stale_glyph, config.degraded_cli_glyph),
            "{lines:?}"
        );
        // A stale snapshot cannot place a pacing marker, but the countdown is the
        // reading rather than the pacing, so it survives and only turns grey.
        assert!(!lines[0].contains('│'), "{lines:?}");
        assert!(lines[0].contains(" 90% 1h"), "{lines:?}");
    }

    #[test]
    fn portable_vertical_keeps_state_and_empty_labels_without_ansi() {
        let config = RenderConfig {
            terminal_bar_mode: "portable".into(),
            ..RenderConfig::default()
        };
        let options = RenderOptions {
            stale: true,
            degraded_cli: true,
            ..base_options(true)
        };
        assert_eq!(
            render_vertical(b"[]", &config, options).unwrap(),
            "AI none\nstale cli\n"
        );
        assert_eq!(
            render_vertical(TWO_FRESH_PROVIDERS, &config, options).unwrap(),
            "CX 90%/1h\nCL 80%/1h\nstale cli\n"
        );
    }

    #[test]
    fn stale_countdowns_hide_elapsed_resets_but_keep_the_last_minute() {
        let payload = br#"[{"provider":"claude","usage":{
            "primary":{"usedPercent":20,"resetsAt":"2098-12-31T23:59:59Z"},
            "secondary":{"usedPercent":30,"resetsAt":"2099-01-01T00:00:30Z"}
        }}]"#;
        let options = RenderOptions {
            stale: true,
            ..base_options(false)
        };
        let mut config = RenderConfig::default();
        let lines = vertical_lines(payload, &config, options);
        assert!(lines[0].contains(" 80% ?"), "{lines:?}");
        assert!(lines[1].contains(" 70% now"), "{lines:?}");
        config.terminal_bar_mode = "portable".into();
        assert_eq!(
            render_zellij(payload, &config, options).unwrap(),
            "CL 80%/? 70%/now stale\n"
        );
    }

    #[test]
    fn vertical_renders_idle_when_nothing_is_renderable() {
        let lines = vertical_lines(
            include_bytes!("../../../test/fixtures/codexbar-empty.json"),
            &RenderConfig::default(),
            base_options(false),
        );

        assert_eq!(lines, vec!["AI none".to_string()], "{lines:?}");
    }
    #[test]
    fn optional_freshness_respects_stale_and_source() {
        let mut config = RenderConfig {
            freshness: "age+source".into(),
            ..RenderConfig::default()
        };
        for (age, stale, source, suffix) in [
            (42, false, "serve", "42s serve"),
            (239, false, "cli", "3m cli"),
            (240, false, "serve", "4m serve"),
            (241, true, "serve", "⚠"),
        ] {
            let output = render_zellij(
                CLAUDE_RENDERABLE,
                &config,
                RenderOptions {
                    stale,
                    freshness: Some(Freshness {
                        age_seconds: age,
                        source,
                    }),
                    ..base_options(false)
                },
            )
            .expect("freshness fixture renders");
            assert!(output.trim_end().ends_with(suffix), "{output:?}");
            if stale {
                assert!(!output.contains("4m serve"), "{output:?}");
            }
        }
        config.freshness = "source".into();
        let output = render_tmux(
            CLAUDE_RENDERABLE,
            &config,
            RenderOptions {
                freshness: Some(Freshness {
                    age_seconds: 42,
                    source: "cli",
                }),
                ..base_options(false)
            },
        )
        .expect("source fixture renders");
        assert!(output.ends_with("cli#[default]"), "{output:?}");
    }

    #[test]
    fn severity_glyphs_distinguish_bands_without_color() {
        let config = RenderConfig {
            severity_glyphs: true,
            ..RenderConfig::default()
        };
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":10}}},
            {"provider":"claude","usage":{"primary":{"usedPercent":70}}},
            {"provider":"copilot","usage":{"primary":{"usedPercent":95}}}
        ]"#;
        let rows = render_rows(payload, &config, base_options(false), OutputFormat::Zellij)
            .expect("severity fixture renders");
        assert_eq!(rows.len(), 3);
        for (row, marker) in rows.iter().zip(["+", "!", "x"]) {
            assert!(row.text.contains(&format!("▏{marker}")), "{row:?}");
            assert!(!row.text.contains('\x1b'), "{row:?}");
        }
    }
}
