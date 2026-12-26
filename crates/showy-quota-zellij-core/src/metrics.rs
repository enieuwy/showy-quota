use serde::Serialize;
use serde_json::Value;

use crate::cache::SliceFreshness;
use crate::codexbar::{
    cache_payload_is_usable, is_errored, is_renderable, is_windowless, valid_provider_id,
    NamedWindow, ProviderRecord, UsageWindow, MAX_USAGE_JSON_BYTES,
};
use crate::config::{RenderConfig, ThresholdPolicy};
use crate::palette::Severity;
use crate::providers::{capitalize, display_name};
use crate::render::{provider_sigil, window_not_started, RenderError};
use crate::reset::{minutes_until_epoch, parse_offset_datetime, reset_epoch};
use crate::sketchybar::{elapsed_marker_epoch, marker_percentage_from_x};
use crate::sketchybar_ring::{friendly_duration, friendly_length};

/// Pace resolution when the caller names none: the stock SketchyBar slider
/// width (`SHOWY_QUOTA_PNG_BAR_W`), so every surface quantizes the
/// time-left marker the same way.
pub const DEFAULT_PACE_WIDTH: i64 = 80;

#[derive(Serialize)]
pub(crate) struct ProviderMetric {
    pub(crate) provider: String,
    pub(crate) windows: WindowsMetric,
    #[serde(rename = "extraRateWindows")]
    pub(crate) extra_rate_windows: Vec<ExtraWindowMetric>,
    /// CodexBar's incident block for the provider, when it publishes one.
    /// Consumers need it to tell "the provider is down" from "you are out of
    /// quota"; both look like a failing request from the outside.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status: Option<StatusMetric>,
    pub(crate) error: Option<ErrorMetric>,
}

#[derive(Clone, Serialize)]
pub(crate) struct StatusMetric {
    pub(crate) indicator: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) url: Option<String>,
    /// The status page's own wording (`Partial outage`), when it sends one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) description: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct WindowsMetric {
    pub(crate) primary: Option<WindowMetric>,
    pub(crate) secondary: Option<WindowMetric>,
    pub(crate) tertiary: Option<WindowMetric>,
}

#[derive(Clone, Serialize)]
pub(crate) struct WindowMetric {
    pub(crate) severity: crate::palette::Severity,
    pub(crate) policy: crate::config::ThresholdPolicy,
    /// `rateWindowLabels[slot]`, else the window's horizon (`Weekly`,
    /// `5-hour`), else the capitalised slot.
    pub(crate) label: String,
    #[serde(rename = "usedPercent")]
    pub(crate) used_percent: i32,
    #[serde(rename = "remainingPercent")]
    pub(crate) remaining_percent: i32,
    #[serde(rename = "resetsAt")]
    resets_at: Option<String>,
    #[serde(rename = "resetDescription")]
    reset_description: Option<String>,
    #[serde(rename = "windowMinutes")]
    window_minutes: Option<i64>,
    #[serde(rename = "minutesUntilReset")]
    pub(crate) minutes_until_reset: Option<i64>,
    #[serde(flatten)]
    timing: Timing,
}

#[derive(Serialize)]
pub(crate) struct ExtraWindowMetric {
    pub(crate) severity: Option<crate::palette::Severity>,
    pub(crate) policy: crate::config::ThresholdPolicy,
    pub(crate) title: Option<String>,
    /// The title, else the window's horizon, else `Extra`.
    pub(crate) label: String,
    #[serde(rename = "usageKnown")]
    pub(crate) usage_known: bool,
    #[serde(rename = "usedPercent")]
    pub(crate) used_percent: Option<i32>,
    #[serde(rename = "remainingPercent")]
    pub(crate) remaining_percent: Option<i32>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<String>,
    #[serde(rename = "resetDescription")]
    reset_description: Option<String>,
    #[serde(rename = "windowMinutes")]
    window_minutes: Option<i64>,
    #[serde(rename = "minutesUntilReset")]
    pub(crate) minutes_until_reset: Option<i64>,
    /// Set on a window CodexBar stopped sending, kept by the fetcher: the
    /// epoch second it was last measured. Its values are last-known.
    #[serde(rename = "lastKnownAt")]
    pub(crate) last_known_at: Option<i64>,
    #[serde(flatten)]
    timing: Timing,
}

impl ExtraWindowMetric {
    /// A current measurement: known usage that CodexBar still sends. Text
    /// surfaces (template, prompt, Waybar/Polybar) pick windows from these.
    pub(crate) fn is_live(&self) -> bool {
        self.usage_known && self.last_known_at.is_none()
    }
}

/// Reset facts derived once from a window's reset and length, with the same
/// reset parser and pace math every renderer uses.
#[derive(Clone, Copy, Default, Serialize)]
pub(crate) struct Timing {
    #[serde(rename = "resetsAtEpoch")]
    pub(crate) resets_at_epoch: Option<i64>,
    /// The reset time has passed: the measurement describes a window that
    /// is already over.
    pub(crate) expired: bool,
    /// The reset is closer than the window policy's `time` minutes: the
    /// renderers draw this countdown in the warning colour.
    urgent: bool,
    /// Fraction of the window still to run (0–1), the renderers' pacing
    /// marker quantized at the pace width. `None` without a parseable reset
    /// and a window length.
    #[serde(rename = "timeLeftFraction")]
    pub(crate) time_left_fraction: Option<f64>,
}

#[derive(Clone, Serialize)]
pub(crate) struct ErrorMetric {
    kind: ErrorKind,
    pub(crate) message: String,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ErrorKind {
    Auth,
    Cookies,
    Network,
    Unknown,
}

pub fn emit_provider_metrics(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> Result<String, RenderError> {
    let metrics = provider_metrics_filtered(payload, config, now_epoch, pace_width)?.metrics;
    serde_json::to_string(&metrics).map_err(|_| RenderError::InvalidPayload)
}

/// Metrics JSON plus the filtered provider set, so a caller that needs both
/// (the metrics rows and the degraded-marker decision) parses once. The
/// visible set is what the degraded marker must consult: metadata for a
/// filtered-out provider is not on screen.
pub struct MetricsWithVisible {
    pub rendered: String,
    pub visible_providers: Vec<String>,
}

pub fn emit_provider_metrics_with_visible(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> Result<MetricsWithVisible, RenderError> {
    let filtered = provider_metrics_filtered(payload, config, now_epoch, pace_width)?;
    let rendered =
        serde_json::to_string(&filtered.metrics).map_err(|_| RenderError::InvalidPayload)?;
    Ok(MetricsWithVisible {
        rendered,
        visible_providers: filtered.visible_providers,
    })
}

pub(crate) fn provider_metrics(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
) -> Result<Vec<ProviderMetric>, RenderError> {
    provider_metrics_filtered(payload, config, now_epoch, DEFAULT_PACE_WIDTH)
        .map(|filtered| filtered.metrics)
}

pub(crate) struct FilteredMetrics {
    pub(crate) metrics: Vec<ProviderMetric>,
    pub(crate) metric_records: Vec<usize>,
    /// Prepared records, including drawable records with no metric row.
    pub(crate) records: Vec<PreparedProvider>,
    pub(crate) visible_providers: Vec<String>,
    /// Valid records in the payload, before any filter.
    pub(crate) total: usize,
    /// Records that could draw (renderable or errored) after window
    /// visibility, before the provider filters.
    pub(crate) candidates: usize,
}

pub(crate) struct PreparedProvider {
    pub(crate) record: ProviderRecord,
    pub(crate) windows: Vec<PresentedWindow>,
    pub(crate) positional: [Option<usize>; 3],
    pub(crate) status: Option<StatusMetric>,
    pub(crate) extras: Extras,
}

impl PreparedProvider {
    pub(crate) fn extra(&self, extra: &NamedWindow) -> Option<&PresentedWindow> {
        self.windows.get(extra.prepared_index?)
    }
}

pub(crate) fn provider_metrics_filtered(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> Result<FilteredMetrics, RenderError> {
    collect_metrics(payload, config, now_epoch, pace_width, false)
}
/// State preparation also applies the cache payload validity rule.
pub(crate) fn provider_metrics_presented(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> Result<FilteredMetrics, RenderError> {
    collect_metrics(payload, config, now_epoch, pace_width, true)
}

fn collect_metrics(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
    require_cache: bool,
) -> Result<FilteredMetrics, RenderError> {
    let PreparedRecords {
        records,
        total,
        candidates,
    } = prepare_records(payload, config, now_epoch, pace_width, require_cache)?;
    let mut visible_providers: Vec<String> = records
        .iter()
        .map(|prepared| prepared.record.provider.clone())
        .collect();
    visible_providers.sort();
    visible_providers.dedup();
    let mut rows: Vec<(ProviderMetric, usize)> = records
        .iter()
        .enumerate()
        .filter_map(|(index, prepared)| {
            provider_metric(prepared, config).map(|metric| (metric, index))
        })
        .collect();
    sort_metrics(&mut rows, config);
    let (metrics, metric_records) = rows.into_iter().unzip();
    Ok(FilteredMetrics {
        metrics,
        metric_records,
        records,
        visible_providers,
        total,
        candidates,
    })
}

pub(crate) struct PreparedRecords {
    pub(crate) records: Vec<PreparedProvider>,
    total: usize,
    candidates: usize,
}

/// Shared parse, visibility and window-facts preparation for native surfaces.
pub(crate) fn prepare_records(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
    require_cache: bool,
) -> Result<PreparedRecords, RenderError> {
    let values = parse_display_array(payload)?;
    // A nonempty array with no usable record is not an available cache.
    if require_cache && !cache_payload_is_usable(&values) {
        return Err(RenderError::InvalidPayload);
    }
    let parsed = display_records(values);
    let total = parsed.len();
    let mut candidates = 0;
    let records: Vec<PreparedProvider> = parsed
        .into_iter()
        .filter_map(|mut record| {
            let included = passes_provider_filters(&record, config);
            // Only included providers need reset parsing, text and metadata.
            // Their facts retain original positions and last-known error windows.
            let mut windows = if included {
                presented_windows(&record, config, now_epoch, pace_width)
            } else {
                Vec::new()
            };
            if !config.filter_record_windows(&mut record) {
                return None;
            }
            // Candidate counts precede provider filtering, so excluded records
            // still pass through window visibility, but never fact preparation.
            if is_renderable(&record) || is_errored(&record) {
                candidates += 1;
            }
            if !included {
                return None;
            }
            if let Some(usage) = &mut record.usage {
                // Filtering keeps every extra entry, including hidden windows.
                let start = windows.len() - usage.extra_rate_windows.len();
                for (index, extra) in usage.extra_rate_windows.iter_mut().enumerate() {
                    extra.prepared_index = Some(start + index);
                }
            }
            let positional = prepared_positions(&record, &mut windows, config);
            Some(PreparedProvider {
                status: status_metric(&record),
                extras: extras(&record),
                record,
                windows,
                positional,
            })
        })
        .collect();
    Ok(PreparedRecords {
        records,
        total,
        candidates,
    })
}

/// Filtering can promote a pool window into a positional slot. Reuse that
/// window's parsed timing, while applying the promoted slot's label/policy.
fn prepared_positions(
    record: &ProviderRecord,
    windows: &mut Vec<PresentedWindow>,
    config: &RenderConfig,
) -> [Option<usize>; 3] {
    let Some(usage) = &record.usage else {
        return [None; 3];
    };
    let mut positions = [None; 3];
    for (index, (slot, window)) in [
        ("primary", usage.primary.as_ref()),
        ("secondary", usage.secondary.as_ref()),
        ("tertiary", usage.tertiary.as_ref()),
    ]
    .into_iter()
    .enumerate()
    {
        let Some(window) = window else {
            continue;
        };
        if let Some(found) = windows
            .iter()
            .position(|facts| facts.slot == slot && (facts.visible || is_errored(record)))
        {
            positions[index] = Some(found);
            continue;
        }
        let Some(origin) = windows.iter().find(|facts| {
            facts.slot.starts_with("extra:")
                && facts.visible
                && facts.usage_known
                && facts.last_known_at.is_none()
        }) else {
            continue;
        };
        let mut promoted = origin.clone();
        promoted.slot = slot.to_owned();
        promoted.label = slot_label(record, slot, window.window_minutes());
        promoted.ring_label = record
            .rate_window_labels
            .get(slot)
            .map(|label| crate::sketchybar::sanitize_field(label))
            .unwrap_or_else(|| capitalize(slot));
        promoted.policy = config.policy(&record.provider, slot, window.window_minutes());
        promoted.severity = promoted
            .remaining_percent
            .map(|remaining| promoted.policy.severity(remaining));
        promoted.timing.urgent = !promoted.timing.expired
            && promoted
                .minutes_until_reset
                .is_some_and(|minutes| minutes < promoted.policy.time);
        promoted.visible = false;
        positions[index] = Some(windows.len());
        windows.push(promoted);
    }
    positions
}

/// Parse the array transport shared by display emitters. Invalid records are
/// ignored so one bad provider cannot discard an otherwise usable snapshot;
/// only transport-level failures are fatal.
pub(crate) fn parse_display_payload(payload: &[u8]) -> Result<Vec<ProviderRecord>, RenderError> {
    Ok(display_records(parse_display_array(payload)?))
}

fn parse_display_array(payload: &[u8]) -> Result<Vec<Value>, RenderError> {
    if payload.len() > MAX_USAGE_JSON_BYTES {
        return Err(RenderError::InvalidPayload);
    }
    let value: Value = serde_json::from_slice(payload).map_err(|_| RenderError::InvalidPayload)?;
    let Value::Array(records) = value else {
        return Err(RenderError::InvalidPayload);
    };
    Ok(records)
}

fn display_records(records: Vec<Value>) -> Vec<ProviderRecord> {
    records
        .into_iter()
        .filter_map(|record| serde_json::from_value::<ProviderRecord>(record).ok())
        .filter(|record| valid_provider_id(&record.provider))
        .collect()
}

fn provider_metric(prepared: &PreparedProvider, config: &RenderConfig) -> Option<ProviderMetric> {
    let record = &prepared.record;
    let has_renderable_window = has_renderable_window(record);
    match (record.error.as_ref(), has_renderable_window) {
        (None, true) => Some(renderable_metric(prepared, config)),
        // An error beside usable usage (the fetch keeps last-known usage
        // next to a fresh error) must stay visible in metrics: the rows and
        // ring bodies draw an errored provider greyed with no lanes, so the
        // metric is an error metric too, not a renderable one.
        (Some(error), _) => Some(error_metric(prepared, error)),
        // CodexBar answered with no window object at all: the renderers
        // draw it greyed (codexbar::is_errored), so the metric says why.
        (None, false) if is_windowless(record) => Some(error_metric(
            prepared,
            &Value::String(QUOTA_UNAVAILABLE.to_owned()),
        )),
        _ => None,
    }
}

const QUOTA_UNAVAILABLE: &str = "quota unavailable";

fn renderable_metric(prepared: &PreparedProvider, config: &RenderConfig) -> ProviderMetric {
    let record = &prepared.record;
    let slot = |index: usize| {
        prepared.positional[index].and_then(|index| window_metric(&prepared.windows[index]))
    };
    ProviderMetric {
        provider: record.provider.clone(),
        windows: WindowsMetric {
            primary: slot(0),
            secondary: slot(1),
            tertiary: slot(2),
        },
        extra_rate_windows: record
            .usage
            .iter()
            .flat_map(|usage| &usage.extra_rate_windows)
            .filter_map(|extra| {
                prepared
                    .extra(extra)
                    .map(|facts| extra_window_metric(facts, extra, config, &record.provider))
            })
            .collect(),
        status: prepared.status.clone(),
        error: None,
    }
}

/// CodexBar's incident block, normalised once for every consumer: trim, drop
/// control characters, then reject empty/`none`. The terminal tint, the
/// SketchyBar status field, and this metric all read the same token, so an
/// indicator must never appear in one surface and vanish from another.
pub(crate) fn normalized_status_indicator(record: &ProviderRecord) -> Option<String> {
    let indicator = record.status.as_ref()?.indicator.as_deref()?;
    let cleaned = clean_text(indicator)?;
    if cleaned == "none" {
        return None;
    }
    Some(cleaned)
}

fn status_metric(record: &ProviderRecord) -> Option<StatusMetric> {
    let indicator = normalized_status_indicator(record)?;
    let status = record.status.as_ref()?;
    Some(StatusMetric {
        indicator,
        url: status.url.as_deref().and_then(clean_text),
        description: status.description.as_deref().and_then(clean_text),
    })
}

/// Payload text for a display surface: control characters dropped and
/// trimmed; nothing left reads as absent.
fn clean_text(text: &str) -> Option<String> {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn error_metric(prepared: &PreparedProvider, error: &Value) -> ProviderMetric {
    let record = &prepared.record;
    let message = sanitize_error_message(error_raw(error));
    ProviderMetric {
        provider: record.provider.clone(),
        windows: WindowsMetric {
            primary: None,
            secondary: None,
            tertiary: None,
        },
        extra_rate_windows: Vec::new(),
        status: prepared.status.clone(),
        error: Some(ErrorMetric {
            kind: error_kind(&message),
            message,
        }),
    }
}

fn passes_provider_filters(record: &ProviderRecord, config: &RenderConfig) -> bool {
    valid_provider_id(&record.provider)
        && (config.providers.is_empty() || contains(&config.providers, &record.provider))
        && !contains(&config.providers_exclude, &record.provider)
}

/// A provider counts as having renderable usage exactly when the renderers
/// draw a usage chunk for it: a numeric `usedPercent` on a positional
/// window. Extra rate windows alone do not count — the strip renders `AI
/// idle` for an extras-only record, so the metrics gate must agree, or
/// `emptyReason` reports `null` for a visibly empty strip.
fn has_renderable_window(record: &ProviderRecord) -> bool {
    record.usage.as_ref().is_some_and(|usage| {
        [
            usage.primary.as_ref(),
            usage.secondary.as_ref(),
            usage.tertiary.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|window| numeric_percent(window.used_percent).is_some())
    })
}

/// A positional window's name: CodexBar's `rateWindowLabels[slot]`, else its
/// horizon, else the slot itself.
fn slot_label(record: &ProviderRecord, slot: &str, minutes: Option<i64>) -> String {
    record
        .rate_window_labels
        .get(slot)
        .and_then(|label| clean_text(label))
        .or_else(|| horizon_label(minutes))
        .unwrap_or_else(|| capitalize(slot))
}

/// An extra window's name: its title (`Grok Bot`), else its horizon.
fn extra_label(extra: &NamedWindow) -> String {
    extra
        .title
        .as_deref()
        .and_then(clean_text)
        .or_else(|| horizon_label(extra.window.as_ref().and_then(UsageWindow::window_minutes)))
        .unwrap_or_else(|| String::from("Extra"))
}

/// `Weekly`, `Monthly`, `Daily`, `3-day`, `5-hour` or `90-minute`.
fn horizon_label(minutes: Option<i64>) -> Option<String> {
    Some(match minutes.filter(|minutes| *minutes > 0)? {
        10_080 => String::from("Weekly"),
        43_200 => String::from("Monthly"),
        1_440 => String::from("Daily"),
        minutes if minutes % 1_440 == 0 => format!("{}-day", minutes / 1_440),
        minutes if minutes % 60 == 0 => format!("{}-hour", minutes / 60),
        minutes => format!("{minutes}-minute"),
    })
}

/// Minutes to the reset plus the [`Timing`] facts, from one reset parse.
fn reset_facts(
    window: &UsageWindow,
    policy: ThresholdPolicy,
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> (Option<i64>, Timing) {
    let tz = config.reset_description_timezone_offset_minutes;
    let Some(reset) = window.reset_value() else {
        return (None, Timing::default());
    };
    let resets_at_epoch = reset_epoch(reset, now_epoch, tz);
    let minutes_until_reset =
        resets_at_epoch.and_then(|epoch| minutes_until_epoch(epoch, now_epoch));
    let expired = resets_at_epoch.is_some_and(|epoch| epoch <= now_epoch);
    let pace_width = pace_width.clamp(2, 4_096);
    let time_left_fraction = window
        .window_minutes()
        .zip(resets_at_epoch)
        .and_then(|(minutes, epoch)| elapsed_marker_epoch(epoch, minutes, now_epoch, pace_width))
        .and_then(|marker| marker_percentage_from_x(marker, pace_width))
        .map(|percent| percent as f64 / 100.0);
    (
        minutes_until_reset,
        Timing {
            resets_at_epoch,
            expired,
            urgent: !expired && minutes_until_reset.is_some_and(|minutes| minutes < policy.time),
            time_left_fraction,
        },
    )
}

fn window_metric(window: &PresentedWindow) -> Option<WindowMetric> {
    Some(WindowMetric {
        severity: window.severity?,
        policy: window.policy,
        label: window.label.clone(),
        used_percent: window.used_percent?,
        remaining_percent: window.remaining_percent?,
        resets_at: window.resets_at.clone(),
        reset_description: window.reset_description.clone(),
        window_minutes: window.window_minutes,
        minutes_until_reset: window.minutes_until_reset,
        timing: window.timing,
    })
}

fn extra_window_metric(
    window: &PresentedWindow,
    extra: &NamedWindow,
    config: &RenderConfig,
    provider: &str,
) -> ExtraWindowMetric {
    let present = extra.window.is_some();
    let known = present && window.usage_known;
    ExtraWindowMetric {
        severity: known.then_some(window.severity).flatten(),
        policy: if present {
            window.policy
        } else {
            config.policy(provider, "", None)
        },
        title: window.extra_title.clone(),
        label: if present {
            window.label.clone()
        } else {
            extra_label(extra)
        },
        usage_known: known,
        used_percent: known.then_some(window.used_percent).flatten(),
        remaining_percent: known.then_some(window.remaining_percent).flatten(),
        resets_at: known.then(|| window.resets_at.clone()).flatten(),
        reset_description: known.then(|| window.reset_description.clone()).flatten(),
        window_minutes: known.then_some(window.window_minutes).flatten(),
        minutes_until_reset: known.then_some(window.minutes_until_reset).flatten(),
        last_known_at: window.last_known_at,
        timing: if known {
            window.timing
        } else {
            Timing::default()
        },
    }
}

// ── presentation ───────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ProviderState {
    Fresh,
    Stale,
    Error,
}

/// Everything a pane needs to draw one provider, with every number decided
/// here: the same policy, severity, reset and pace math as the bars.
#[derive(Serialize)]
pub(crate) struct ProviderPresentation {
    id: String,
    name: String,
    tag: String,
    /// The provider's logo file ([`RenderConfig::provider_logo`]), or null.
    logo: Option<String>,
    plan: Option<String>,
    pub(crate) state: ProviderState,
    /// The sanitized error message when `state` is `error`.
    reason: Option<String>,
    error: Option<ErrorMetric>,
    source: String,
    #[serde(rename = "updatedAt")]
    updated_at: Option<i64>,
    #[serde(rename = "ageSeconds")]
    age_seconds: Option<i64>,
    stale: bool,
    /// Visible windows in slot order, then every extra rate window; a
    /// model-pool provider whose extras mirror its slots
    /// (`sketchybar::extras_replace_slots`) lists its extras only, as the
    /// SketchyBar rows draw it. An errored provider keeps the last-known
    /// windows the fetcher carried.
    windows: Vec<PresentedWindow>,
    /// `slot` of the window with the least quota left, among measured
    /// windows whose reset has not passed; ties keep the earlier window.
    #[serde(rename = "worstWindow")]
    worst_window: Option<String>,
    /// 1-based rank of the worst window's remaining quota across fresh
    /// providers, tightest first; ties keep render order.
    #[serde(rename = "quotaRank")]
    quota_rank: Option<usize>,
    #[serde(skip)]
    worst_remaining: Option<i32>,
    status: Option<StatusMetric>,
    extras: Extras,
}

#[derive(Clone, Serialize)]
pub(crate) struct PresentedWindow {
    pub(crate) slot: String,
    label: String,
    #[serde(skip)]
    visible: bool,
    #[serde(skip)]
    pub(crate) ring_label: String,
    #[serde(skip)]
    extra_title: Option<String>,
    #[serde(skip)]
    pub(crate) ring_minutes: Option<i64>,
    #[serde(skip)]
    pub(crate) ring_reset_minutes: Option<i64>,
    #[serde(skip)]
    pub(crate) ring_timing: Timing,
    #[serde(rename = "usageKnown")]
    pub(crate) usage_known: bool,
    idle: bool,
    #[serde(rename = "usedPercent")]
    pub(crate) used_percent: Option<i32>,
    #[serde(rename = "remainingPercent")]
    pub(crate) remaining_percent: Option<i32>,
    pub(crate) severity: Option<Severity>,
    pub(crate) policy: ThresholdPolicy,
    #[serde(rename = "resetsAt")]
    resets_at: Option<String>,
    #[serde(rename = "resetDescription")]
    reset_description: Option<String>,
    #[serde(skip)]
    pub(crate) reset: String,
    #[serde(rename = "windowMinutes")]
    pub(crate) window_minutes: Option<i64>,
    #[serde(rename = "minutesUntilReset")]
    pub(crate) minutes_until_reset: Option<i64>,
    countdown: Option<String>,
    #[serde(rename = "resetIn")]
    reset_in: Option<String>,
    length: String,
    /// A window CodexBar no longer sends, kept by the fetcher: the epoch
    /// second it was last measured. Its values are last-known, so every
    /// surface draws it stale, with no pace.
    #[serde(rename = "lastKnownAt")]
    pub(crate) last_known_at: Option<i64>,
    #[serde(flatten)]
    pub(crate) timing: Timing,
}

#[derive(Clone, Serialize)]
pub(crate) struct Extras {
    cost: Option<CostFacts>,
    credits: Option<CreditFacts>,
    #[serde(rename = "bankedResets")]
    pub(crate) banked_resets: Option<BankedResets>,
    pub(crate) details: Vec<DetailFacts>,
}

/// `usage.providerCost`: spend against a money cap, or a balance.
#[derive(Clone, Serialize)]
struct CostFacts {
    period: Option<String>,
    used: Option<f64>,
    limit: Option<f64>,
    balance: Option<f64>,
    #[serde(rename = "currencyCode")]
    currency_code: Option<String>,
    /// Spend ran past a positive cap.
    overspent: bool,
}

/// Top-level `credits`: a prepaid balance.
#[derive(Clone, Serialize)]
struct CreditFacts {
    remaining: f64,
    #[serde(rename = "updatedAt")]
    updated_at: Option<i64>,
}

/// `usage.codexResetCredits`: banked rate-limit resets.
#[derive(Clone, Serialize)]
pub(crate) struct BankedResets {
    #[serde(rename = "availableCount")]
    pub(crate) available_count: i64,
    /// Earliest expiry among the available credits.
    #[serde(rename = "soonestExpiresAt")]
    pub(crate) soonest_expires_at: Option<i64>,
}

/// One `usage.details[].rows[]` entry, verbatim text.
#[derive(Clone, Serialize)]
pub(crate) struct DetailFacts {
    pub(crate) label: String,
    pub(crate) value: String,
    #[serde(rename = "secondaryValue")]
    pub(crate) secondary_value: Option<String>,
}

/// Presentation rows for the metric rows `filtered` holds, same order. The
/// rows must come from [`provider_metrics_presented`], which keeps each
/// record as CodexBar sent it.
pub(crate) fn provider_presentations(
    filtered: &FilteredMetrics,
    freshness: impl Fn(&str) -> SliceFreshness,
    logo: impl Fn(&str) -> Option<String>,
) -> Vec<ProviderPresentation> {
    let mut providers: Vec<ProviderPresentation> = filtered
        .metrics
        .iter()
        .zip(&filtered.metric_records)
        .map(|(metric, &index)| {
            let prepared = &filtered.records[index];
            provider_presentation(
                metric,
                prepared,
                freshness(&metric.provider),
                logo(&metric.provider),
            )
        })
        .collect();
    let mut ranked: Vec<usize> = (0..providers.len())
        .filter(|&index| {
            providers[index].state == ProviderState::Fresh
                && providers[index].worst_remaining.is_some()
        })
        .collect();
    ranked.sort_by_key(|&index| (providers[index].worst_remaining, index));
    for (rank, index) in ranked.into_iter().enumerate() {
        providers[index].quota_rank = Some(rank + 1);
    }
    providers
}

fn provider_presentation(
    metric: &ProviderMetric,
    prepared: &PreparedProvider,
    freshness: SliceFreshness,
    logo: Option<String>,
) -> ProviderPresentation {
    let record = &prepared.record;
    let name = display_name(&record.provider);
    // A model-pool provider whose extras mirror its slots lists the pools
    // only, as the SketchyBar rows draw it: its slots would repeat them.
    let pooled = record.usage.as_ref().is_some_and(|usage| {
        let slots = [
            usage.primary.as_ref(),
            usage.secondary.as_ref(),
            usage.tertiary.as_ref(),
        ]
        .map(|window| window.filter(|window| window.used_percent.is_some()));
        crate::sketchybar::extras_replace_slots(&record.provider, &slots, &usage.extra_rate_windows)
    });
    let windows: Vec<PresentedWindow> = prepared
        .windows
        .iter()
        .filter(|window| window.visible)
        .filter(|window| !(pooled && !window.slot.starts_with("extra:")))
        .cloned()
        .collect();
    // A kept window CodexBar stopped sending is last-known data: it never
    // ranks as the provider's live worst window.
    let worst = windows
        .iter()
        .filter(|window| {
            window.usage_known && !window.timing.expired && window.last_known_at.is_none()
        })
        .min_by_key(|window| window.remaining_percent);
    let state = if metric.error.is_some() {
        ProviderState::Error
    } else if freshness.stale {
        ProviderState::Stale
    } else {
        ProviderState::Fresh
    };
    ProviderPresentation {
        id: record.provider.clone(),
        tag: provider_sigil(&record.provider),
        logo,
        plan: plan(record, &name),
        name,
        state,
        reason: metric.error.as_ref().map(|error| error.message.clone()),
        error: metric.error.clone(),
        source: freshness.source,
        updated_at: freshness.updated_at,
        age_seconds: freshness.age_seconds,
        stale: freshness.stale,
        worst_window: worst.map(|window| window.slot.clone()),
        worst_remaining: worst.and_then(|window| window.remaining_percent),
        quota_rank: None,
        windows,
        status: prepared.status.clone(),
        extras: prepared.extras.clone(),
    }
}

/// Every window the bars may show for the record: window visibility
/// applies, a positional slot without usage stays as an idle row, and
/// every extra rate window keeps its place, measured or not.
fn presented_windows(
    record: &ProviderRecord,
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> Vec<PresentedWindow> {
    let Some(usage) = record.usage.as_ref() else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for (slot, window) in [
        ("primary", usage.primary.as_ref()),
        ("secondary", usage.secondary.as_ref()),
        ("tertiary", usage.tertiary.as_ref()),
    ] {
        let Some(window) = window else {
            continue;
        };
        let minutes = window.window_minutes();
        windows.push(presented_window(
            slot.to_owned(),
            slot_label(record, slot, minutes),
            Some(window),
            config.policy(&record.provider, slot, minutes),
            config,
            now_epoch,
            pace_width,
        ));
        windows.last_mut().unwrap().visible = config.window_enabled(slot, minutes);
        windows.last_mut().unwrap().ring_label = record
            .rate_window_labels
            .get(slot)
            .map(|label| crate::sketchybar::sanitize_field(label))
            .unwrap_or_else(|| capitalize(slot));
    }
    for (index, extra) in usage.extra_rate_windows.iter().enumerate() {
        let minutes = extra.window.as_ref().and_then(UsageWindow::window_minutes);
        windows.push(presented_window(
            format!("extra:{}", index + 1),
            extra_label(extra),
            extra.window.as_ref(),
            config.policy(&record.provider, "", minutes),
            config,
            now_epoch,
            pace_width,
        ));
        let facts = windows.last_mut().unwrap();
        facts.visible = config.extra_window_enabled(minutes);
        facts.extra_title = extra.title.clone();
        facts.ring_label = crate::sketchybar::sanitize_field(
            extra
                .title
                .as_deref()
                .or(extra.id.as_deref())
                .unwrap_or("Extra"),
        );
        if let Some(at) = extra.last_known_at {
            facts.last_known_at = Some(at);
            facts.timing.time_left_fraction = None;
            facts.ring_timing.time_left_fraction = None;
        }
        if extra.usage_known == Some(false) {
            facts.usage_known = false;
            facts.idle = false;
            facts.used_percent = None;
            facts.remaining_percent = None;
            facts.severity = None;
            facts.resets_at = None;
            facts.reset_description = None;
            facts.window_minutes = None;
            facts.minutes_until_reset = None;
            facts.countdown = None;
            facts.reset_in = None;
            facts.length = friendly_length(None);
            facts.timing = Timing::default();
        }
    }
    windows
}

/// `window` is `None` for a placeholder: every number stays null.
fn presented_window(
    slot: String,
    label: String,
    window: Option<&UsageWindow>,
    policy: ThresholdPolicy,
    config: &RenderConfig,
    now_epoch: i64,
    pace_width: i64,
) -> PresentedWindow {
    let used_percent = window.and_then(|window| numeric_percent(window.used_percent));
    let (minutes_until_reset, timing) = window.map_or((None, Timing::default()), |window| {
        reset_facts(window, policy, config, now_epoch, pace_width)
    });
    PresentedWindow {
        visible: true,
        ring_label: String::new(),
        extra_title: None,
        ring_minutes: window.and_then(UsageWindow::window_minutes),
        ring_reset_minutes: minutes_until_reset,
        ring_timing: timing,
        reset: window
            .and_then(UsageWindow::reset_value)
            .unwrap_or_default()
            .to_owned(),
        slot,
        label,
        usage_known: used_percent.is_some(),
        // Not started: a window that reports no usage (its percents stay
        // null), or one measured at zero use with no reset to count down to,
        // which every renderer labels `idle`.
        idle: window.is_some_and(|window| match used_percent {
            Some(used) => window_not_started(window.reset_value(), i64::from(100 - used)),
            None => true,
        }),
        used_percent,
        remaining_percent: used_percent.map(|used| 100 - used),
        severity: used_percent.map(|used| policy.severity(100 - used)),
        policy,
        resets_at: window.and_then(|window| window.resets_at.clone()),
        reset_description: window.and_then(|window| window.reset_description.clone()),
        window_minutes: window.and_then(UsageWindow::window_minutes),
        minutes_until_reset,
        countdown: minutes_until_reset.map(crate::render::format_countdown),
        reset_in: minutes_until_reset.map(friendly_duration),
        length: friendly_length(window.and_then(UsageWindow::window_minutes)),
        last_known_at: None,
        timing,
    }
}

/// The account plan beside the name: CodexBar's `loginMethod` without a
/// repeated provider name (`Claude Max 20x` → `Max 20x`), capitalised when
/// CodexBar sends it lowercase (`pro` → `Pro`).
fn plan(record: &ProviderRecord, name: &str) -> Option<String> {
    let usage = record.usage.as_ref()?;
    let raw = usage.login_method.as_deref().or_else(|| {
        usage
            .identity
            .as_ref()
            .and_then(|identity| identity.login_method.as_deref())
    })?;
    let cleaned = clean_text(raw)?;
    let plan = cleaned
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix(' '))
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&cleaned);
    Some(if plan.chars().any(char::is_uppercase) {
        plan.to_owned()
    } else {
        capitalize(plan)
    })
}

fn extras(record: &ProviderRecord) -> Extras {
    let usage = record.usage.as_ref();
    let cost = usage
        .and_then(|usage| usage.provider_cost.as_ref())
        .filter(|cost| cost.used.is_some() || cost.limit.is_some() || cost.balance.is_some())
        .map(|cost| CostFacts {
            period: cost.period.as_deref().and_then(clean_text),
            used: cost.used,
            limit: cost.limit,
            balance: cost.balance,
            currency_code: cost.currency_code.as_deref().and_then(clean_text),
            overspent: matches!((cost.used, cost.limit), (Some(used), Some(limit)) if limit > 0.0 && used > limit),
        });
    let credits = record.credits.as_ref().and_then(|credits| {
        Some(CreditFacts {
            remaining: credits.remaining?,
            updated_at: credits
                .updated_at
                .as_deref()
                .and_then(parse_offset_datetime),
        })
    });
    let banked_resets = usage
        .and_then(|usage| usage.codex_reset_credits.as_ref())
        .and_then(|resets| {
            Some(BankedResets {
                available_count: resets.available_count?,
                soonest_expires_at: resets
                    .credits
                    .iter()
                    .filter(|credit| credit.status.as_deref() == Some("available"))
                    .filter_map(|credit| credit.expires_at.as_deref())
                    .filter_map(parse_offset_datetime)
                    .min(),
            })
        });
    let details = usage
        .map(|usage| {
            usage
                .details
                .iter()
                .flat_map(|section| &section.rows)
                .filter_map(|row| {
                    Some(DetailFacts {
                        label: clean_text(row.label.as_deref()?)?,
                        value: clean_text(row.value.as_deref()?)?,
                        secondary_value: row.secondary_value.as_deref().and_then(clean_text),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Extras {
        cost,
        credits,
        banked_resets,
        details,
    }
}

fn numeric_percent(value: Option<f64>) -> Option<i32> {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.floor().clamp(0.0, 100.0) as i32)
}

fn error_raw(error: &Value) -> &Value {
    if let Value::Object(map) = error {
        map.get("message")
            .or_else(|| map.get("error"))
            .or_else(|| map.get("reason"))
            .or_else(|| map.get("description"))
            .unwrap_or(error)
    } else {
        error
    }
}

fn is_email_local(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn is_email_domain(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-')
}

// Character class for a credential-shaped run (base64/base64url/hex/token bodies).
fn is_secret_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '_' | '-' | '=')
}

// Redact `Cookie:`/`Authorization:` header fragments (through end of line),
// case-insensitively, on a word boundary. Runs before control-stripping so the
// end-of-line bound is still meaningful.
fn redact_headers(input: &str) -> String {
    const KEYWORDS: [&[char]; 2] = [
        &['c', 'o', 'o', 'k', 'i', 'e'],
        &[
            'a', 'u', 't', 'h', 'o', 'r', 'i', 'z', 'a', 't', 'i', 'o', 'n',
        ],
    ];
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    'outer: while i < chars.len() {
        for kw in KEYWORDS {
            if i + kw.len() <= chars.len()
                && (i == 0 || !chars[i - 1].is_ascii_alphanumeric())
                && chars[i..i + kw.len()]
                    .iter()
                    .zip(kw.iter())
                    .all(|(c, k)| c.to_ascii_lowercase() == *k)
            {
                let mut j = i + kw.len();
                while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ':' {
                    let mut k = j + 1;
                    while k < chars.len() && chars[k] != '\r' && chars[k] != '\n' {
                        k += 1;
                    }
                    out.push_str("<redacted-header>");
                    i = k;
                    continue 'outer;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

// Replace email addresses (local@domain.tld, tld >= 2 alpha) with a placeholder.
/// Replace every e-mail address in free text.
pub fn redact_emails(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = match_email(&chars, i) {
            out.push_str("<redacted-email>");
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn match_email(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() && is_email_local(chars[i]) {
        i += 1;
    }
    if i == start || i >= chars.len() || chars[i] != '@' {
        return None;
    }
    let domain_start = i + 1;
    let mut end = domain_start;
    while end < chars.len() && is_email_domain(chars[end]) {
        end += 1;
    }
    // Backtrack the greedy domain run until it ends in `.<alpha>{2,}`.
    while end > domain_start + 1 {
        let domain = &chars[domain_start..end];
        if let Some(dot) = domain.iter().rposition(|&c| c == '.') {
            let tld = &domain[dot + 1..];
            if tld.len() >= 2 && tld.iter().all(|c| c.is_alphabetic()) {
                return Some(end);
            }
        }
        end -= 1;
    }
    None
}

// Replace maximal runs of >= 20 credential-shaped chars with a placeholder.
// Covers hex, base64 and bearer/token bodies alike.
fn redact_secret_runs(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if is_secret_char(chars[i]) {
            let start = i;
            while i < chars.len() && is_secret_char(chars[i]) {
                i += 1;
            }
            if i - start >= 20 {
                out.push_str("<redacted-secret>");
            } else {
                out.extend(&chars[start..i]);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

// Redact the current user's home-directory prefix from paths.
fn redact_home(input: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if home.len() >= 2 && home != "/" => input.replace(&home, "<redacted-home>"),
        _ => input.to_string(),
    }
}

// Strip credential/identity material from a provider error message before it
// crosses the CLI/plugin output boundary (logs, pasted diagnostics, the
// `showy-quota-state` document). Every consumer of the metrics renderer is
// protected, not only the state surface.
pub fn sanitize_error_message(value: &Value) -> String {
    let raw = match value {
        Value::Null => String::new(),
        Value::String(message) => message.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    };
    let headers = redact_headers(&raw);
    let without_controls: String = headers.chars().filter(|ch| !ch.is_control()).collect();
    let collapsed = without_controls
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let no_home = redact_home(&collapsed);
    let no_email = redact_emails(&no_home);
    let redacted = redact_secret_runs(&no_email);
    redacted.chars().take(160).collect()
}

pub(crate) fn error_kind(message: &str) -> ErrorKind {
    let lower = message.to_lowercase();
    if lower.contains("auth")
        || lower.contains("login")
        || lower.contains("session")
        || lower.contains("token")
    {
        ErrorKind::Auth
    } else if lower.contains("cookie") {
        ErrorKind::Cookies
    } else if lower.contains("timeout")
        || lower.contains("connect")
        || lower.contains("network")
        || lower.contains("refused")
    {
        ErrorKind::Network
    } else {
        ErrorKind::Unknown
    }
}

fn sort_metrics<T>(rows: &mut [(ProviderMetric, T)], config: &RenderConfig) {
    if !config.providers.is_empty() {
        let order = &config.providers;
        rows.sort_by(|a, b| metric_cmp(&a.0, &b.0, order));
    } else if !config.provider_order.is_empty() {
        let order = &config.provider_order;
        rows.sort_by(|a, b| metric_cmp(&a.0, &b.0, order));
    }
}

fn metric_cmp(a: &ProviderMetric, b: &ProviderMetric, order: &[String]) -> std::cmp::Ordering {
    position(order, &a.provider)
        .cmp(&position(order, &b.provider))
        .then_with(|| a.provider.cmp(&b.provider))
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

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    const NOW: i64 = 4_070_908_800;

    fn config() -> RenderConfig {
        RenderConfig {
            provider_order: Vec::new(),
            reset_description_timezone_offset_minutes: Some(0),
            ..RenderConfig::default()
        }
    }

    #[test]
    fn prepared_extra_indices_survive_hidden_windows_and_promotion() {
        let payload = br#"[{"provider":"codex","usage":{
            "primary":{"usedPercent":10,"windowMinutes":300},
            "extraRateWindows":[
                {"title":"Same","window":{"usedPercent":20,"windowMinutes":300}},
                {"title":"Same","window":{"usedPercent":30,"windowMinutes":10080}},
                {"title":"Same"}
            ]
        }}]"#;
        let config = RenderConfig {
            windows: vec!["secondary".into()],
            ..config()
        };
        let prepared = prepare_records(payload, &config, NOW, DEFAULT_PACE_WIDTH, false).unwrap();
        let provider = &prepared.records[0];
        let extras = &provider.record.usage.as_ref().unwrap().extra_rate_windows;
        assert!(extras[0].window.is_none());
        for (index, extra) in extras.iter().enumerate() {
            assert_eq!(extra.prepared_index, Some(index + 1));
            let facts = provider.extra(extra).unwrap();
            assert_eq!(facts.slot, format!("extra:{}", index + 1));
            assert!(std::ptr::eq(facts, &provider.windows[index + 1]));
        }
        let promoted = &provider.windows[provider.positional[1].unwrap()];
        assert_eq!(promoted.slot, "secondary");
        assert_eq!(promoted.remaining_percent, Some(70));
    }

    #[test]
    fn provider_filtering_preserves_pre_filter_candidate_counts() {
        let payload = br#"[
            {"provider":"claude","usage":{"secondary":{"usedPercent":10,"windowMinutes":10080}}},
            {"provider":"codex","usage":{"primary":{"usedPercent":20,"windowMinutes":300}}},
            {"provider":"cursor","usage":{"secondary":{"usedPercent":30,"windowMinutes":10080}}},
            {"provider":"gemini","error":"network timeout"},
            {"provider":"malformed","usage":{"primary":"invalid"}}
        ]"#;
        let config = RenderConfig {
            providers: vec!["claude".into(), "codex".into()],
            providers_exclude: vec!["codex".into()],
            provider_order: vec!["codex".into()],
            windows: vec!["secondary".into()],
            ..config()
        };
        let prepared = prepare_records(payload, &config, NOW, DEFAULT_PACE_WIDTH, false).unwrap();
        assert_eq!(prepared.total, 4);
        assert_eq!(prepared.candidates, 3);
        assert_eq!(prepared.records.len(), 1);
        assert_eq!(prepared.records[0].record.provider, "claude");
    }

    #[test]
    fn redact_emails_covers_non_ascii_addresses() {
        assert_eq!(
            redact_emails("josé@example.com, user@exämple.com"),
            "<redacted-email>, <redacted-email>"
        );
    }

    #[test]
    fn sanitize_error_message_redacts_secrets_email_and_headers() {
        let raw = Value::String(
            "auth failed for alice@example.test token \
             0123456789abcdef0123456789abcdef01234567; Authorization: Bearer abc"
                .to_string(),
        );
        let out = sanitize_error_message(&raw);
        assert!(!out.contains("alice@example.test"), "email leaked: {out}");
        assert!(
            !out.contains("0123456789abcdef0123456789abcdef01234567"),
            "token leaked: {out}"
        );
        assert!(
            out.contains("<redacted-email>"),
            "no email placeholder: {out}"
        );
        assert!(
            out.contains("<redacted-secret>"),
            "no secret placeholder: {out}"
        );
        assert!(
            out.contains("<redacted-header>"),
            "no header placeholder: {out}"
        );
    }

    #[test]
    fn sanitize_error_message_leaves_ordinary_text() {
        let raw = Value::String("network timeout after 3 retries".to_string());
        assert_eq!(
            sanitize_error_message(&raw),
            "network timeout after 3 retries"
        );
    }

    fn emit(payload: &[u8]) -> String {
        emit_provider_metrics(payload, &config(), NOW, DEFAULT_PACE_WIDTH).expect("metrics json")
    }

    fn emit_value(payload: &[u8]) -> Value {
        serde_json::from_str(&emit(payload)).expect("metrics value")
    }

    #[test]
    fn metrics_floor_fractional_usage_and_clamp_over_limit_usage() {
        let value = emit_value(
            br#"[{"provider":"codex","usage":{"primary":{"usedPercent":42.9,"resetsAt":"2099-01-01T01:00:00Z","windowMinutes":300},"secondary":{"usedPercent":101},"tertiary":null}}]"#,
        );
        assert_eq!(value[0]["windows"]["primary"]["usedPercent"], 42);
        assert_eq!(value[0]["windows"]["primary"]["remainingPercent"], 58);
        assert_eq!(value[0]["windows"]["primary"]["minutesUntilReset"], 60);
        assert_eq!(value[0]["windows"]["secondary"]["remainingPercent"], 0);
        assert!(value[0]["windows"]["tertiary"].is_null());
    }

    #[test]
    fn error_only_records_are_bucketed_by_kind() {
        let value = emit_value(
            br#"[
                {"provider":"authp","error":{"message":"login token expired"}},
                {"provider":"cookiep","error":{"error":"cookie jar missing"}},
                {"provider":"netp","error":{"reason":"connect timeout refused"}},
                {"provider":"unknownp","error":{"description":"quota unavailable"}}
            ]"#,
        );

        let kinds: Vec<_> = value
            .as_array()
            .expect("array")
            .iter()
            .map(|metric| metric["error"]["kind"].as_str().expect("kind"))
            .collect();
        assert_eq!(kinds, vec!["auth", "cookies", "network", "unknown"]);
        assert!(value.as_array().expect("array").iter().all(|metric| {
            metric["windows"] == json!({"primary": null, "secondary": null, "tertiary": null})
                && metric["extraRateWindows"] == json!([])
        }));
    }

    #[test]
    fn error_message_is_sanitized_and_truncated() {
        // Space-separated words exceed the 160-char cap without forming a >=20
        // credential-shaped run (which the redactor would collapse), so this
        // exercises truncation, not redaction.
        let long = format!("  alpha\u{0007}   beta \n gamma {}  ", "word ".repeat(45));
        let payload =
            serde_json::to_vec(&json!([{ "provider": "codex", "error": { "message": long } }]))
                .expect("payload");
        let value = emit_value(&payload);
        let message = value[0]["error"]["message"].as_str().expect("message");

        assert_eq!(message.chars().count(), 160);
        assert!(message.starts_with("alpha beta gamma "));
        assert!(!message.chars().any(char::is_control));
        assert!(!message.contains("  "));
    }

    #[test]
    fn known_and_unknown_extra_windows_are_flattened() {
        let value = emit_value(
            br#"[{"provider":"codex","usage":{"primary":{"usedPercent":1},"extraRateWindows":[{"title":"Known","window":{"usedPercent":12.7,"resetsAt":"2099-01-01T01:00:00Z","windowMinutes":60}},{"title":"Unknown","usageKnown":false,"window":{"usedPercent":99,"resetsAt":"2099-01-01T01:00:00Z","windowMinutes":60}},{"title":"Missing Window"}]}}]"#,
        );

        let extras = &value[0]["extraRateWindows"];
        assert_eq!(extras[0]["remainingPercent"], 88);
        assert_eq!(extras[0]["minutesUntilReset"], 60);
        assert_eq!(extras[0]["severity"], "good");
        for index in [1, 2] {
            assert_eq!(extras[index]["usageKnown"], false);
            assert!(extras[index]["remainingPercent"].is_null());
            assert!(extras[index]["minutesUntilReset"].is_null());
            assert!(extras[index]["severity"].is_null());
        }
    }

    #[test]
    fn error_with_numeric_window_keeps_error_visible() {
        let value = emit_value(
            br#"[
                {"provider":"codex","error":{"message":"login failed"},"usage":{"primary":{"usedPercent":10}}},
                {"provider":"claude","usage":{"primary":{"usedPercent":20}}}
            ]"#,
        );

        assert_eq!(value.as_array().expect("array").len(), 2);
        let codex = value
            .as_array()
            .expect("array")
            .iter()
            .find(|metric| metric["provider"] == "codex")
            .expect("codex metric");
        // The fetch keeps last-known usage beside a fresh error; the metric
        // reports the error (an errored provider draws greyed with no
        // lanes), not the stale windows.
        assert_eq!(codex["error"]["kind"], "auth");
        assert!(codex["windows"]["primary"].is_null());
    }

    #[test]
    fn rejects_non_array_payloads() {
        for payload in [
            br#"{}"#.as_slice(),
            br#""quota""#.as_slice(),
            br#"42"#.as_slice(),
        ] {
            assert!(matches!(
                emit_provider_metrics(payload, &config(), NOW, DEFAULT_PACE_WIDTH),
                Err(RenderError::InvalidPayload)
            ));
        }
    }

    #[test]
    fn ignores_invalid_records_and_keeps_valid_providers() {
        let value = emit_value(
            br#"[
                {"provider":"codex","usage":{"primary":{"usedPercent":42}}},
                {"provider":".","usage":{"primary":{"usedPercent":10}}},
                {"provider":"..","error":"bad"},
                {"provider":"-evil","usage":{"primary":{"usedPercent":13}}},
                {"provider":"malformed","usage":{"primary":"invalid"}}
            ]"#,
        );
        assert_eq!(value.as_array().expect("array").len(), 1);
        assert_eq!(value[0]["provider"], "codex");
    }
}
