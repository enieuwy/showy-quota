//! The `showy-quota-state` document: the cache as layout managers and panes
//! read it, without knowing CodexBar's schema.
//!
//! Every number comes from the same native code the bars use: metrics,
//! window visibility and thresholds from [`crate::metrics`], freshness and
//! the stale horizon from [`crate::cache`]. Reading the cache never fetches.
//! A cache that cannot be read reports `available: false` and nothing else
//! about providers.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;

use crate::cache::{
    age_seconds, cache_paths_from_env, cli_timeout_seconds_from_env, degraded_cli, is_stale,
    parse_refresh_seconds, read_cache_transport_from_env, refresh_seconds_from_env,
    refresh_timeout_seconds_from_env, slice_freshness, stale_after_seconds_from_env,
    system_time_epoch, SliceFreshness,
};
use crate::codexbar::{CacheTransport, ProviderCacheMeta};
use crate::config::RenderConfig;
use crate::metrics::{
    provider_metrics_presented, provider_presentations, FilteredMetrics, ProviderMetric,
    ProviderPresentation,
};
use crate::palette::Severity;
use crate::providers::display_name;
use crate::render::empty_reason;
use crate::sketchybar::SketchybarOptions;
use crate::sketchybar_ring::{
    apply_stale_ages, friendly_length, ring_units_prepared, RingUnit, RingWindow,
};

/// SketchyBar's default `SHOWY_QUOTA_SKETCHYBAR_COMPACT_PROVIDER_COUNT`.
const DEFAULT_COMPACT_PROVIDER_THRESHOLD: i64 = 5;

/// What the state document is built from.
#[derive(Debug, Clone, Default)]
pub struct StateSource {
    /// The unwrapped CodexBar provider array, when the cache was readable.
    pub payload: Option<Vec<u8>>,
    /// Envelope source token: `serve`, `cli` or `unknown`.
    pub source: String,
    pub provider_meta: Vec<ProviderCacheMeta>,
    /// Age of the cache file; `None` when there is no file.
    pub cache_age_seconds: Option<i64>,
}

impl StateSource {
    /// The cache file the environment names, through the shared cache
    /// reader. A missing, unreadable or oversize file yields no payload.
    pub fn from_cache_env(now_epoch: i64) -> Self {
        match read_cache_transport_from_env() {
            Ok((transport, mtime_epoch)) => Self {
                payload: Some(transport.payload),
                provider_meta: transport.provider_meta,
                source: transport.source,
                cache_age_seconds: mtime_epoch.map(|mtime| age_seconds(now_epoch, Some(mtime))),
            },
            Err(_) => Self {
                payload: None,
                source: String::from("unknown"),
                provider_meta: Vec::new(),
                cache_age_seconds: std::fs::metadata(cache_paths_from_env().usage_file)
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .map(|mtime| age_seconds(now_epoch, Some(system_time_epoch(mtime)))),
            },
        }
    }

    /// An explicit payload (`--json`): no file, so no file age.
    pub fn from_transport(transport: CacheTransport) -> Self {
        Self {
            payload: Some(transport.payload),
            source: transport.source,
            provider_meta: transport.provider_meta,
            cache_age_seconds: None,
        }
    }
}

/// The settings the document reports, read once from the environment the
/// shell config loader exported.
#[derive(Debug, Clone)]
pub struct StateSettings {
    pub stale_after_seconds: i64,
    pub refresh_seconds: i64,
    pub cli_timeout_seconds: i64,
    pub refresh_timeout_seconds: i64,
    /// `SHOWY_QUOTA_DEGRADED_CLI`: `1` forces the degraded marker on, any
    /// other non-empty value forces it off, unset derives it.
    pub degraded_cli: Option<String>,
    /// `--stale`: report the whole snapshot stale whatever its age.
    pub force_stale: bool,
    /// `--degraded-cli`: report the degraded marker whatever the sources.
    pub force_degraded_cli: bool,
    pub compact_provider_threshold: i64,
    pub pace_width: i64,
    pub usage_file: PathBuf,
    pub config_file: PathBuf,
    pub config_loaded: bool,
}

impl StateSettings {
    pub fn from_env(pace_width: i64) -> Self {
        let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let config_dir = env("XDG_CONFIG_HOME").map_or_else(
            || PathBuf::from(env("HOME").unwrap_or_default()).join(".config"),
            PathBuf::from,
        );
        Self {
            stale_after_seconds: stale_after_seconds_from_env(),
            refresh_seconds: refresh_seconds_from_env(),
            cli_timeout_seconds: cli_timeout_seconds_from_env(),
            refresh_timeout_seconds: refresh_timeout_seconds_from_env(),
            degraded_cli: std::env::var("SHOWY_QUOTA_DEGRADED_CLI").ok(),
            force_stale: false,
            force_degraded_cli: false,
            compact_provider_threshold: env("SHOWY_QUOTA_SKETCHYBAR_COMPACT_PROVIDER_COUNT")
                .and_then(|value| parse_refresh_seconds(&value))
                .unwrap_or(DEFAULT_COMPACT_PROVIDER_THRESHOLD),
            pace_width,
            usage_file: cache_paths_from_env().usage_file,
            config_file: config_dir.join("showy-quota").join("config.env"),
            config_loaded: std::env::var("SHOWY_QUOTA_CONFIG_LOADED").as_deref() == Ok("1"),
        }
    }
}

#[derive(Serialize)]
struct StateDocument<'a> {
    #[serde(rename = "schemaVersion")]
    schema_version: u8,
    available: bool,
    stale: bool,
    cache: CacheSummary<'a>,
    #[serde(rename = "cacheAgeSeconds")]
    cache_age_seconds: Option<i64>,
    #[serde(rename = "staleAfterSeconds")]
    stale_after_seconds: i64,
    /// Providers with usage rows; errors stay in `providerMetrics` only.
    providers: Vec<&'a str>,
    #[serde(rename = "providerMetrics")]
    provider_metrics: &'a [ProviderMetric],
    #[serde(rename = "providerCount")]
    provider_count: usize,
    #[serde(rename = "providerFreshness")]
    provider_freshness: &'a BTreeMap<String, SliceFreshness>,
    #[serde(rename = "emptyReason")]
    empty_reason: Option<&'static str>,
    sketchybar: SketchybarSummary,
    presentation: Presentation<'a>,
}

#[derive(Serialize)]
struct CacheSummary<'a> {
    source: &'a str,
    degraded: bool,
}

#[derive(Serialize)]
struct SketchybarSummary {
    #[serde(rename = "itemPrefix")]
    item_prefix: &'static str,
    bracket: &'static str,
    #[serde(rename = "compactProviderThreshold")]
    compact_provider_threshold: i64,
    #[serde(rename = "compactRecommended")]
    compact_recommended: bool,
}

#[derive(Serialize)]
struct Presentation<'a> {
    now: i64,
    #[serde(rename = "usageFile")]
    usage_file: String,
    #[serde(rename = "configFile")]
    config_file: String,
    #[serde(rename = "configLoaded")]
    config_loaded: bool,
    #[serde(rename = "refreshTimeoutSeconds")]
    refresh_timeout_seconds: i64,
    #[serde(rename = "staleAfterSeconds")]
    stale_after_seconds: i64,
    #[serde(rename = "refreshSeconds")]
    refresh_seconds: i64,
    #[serde(rename = "cliTimeoutSeconds")]
    cli_timeout_seconds: i64,
    #[serde(rename = "goodMinRemaining")]
    good_min_remaining: i32,
    #[serde(rename = "warnMinRemaining")]
    warn_min_remaining: i32,
    #[serde(rename = "timeWarnMinutes")]
    time_warn_minutes: i64,
    providers: &'a [ProviderPresentation],
    /// SketchyBar's ring strip as data: one unit per ring, in pill order.
    rings: Vec<PresentedRing>,
}

/// One ring unit of [`ring_units`]: what a ring tile draws. Every value is
/// the ring strip's own, so a pane shows the same ring/bars split, pace
/// marks, pool units, labels and staleness as SketchyBar.
#[derive(Serialize)]
struct PresentedRing {
    /// `provider`, an Antigravity pool (`antigravity.g`) or another
    /// provider's model pool (`cursor.p0`).
    unit: String,
    provider: String,
    /// The provider's display name.
    name: String,
    /// SketchyBar's popup title (`Antigravity · G = Gemini pool`).
    title: String,
    /// The pool letter SketchyBar badges on the ring; none when [`Self::logo`]
    /// names a logo of the unit's own.
    pool: Option<String>,
    #[serde(rename = "poolName")]
    pool_name: Option<String>,
    /// The unit's logo file, the one SketchyBar draws on its ring: CodexBar's
    /// `ProviderIcon-<id>.svg` for the provider, or for the `@id` a
    /// `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` entry names.
    logo: Option<String>,
    /// The longest window. An errored unit's ring is its last-known
    /// remaining percent, or unknown.
    ring: PresentedRingWindow,
    /// Shorter windows (breakdown parts first when as long as the ring),
    /// shortest first; at most two.
    bars: Vec<PresentedRingWindow>,
    /// The strip label, glyphs included.
    label: String,
    /// The label without its stale or severity glyph.
    countdown: String,
    #[serde(rename = "countdownMinutes")]
    countdown_minutes: Option<i64>,
    /// The window the countdown counts to.
    #[serde(rename = "countdownTitle")]
    countdown_title: String,
    /// The countdown is inside the urgent window (SketchyBar's red label).
    urgent: bool,
    note: String,
    stale: bool,
    /// Only this provider's slice is stale, not the whole cache.
    #[serde(rename = "staleMark")]
    stale_mark: bool,
    #[serde(rename = "staleNote")]
    stale_note: Option<String>,
    error: Option<PresentedRingError>,
    incident: Option<PresentedIncident>,
    banked: Option<PresentedBanked>,
}

#[derive(Serialize)]
struct PresentedRingWindow {
    title: String,
    #[serde(rename = "windowMinutes")]
    window_minutes: Option<i64>,
    /// `30d`, `5h`, or `?`.
    length: String,
    /// `null` when CodexBar does not know the usage.
    #[serde(rename = "remainingPercent")]
    remaining_percent: Option<i64>,
    /// The band of the percent left; `null` when it is unknown.
    severity: Option<Severity>,
    /// Fraction of the window's time still to run (the pace mark), `null`
    /// when the ring strip draws no pace: stale data, breakdown parts,
    /// unknown usage, blocked windows, or no usable reset.
    #[serde(rename = "paceFraction")]
    pace_fraction: Option<f64>,
    /// The popup's resets-in cell (`2h 40m`, `idle`, `?`).
    #[serde(rename = "resetText")]
    reset_text: String,
    #[serde(rename = "minutesUntilReset")]
    minutes_until_reset: Option<i64>,
    /// A part of the ring's own window (Cursor's Cursor / Third Party).
    breakdown: bool,
    unknown: bool,
    /// Unusable because the ring or a longer bar is empty.
    blocked: bool,
    /// A window CodexBar no longer sends, kept by the fetcher: the epoch
    /// second it was last measured. Draw it stale (grey, no pace).
    #[serde(rename = "lastKnownAt")]
    last_known_at: Option<i64>,
}

#[derive(Serialize)]
struct PresentedRingError {
    /// `auth`, `net`, or the configured error glyph.
    kind: String,
    message: String,
    #[serde(rename = "lastRemaining")]
    last_remaining: Option<i64>,
    #[serde(rename = "lastAt")]
    last_at: Option<String>,
}

#[derive(Serialize)]
struct PresentedIncident {
    indicator: String,
    description: String,
    url: String,
}

#[derive(Serialize)]
struct PresentedBanked {
    count: i64,
    note: String,
}

fn presented_ring_window(window: &RingWindow, known: bool) -> PresentedRingWindow {
    let known = known && !window.unknown;
    PresentedRingWindow {
        title: window.title.clone(),
        window_minutes: window.minutes,
        length: friendly_length(window.minutes),
        remaining_percent: known.then_some(window.remaining),
        severity: known.then_some(window.severity),
        pace_fraction: window
            .expected
            .map(|expected| expected.clamp(0, 100) as f64 / 100.0),
        reset_text: window.reset_text.clone(),
        minutes_until_reset: window.minutes_until_reset,
        breakdown: window.breakdown,
        unknown: window.unknown,
        blocked: window.blocked,
        last_known_at: window.last_known_at,
    }
}

fn presented_ring(unit: RingUnit, config: &RenderConfig) -> PresentedRing {
    // An errored unit's ring is its last-known arc, when the cache kept one.
    let ring_known = unit
        .error
        .as_ref()
        .is_none_or(|error| error.last_remaining.is_some());
    let logo = config.provider_logo(unit.logo.as_deref().unwrap_or(&unit.provider));
    PresentedRing {
        name: display_name(&unit.provider),
        ring: presented_ring_window(&unit.ring, ring_known),
        bars: unit
            .bars
            .iter()
            .map(|bar| presented_ring_window(bar, true))
            .collect(),
        urgent: unit.error.is_none()
            && unit
                .label_minutes
                .is_some_and(|minutes| minutes < unit.time_warn_minutes),
        unit: unit.unit,
        provider: unit.provider,
        title: unit.title,
        pool: unit.pool.map(String::from),
        pool_name: unit.pool_name,
        logo,
        label: unit.label,
        countdown: unit.countdown,
        countdown_minutes: unit.label_minutes,
        countdown_title: unit.shortest_title,
        note: unit.note,
        stale: unit.stale,
        stale_mark: unit.stale_mark,
        stale_note: unit.stale_note,
        error: unit.error.map(|error| PresentedRingError {
            kind: error.kind_label,
            message: error.message,
            last_remaining: error.last_remaining,
            last_at: error.last_at,
        }),
        incident: unit.incident.map(|incident| PresentedIncident {
            indicator: incident.indicator,
            description: incident.description,
            url: incident.url,
        }),
        banked: unit.banked.map(|banked| PresentedBanked {
            count: banked.count,
            note: banked.note,
        }),
    }
}

/// The ring strip's units for the same payload, freshness and stale ages
/// the SketchyBar ring frame uses. An unreadable payload has no rings.
fn presented_rings(
    source: &StateSource,
    filtered: &FilteredMetrics,
    config: &RenderConfig,
    settings: &StateSettings,
    whole_stale: bool,
    provider_freshness: &BTreeMap<String, SliceFreshness>,
    now_epoch: i64,
) -> Vec<PresentedRing> {
    let stale_providers: Vec<String> = provider_freshness
        .iter()
        .filter(|(_, freshness)| freshness.stale)
        .map(|(provider, _)| provider.clone())
        .collect();
    let provider_ages: Vec<(String, i64)> = provider_freshness
        .iter()
        .filter_map(|(provider, freshness)| Some((provider.clone(), freshness.age_seconds?)))
        .collect();
    let options = SketchybarOptions {
        stale: whole_stale,
        // Degradation belongs to the strip marker, not individual rings.
        degraded_cli: false,
        bar_width: settings.pace_width,
        stale_providers: &stale_providers,
    };
    let tz = config.reset_description_timezone_offset_minutes;
    let mut units = ring_units_prepared(&filtered.records, config, now_epoch, options);
    apply_stale_ages(
        &mut units,
        source.cache_age_seconds,
        &provider_ages,
        now_epoch,
        tz,
    );
    units
        .into_iter()
        .map(|unit| presented_ring(unit, config))
        .collect()
}

/// The state document as one line of JSON.
pub fn emit_state(
    source: &StateSource,
    config: &RenderConfig,
    settings: &StateSettings,
    now_epoch: i64,
) -> String {
    let filtered = source.payload.as_deref().and_then(|payload| {
        provider_metrics_presented(payload, config, now_epoch, settings.pace_width).ok()
    });
    let available = filtered.is_some();
    let filtered = filtered.unwrap_or_else(|| FilteredMetrics {
        metrics: Vec::new(),
        metric_records: Vec::new(),
        records: Vec::new(),
        visible_providers: Vec::new(),
        total: 0,
        candidates: 0,
    });

    let stale_after = settings.stale_after_seconds;
    // `--stale` forces the snapshot stale, as for every other surface.
    let whole_stale = settings.force_stale || is_stale(source.cache_age_seconds, stale_after);
    // The published map keeps each slice's own age, exactly like the cache
    // reader: a recent slice in an old file is not a stale slice.
    let provider_freshness: BTreeMap<String, SliceFreshness> = filtered
        .metrics
        .iter()
        .map(|metric| {
            let provider = metric.provider.as_str();
            (
                provider.to_owned(),
                slice_freshness(
                    &source.source,
                    source
                        .provider_meta
                        .iter()
                        .find(|meta| meta.provider == provider),
                    source.cache_age_seconds,
                    now_epoch,
                    stale_after,
                ),
            )
        })
        .collect();
    // A pane draws a wholly stale snapshot (old file, or `--stale`) stale
    // everywhere, as the bars grey every provider.
    let presented = provider_presentations(
        &filtered,
        |provider| {
            let mut freshness = provider_freshness
                .get(provider)
                .cloned()
                .expect("every metric row has freshness");
            freshness.stale |= whole_stale;
            freshness
        },
        |provider| config.provider_logo(provider),
    );

    // The envelope source is only the starting point: a `cli` publish whose
    // slices were all filtered out shows no CLI-sourced row, and a serve
    // publish can carry a CLI-sourced slice forward.
    // `--degraded-cli` forces the marker on, as for every other surface.
    let degraded = settings.force_degraded_cli
        || degraded_cli(settings.degraded_cli.as_deref(), || {
            (source.source == "cli" && !filtered.metrics.is_empty())
                || provider_freshness
                    .values()
                    .any(|freshness| freshness.source == "cli")
        });
    let providers: Vec<&str> = filtered
        .metrics
        .iter()
        .filter(|metric| metric.error.is_none())
        .map(|metric| metric.provider.as_str())
        .collect();
    let empty = if !available {
        Some("unavailable")
    } else if filtered.metrics.is_empty() {
        Some(empty_reason(filtered.total, filtered.candidates, config).token())
    } else {
        None
    };
    let provider_count = providers.len();
    let rings = if available {
        presented_rings(
            source,
            &filtered,
            config,
            settings,
            whole_stale,
            &provider_freshness,
            now_epoch,
        )
    } else {
        Vec::new()
    };
    let threshold = settings.compact_provider_threshold;
    let document = StateDocument {
        schema_version: 1,
        available,
        stale: whole_stale,
        cache: CacheSummary {
            source: &source.source,
            degraded,
        },
        cache_age_seconds: source.cache_age_seconds,
        stale_after_seconds: stale_after,
        providers,
        provider_metrics: &filtered.metrics,
        provider_count,
        provider_freshness: &provider_freshness,
        empty_reason: empty,
        sketchybar: SketchybarSummary {
            item_prefix: "showy_quota",
            bracket: "showy_quota_bracket",
            compact_provider_threshold: threshold,
            compact_recommended: i64::try_from(provider_count).unwrap_or(i64::MAX) >= threshold,
        },
        presentation: Presentation {
            now: now_epoch,
            usage_file: settings.usage_file.to_string_lossy().into_owned(),
            config_file: settings.config_file.to_string_lossy().into_owned(),
            config_loaded: settings.config_loaded,
            refresh_timeout_seconds: settings.refresh_timeout_seconds,
            stale_after_seconds: stale_after,
            refresh_seconds: settings.refresh_seconds,
            cli_timeout_seconds: settings.cli_timeout_seconds,
            good_min_remaining: config.good_min_remaining,
            warn_min_remaining: config.warn_min_remaining,
            time_warn_minutes: config.time_warn_minutes,
            providers: &presented,
            rings,
        },
    };
    serde_json::to_string(&document).expect("state document serializes")
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::config::ThresholdOverride;
    use crate::sketchybar_ring::ring_units;

    /// 2099-01-01T00:00:00Z.
    const NOW: i64 = 4_070_908_800;

    fn config() -> RenderConfig {
        RenderConfig {
            provider_order: Vec::new(),
            reset_description_timezone_offset_minutes: Some(0),
            ..RenderConfig::default()
        }
    }

    fn settings() -> StateSettings {
        StateSettings {
            stale_after_seconds: 260,
            refresh_seconds: 120,
            cli_timeout_seconds: 20,
            refresh_timeout_seconds: 150,
            degraded_cli: None,
            force_stale: false,
            force_degraded_cli: false,
            compact_provider_threshold: 5,
            pace_width: 80,
            usage_file: PathBuf::from("/cache/usage.json"),
            config_file: PathBuf::from("/config/showy-quota/config.env"),
            config_loaded: true,
        }
    }

    fn source(payload: Value) -> StateSource {
        StateSource {
            payload: Some(serde_json::to_vec(&payload).expect("payload")),
            source: String::from("serve"),
            provider_meta: Vec::new(),
            cache_age_seconds: Some(5),
        }
    }

    fn state(source: &StateSource, config: &RenderConfig, settings: &StateSettings) -> Value {
        serde_json::from_str(&emit_state(source, config, settings, NOW)).expect("state json")
    }

    fn presented<'a>(state: &'a Value, id: &str) -> &'a Value {
        state["presentation"]["providers"]
            .as_array()
            .expect("presentation providers")
            .iter()
            .find(|provider| provider["id"] == id)
            .unwrap_or_else(|| panic!("no presentation for {id}"))
    }

    fn cursor_payload() -> Value {
        json!([
            {
                "provider": "cursor",
                "rateWindowLabels": {"primary": "Total", "secondary": "Auto"},
                "usage": {
                    "primary": {"usedPercent": 40, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                    "secondary": {"usedPercent": 20, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                    "extraRateWindows": [
                        {"id": "grok-bot", "title": "Grok Bot",
                         "window": {"usedPercent": 90, "resetsAt": "2099-01-01T00:20:00Z", "windowMinutes": 300}},
                        {"title": "Mystery", "usageKnown": false, "window": {"usedPercent": 100}}
                    ],
                    "loginMethod": "pro"
                }
            },
            {"provider": "nebula", "usage": {"primary": {"usedPercent": 5, "windowMinutes": 10080}}}
        ])
    }

    #[test]
    fn provider_windows_publish_native_reset_and_length_text() {
        let state = state(
            &source(json!([{"provider": "codex", "usage": {
                "primary": {"usedPercent": 20, "resetsAt": "2099-01-01T02:05:00Z", "windowMinutes": 300},
                "secondary": {"usedPercent": 40, "resetsAt": "unparseable", "windowMinutes": 90},
                "tertiary": {"usedPercent": 0}
            }}])),
            &config(),
            &settings(),
        );
        let windows = &presented(&state, "codex")["windows"];
        assert_eq!(windows[0]["countdown"], "2:05");
        assert_eq!(windows[0]["resetIn"], "2h 05m");
        assert_eq!(windows[0]["length"], "5h");
        assert!(windows[1]["countdown"].is_null());
        assert!(windows[1]["resetIn"].is_null());
        assert_eq!(windows[1]["length"], "90m");
        assert!(windows[2]["countdown"].is_null());
        assert!(windows[2]["resetIn"].is_null());
        assert_eq!(windows[2]["length"], "?");
    }

    #[test]
    fn prepared_records_keep_duplicate_provider_rows_distinct() {
        let state = state(
            &source(json!([
                {"provider": "codex", "usage": {"primary": {"usedPercent": 20}}},
                {"provider": "bad provider", "usage": {"primary": {"usedPercent": 1}}},
                {"provider": "codex", "usage": {"primary": {"usedPercent": 70}}}
            ])),
            &config(),
            &settings(),
        );
        let providers = state["presentation"]["providers"].as_array().unwrap();
        let used: Vec<_> = providers
            .iter()
            .map(|provider| provider["windows"][0]["usedPercent"].clone())
            .collect();
        assert_eq!(used, vec![json!(20), json!(70)]);
        assert_eq!(rings(&state).len(), 2);
    }

    #[test]
    fn cursor_keeps_labels_grok_bot_extra_and_unknown_extra() {
        let state = state(&source(cursor_payload()), &config(), &settings());
        assert_eq!(state["schemaVersion"], 1);
        assert_eq!(state["available"], true);
        assert_eq!(state["providers"], json!(["cursor", "nebula"]));

        let cursor = presented(&state, "cursor");
        assert_eq!(cursor["name"], "Cursor");
        assert_eq!(cursor["tag"], "CR");
        assert_eq!(cursor["plan"], "Pro");
        assert_eq!(cursor["state"], "fresh");
        let windows = cursor["windows"].as_array().expect("windows");
        let slots: Vec<_> = windows.iter().map(|w| w["slot"].clone()).collect();
        let labels: Vec<_> = windows.iter().map(|w| w["label"].clone()).collect();
        assert_eq!(slots, vec!["primary", "secondary", "extra:1", "extra:2"]);
        assert_eq!(labels, vec!["Total", "Auto", "Grok Bot", "Mystery"]);

        let grok = &windows[2];
        assert_eq!(grok["usedPercent"], 90);
        assert_eq!(grok["remainingPercent"], 10);
        assert_eq!(grok["severity"], "bad");
        assert_eq!(grok["minutesUntilReset"], 20);
        assert_eq!(grok["urgent"], true);
        assert_eq!(grok["expired"], false);

        let mystery = &windows[3];
        assert_eq!(mystery["usageKnown"], false);
        assert_eq!(mystery["idle"], false);
        assert!(mystery["usedPercent"].is_null());
        assert!(mystery["remainingPercent"].is_null());
        assert!(mystery["severity"].is_null());
        assert!(mystery["timeLeftFraction"].is_null());

        let total = &windows[0];
        assert_eq!(total["resetsAtEpoch"], NOW + 15 * 86_400);
        let fraction = total["timeLeftFraction"].as_f64().expect("fraction");
        assert!(
            (0.4..=0.6).contains(&fraction),
            "half the month left: {fraction}"
        );
        assert_eq!(total["urgent"], false);

        assert_eq!(cursor["worstWindow"], "extra:1");
        assert_eq!(cursor["quotaRank"], 1);

        // An unknown provider gets a title-case name and the sigil fallback.
        let nebula = presented(&state, "nebula");
        assert_eq!(nebula["name"], "Nebula");
        assert_eq!(nebula["tag"], "NE");
        assert_eq!(nebula["windows"][0]["label"], "Weekly");
        assert_eq!(nebula["worstWindow"], "primary");
        assert_eq!(nebula["quotaRank"], 2);

        // Metrics carry the same labels additively.
        let metric = &state["providerMetrics"][0];
        assert_eq!(metric["provider"], "cursor");
        assert_eq!(metric["windows"]["primary"]["label"], "Total");
        assert_eq!(metric["extraRateWindows"][0]["label"], "Grok Bot");
        assert_eq!(metric["extraRateWindows"][1]["usageKnown"], false);
    }

    #[test]
    fn a_kept_extra_window_is_marked_and_never_the_live_worst_window() {
        // Grok Bot (10 % left) is the worst window while CodexBar sends it;
        // kept after CodexBar stopped sending it, Auto (80 % left) is.
        let mut payload = cursor_payload();
        payload[0]["usage"]["extraRateWindows"][0]["showyQuotaLastKnownAt"] = json!(NOW - 600);
        let state = state(&source(payload), &config(), &settings());
        let cursor = presented(&state, "cursor");
        let grok = &cursor["windows"][2];
        assert_eq!(grok["lastKnownAt"], NOW - 600);
        assert_eq!(grok["remainingPercent"], 10, "last-known value");
        assert!(grok["timeLeftFraction"].is_null(), "no pace on old data");
        assert_eq!(cursor["worstWindow"], "primary");
        assert!(cursor["windows"][0]["lastKnownAt"].is_null());
    }

    #[test]
    fn per_window_thresholds_decide_severity() {
        let mut config = config();
        config.window_thresholds.insert(
            String::from("cursor.secondary"),
            ThresholdOverride {
                good: Some(90),
                warn: Some(85),
                time: None,
            },
        );
        let state = state(&source(cursor_payload()), &config, &settings());
        let windows = &presented(&state, "cursor")["windows"];
        assert_eq!(windows[0]["severity"], "good");
        assert_eq!(windows[1]["severity"], "bad");
        assert_eq!(
            windows[1]["policy"],
            json!({"good": 90, "warn": 85, "time": 30})
        );
        assert_eq!(
            state["providerMetrics"][0]["windows"]["secondary"]["severity"],
            "bad"
        );
    }

    #[test]
    fn provider_and_window_filters_bound_presentation_to_metric_rows() {
        let mut config = config();
        config.providers_exclude = vec![String::from("nebula")];
        config.windows = vec![String::from("primary")];
        let state = state(&source(cursor_payload()), &config, &settings());
        let ids: Vec<_> = state["presentation"]["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .map(|provider| provider["id"].clone())
            .collect();
        let metric_ids: Vec<_> = state["providerMetrics"]
            .as_array()
            .expect("metrics")
            .iter()
            .map(|metric| metric["provider"].clone())
            .collect();
        assert_eq!(ids, vec!["cursor"]);
        assert_eq!(ids, metric_ids);
        let slots: Vec<_> = presented(&state, "cursor")["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .map(|w| w["slot"].clone())
            .collect();
        assert_eq!(slots, vec!["primary", "extra:1", "extra:2"]);
    }

    #[test]
    fn stale_slice_and_error_keep_last_good_windows() {
        let mut source = source(json!([
            {"provider": "codex", "usage": {"primary": {"usedPercent": 60, "windowMinutes": 300}}},
            {"provider": "claude",
             "error": {"message": "login failed token abcdefghijklmnopqrstuvwxyz0123456789 for alice@example.test"},
             "usage": {"primary": {"usedPercent": 30, "windowMinutes": 300}}}
        ]));
        source.provider_meta = vec![
            ProviderCacheMeta {
                provider: String::from("codex"),
                source: String::from("serve"),
                updated_at: Some(NOW - 10_000),
            },
            ProviderCacheMeta {
                provider: String::from("claude"),
                source: String::from("serve"),
                updated_at: Some(NOW - 10),
            },
        ];
        let state = state(&source, &config(), &settings());
        assert_eq!(state["stale"], false);
        assert_eq!(state["providers"], json!(["codex"]));
        assert_eq!(state["providerCount"], 1);
        assert_eq!(state["providerFreshness"]["codex"]["stale"], true);
        assert_eq!(state["providerFreshness"]["codex"]["ageSeconds"], 10_000);
        assert_eq!(state["providerFreshness"]["claude"]["stale"], false);

        let codex = presented(&state, "codex");
        assert_eq!(codex["state"], "stale");
        assert_eq!(codex["ageSeconds"], 10_000);
        assert!(codex["quotaRank"].is_null(), "stale data is not ranked");

        let claude = presented(&state, "claude");
        assert_eq!(claude["state"], "error");
        let reason = claude["reason"].as_str().expect("reason");
        assert!(!reason.contains("alice@example.test"), "{reason}");
        assert!(
            !reason.contains("abcdefghijklmnopqrstuvwxyz0123456789"),
            "{reason}"
        );
        assert_eq!(claude["error"]["kind"], "auth");
        assert_eq!(claude["windows"][0]["usedPercent"], 30);
        assert!(claude["quotaRank"].is_null());

        // The metric row keeps its error semantics: no windows.
        let metric = state["providerMetrics"]
            .as_array()
            .expect("metrics")
            .iter()
            .find(|metric| metric["provider"] == "claude")
            .expect("claude metric");
        assert!(metric["windows"]["primary"].is_null());
        assert_eq!(metric["error"]["message"], claude["reason"]);
    }

    #[test]
    fn cost_overspend_banked_resets_credits_details_and_status() {
        let state = state(
            &source(json!([{
                "provider": "claude",
                "status": {"indicator": "minor", "description": "Partial outage", "url": "https://status.example"},
                "credits": {"remaining": 12.5, "updatedAt": "2099-01-01T00:00:00Z"},
                "usage": {
                    "primary": {"usedPercent": 10},
                    "providerCost": {"used": 120, "limit": 100, "currencyCode": "USD", "period": "Monthly"},
                    "codexResetCredits": {"availableCount": 2, "credits": [
                        {"expires_at": "2099-02-01T00:00:00Z", "status": "available"},
                        {"expires_at": "2099-01-15T00:00:00Z", "status": "available"},
                        {"expires_at": "2099-01-02T00:00:00Z", "status": "used"}
                    ]},
                    "details": [{"rows": [
                        {"label": "Limit Reset Credits", "value": "2 available", "secondaryValue": "Expires Oct 23"}
                    ]}],
                    "loginMethod": "Claude Max 20x"
                }
            }])),
            &config(),
            &settings(),
        );
        let claude = presented(&state, "claude");
        assert_eq!(claude["plan"], "Max 20x");
        let extras = &claude["extras"];
        assert_eq!(
            extras["cost"],
            json!({"period": "Monthly", "used": 120.0, "limit": 100.0, "balance": null,
                   "currencyCode": "USD", "overspent": true})
        );
        assert_eq!(
            extras["bankedResets"],
            json!({"availableCount": 2, "soonestExpiresAt": NOW + 14 * 86_400})
        );
        assert_eq!(
            ring(&state, "claude")["banked"],
            json!({"count": 2, "note": "2 free resets banked · next expires in 14d 0h (15 Jan)"})
        );
        assert_eq!(
            extras["credits"],
            json!({"remaining": 12.5, "updatedAt": NOW})
        );
        assert_eq!(
            extras["details"],
            json!([{"label": "Limit Reset Credits", "value": "2 available", "secondaryValue": "Expires Oct 23"}])
        );
        assert_eq!(
            claude["status"],
            json!({"indicator": "minor", "url": "https://status.example", "description": "Partial outage"})
        );
        assert_eq!(
            state["providerMetrics"][0]["status"]["description"],
            "Partial outage"
        );
    }

    #[test]
    fn idle_window_stays_unmeasured_and_expired_window_is_not_worst() {
        let state = state(
            &source(json!([{
                "provider": "codex",
                "usage": {
                    "primary": {"usedPercent": null, "resetsAt": "2099-01-01T05:00:00Z", "windowMinutes": 300},
                    "secondary": {"usedPercent": 50, "resetsAt": "2098-12-31T00:00:00Z", "windowMinutes": 10080}
                }
            }])),
            &config(),
            &settings(),
        );
        let codex = presented(&state, "codex");
        let idle = &codex["windows"][0];
        assert_eq!(idle["idle"], true);
        assert_eq!(idle["usageKnown"], false);
        assert!(idle["usedPercent"].is_null());
        assert!(idle["remainingPercent"].is_null());
        assert!(idle["severity"].is_null());
        assert_eq!(idle["minutesUntilReset"], 300);
        let expired = &codex["windows"][1];
        assert_eq!(expired["expired"], true);
        assert_eq!(expired["urgent"], false);
        assert_eq!(expired["minutesUntilReset"], 0);
        assert!(codex["worstWindow"].is_null());
        assert!(codex["quotaRank"].is_null());
    }

    #[test]
    fn unreadable_cache_reports_unavailable_without_providers() {
        let source = StateSource {
            payload: None,
            source: String::from("unknown"),
            provider_meta: Vec::new(),
            cache_age_seconds: None,
        };
        let state = state(&source, &config(), &settings());
        assert_eq!(state["available"], false);
        assert_eq!(state["stale"], false);
        assert_eq!(state["emptyReason"], "unavailable");
        assert!(state["cacheAgeSeconds"].is_null());
        assert_eq!(state["providerMetrics"], json!([]));
        assert_eq!(state["providerFreshness"], json!({}));
        assert_eq!(state["presentation"]["providers"], json!([]));
        assert_eq!(state["presentation"]["usageFile"], "/cache/usage.json");
        assert_eq!(state["presentation"]["refreshTimeoutSeconds"], 150);
        assert_eq!(state["sketchybar"]["compactRecommended"], false);
    }

    #[test]
    fn degraded_marker_and_empty_reasons_follow_the_shell_contract() {
        let mut cli =
            source(json!([{"provider": "codex", "usage": {"primary": {"usedPercent": 1}}}]));
        cli.source = String::from("cli");
        assert_eq!(
            state(&cli, &config(), &settings())["cache"]["degraded"],
            true
        );
        let mut forced_off = settings();
        forced_off.degraded_cli = Some(String::from("0"));
        assert_eq!(
            state(&cli, &config(), &forced_off)["cache"]["degraded"],
            false
        );

        let mut filtered = config();
        filtered.providers = vec![String::from("claude")];
        let state_filtered = state(&cli, &filtered, &settings());
        assert_eq!(state_filtered["emptyReason"], "filtered");
        assert_eq!(state_filtered["cache"]["degraded"], false);

        let empty = state(&source(json!([])), &config(), &settings());
        assert_eq!(empty["emptyReason"], "no-providers");
        assert_eq!(empty["available"], true);

        let mut old =
            source(json!([{"provider": "codex", "usage": {"primary": {"usedPercent": 1}}}]));
        old.cache_age_seconds = Some(1_000);
        let stale = state(&old, &config(), &settings());
        assert_eq!(stale["stale"], true);
        assert_eq!(presented(&stale, "codex")["state"], "stale");

        // An old file whose slice was measured recently: the map reports the
        // slice's own age, while the snapshot and its pane rows are stale.
        let mut recent = old.clone();
        recent.provider_meta = vec![ProviderCacheMeta {
            provider: String::from("codex"),
            source: String::from("serve"),
            updated_at: Some(NOW - 10),
        }];
        let mixed = state(&recent, &config(), &settings());
        assert_eq!(mixed["stale"], true);
        assert_eq!(mixed["providerFreshness"]["codex"]["stale"], false);
        assert_eq!(mixed["providerFreshness"]["codex"]["ageSeconds"], 10);
        assert_eq!(presented(&mixed, "codex")["state"], "stale");
        assert_eq!(presented(&mixed, "codex")["stale"], true);
        assert!(presented(&mixed, "codex")["quotaRank"].is_null());
    }

    #[test]
    fn wholly_malformed_cache_is_unavailable_not_empty() {
        for payload in [
            json!([{"provider": "gemini", "usage": 3}]),
            json!([null]),
            json!([{"provider": "../x", "usage": {"primary": {"usedPercent": 1}}}]),
            json!([{"provider": "codex", "usage": {"primary": {"usedPercent": "9"}}}]),
        ] {
            let state = state(&source(payload.clone()), &config(), &settings());
            assert_eq!(state["available"], false, "{payload}");
            assert_eq!(state["emptyReason"], "unavailable", "{payload}");
            assert_eq!(state["providerMetrics"], json!([]), "{payload}");
            assert_eq!(state["presentation"]["providers"], json!([]), "{payload}");
        }
    }

    #[test]
    fn valid_empty_cache_stays_available() {
        let state = state(&source(json!([])), &config(), &settings());
        assert_eq!(state["available"], true);
        assert_eq!(state["emptyReason"], "no-providers");
    }

    #[test]
    fn malformed_sibling_beside_a_usable_record_keeps_the_cache() {
        let state = state(
            &source(json!([
                null,
                {"provider": "gemini", "usage": 3},
                {"provider": "codex", "usage": {"primary": {"usedPercent": 40}}}
            ])),
            &config(),
            &settings(),
        );
        assert_eq!(state["available"], true);
        assert_eq!(state["providers"], json!(["codex"]));
        let ids: Vec<_> = state["presentation"]["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .map(|provider| provider["id"].clone())
            .collect();
        assert_eq!(ids, vec!["codex"]);
    }

    #[test]
    fn forced_stale_and_degraded_flags_override_a_fresh_serve_cache() {
        let fresh = source(json!([
            {"provider": "codex", "usage": {"primary": {"usedPercent": 40}}}
        ]));
        let plain = state(&fresh, &config(), &settings());
        assert_eq!(plain["stale"], false);
        assert_eq!(plain["cache"]["degraded"], false);
        assert_eq!(presented(&plain, "codex")["quotaRank"], 1);

        let mut forced = settings();
        forced.force_stale = true;
        forced.force_degraded_cli = true;
        // The flag wins over an explicit environment opt-out, as in the bars.
        forced.degraded_cli = Some(String::from("0"));
        let state = state(&fresh, &config(), &forced);
        assert_eq!(state["stale"], true);
        assert_eq!(state["cache"]["degraded"], true);
        // The published map keeps the slice's own age: `--stale` is not a fact
        // about the slice.
        assert_eq!(state["providerFreshness"]["codex"]["stale"], false);
        assert_eq!(state["providerFreshness"]["codex"]["ageSeconds"], 5);
        let codex = presented(&state, "codex");
        assert_eq!(codex["state"], "stale");
        assert_eq!(codex["stale"], true);
        assert!(codex["quotaRank"].is_null(), "stale data is not ranked");
    }

    #[test]
    fn measured_zero_use_without_reset_is_idle_and_unknown_usage_stays_null() {
        let state = state(
            &source(json!([{
                "provider": "codex",
                "usage": {
                    // test/fixtures/codexbar-idle-no-reset.json: measured, unused, no reset.
                    "primary": {"usedPercent": 0, "windowMinutes": 300},
                    // Unused but counting down: a live window, not idle.
                    "secondary": {"usedPercent": 0, "resetsAt": "2099-01-08T00:00:00Z", "windowMinutes": 10080},
                    // Reports no usage at all.
                    "tertiary": {"usedPercent": null, "windowMinutes": 43200},
                    "extraRateWindows": [
                        {"title": "Designs", "window": {"usedPercent": 0}},
                        {"title": "Placeholder", "usageKnown": false, "window": {"usedPercent": 0}}
                    ]
                }
            }])),
            &config(),
            &settings(),
        );
        let windows = &presented(&state, "codex")["windows"];

        let measured = &windows[0];
        assert_eq!(measured["idle"], true);
        assert_eq!(measured["usageKnown"], true);
        assert_eq!(measured["usedPercent"], 0);
        assert_eq!(measured["remainingPercent"], 100);
        assert!(measured["minutesUntilReset"].is_null());

        let counting = &windows[1];
        assert_eq!(counting["idle"], false);
        assert_eq!(counting["usedPercent"], 0);

        let unreported = &windows[2];
        assert_eq!(unreported["idle"], true);
        assert_eq!(unreported["usageKnown"], false);
        assert!(unreported["usedPercent"].is_null(), "no invented 0");
        assert!(unreported["remainingPercent"].is_null(), "no invented 100");

        let designs = &windows[3];
        assert_eq!(designs["label"], "Designs");
        assert_eq!(designs["idle"], true);
        assert_eq!(designs["usageKnown"], true);

        let placeholder = &windows[4];
        assert_eq!(placeholder["idle"], false);
        assert_eq!(placeholder["usageKnown"], false);
        assert!(placeholder["usedPercent"].is_null());
        assert!(placeholder["remainingPercent"].is_null());
    }

    fn rings(state: &Value) -> &Vec<Value> {
        state["presentation"]["rings"].as_array().expect("rings")
    }

    fn ring<'a>(state: &'a Value, unit: &str) -> &'a Value {
        rings(state)
            .iter()
            .find(|ring| ring["unit"] == unit)
            .unwrap_or_else(|| panic!("no ring for {unit}"))
    }

    fn units(state: &Value) -> Vec<String> {
        rings(state)
            .iter()
            .map(|ring| ring["unit"].as_str().expect("unit").to_owned())
            .collect()
    }

    /// The ring strip's own units for the same payload and settings.
    fn strip_units(source: &StateSource, config: &RenderConfig) -> Vec<RingUnit> {
        ring_units(
            source.payload.as_deref().expect("payload"),
            config,
            NOW,
            SketchybarOptions {
                stale: false,
                degraded_cli: false,
                bar_width: settings().pace_width,
                stale_providers: &[],
            },
        )
        .expect("units")
    }

    #[test]
    fn cursor_rings_follow_the_ring_strip() {
        let source = source(json!([{
            "provider": "cursor",
            "rateWindowLabels": {"primary": "Total", "secondary": "Cursor", "tertiary": "Third Party"},
            "usage": {
                "primary": {"usedPercent": 40, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                "secondary": {"usedPercent": 70, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                "tertiary": {"usedPercent": 5, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                "extraRateWindows": [
                    {"id": "grok-bot", "title": "Grok Bot",
                     "window": {"usedPercent": 90, "resetsAt": "2099-01-01T00:20:00Z", "windowMinutes": 300}}
                ]
            }
        }]));
        let plain = state(&source, &config(), &settings());
        let strip = strip_units(&source, &config());
        let strip_ids: Vec<String> = strip.iter().map(|unit| unit.unit.clone()).collect();
        assert_eq!(units(&plain), strip_ids, "the strip's units, in pill order");
        assert_eq!(
            units(&plain),
            vec!["cursor"],
            "an unselected extra never gets a unit of its own"
        );

        // The ring is the longest window; equal-length windows are its
        // breakdown bars, with no pace mark.
        let cursor = ring(&plain, "cursor");
        assert_eq!(cursor["provider"], "cursor");
        assert_eq!(cursor["name"], "Cursor");
        assert!(cursor["pool"].is_null());
        assert_eq!(cursor["ring"]["title"], "Total");
        assert_eq!(cursor["ring"]["remainingPercent"], 60);
        assert_eq!(cursor["ring"]["severity"], "good");
        assert_eq!(cursor["ring"]["length"], "30d");
        assert_eq!(cursor["ring"]["minutesUntilReset"], 15 * 1440);
        assert_eq!(cursor["ring"]["resetText"], "15d 0h");
        let pace = cursor["ring"]["paceFraction"].as_f64().expect("pace");
        assert!((0.45..=0.55).contains(&pace), "half the month left: {pace}");
        assert_eq!(
            Some((pace * 100.0).round() as i64),
            strip[0].ring.expected,
            "the strip's own pace"
        );
        let bars = cursor["bars"].as_array().expect("bars");
        let titles: Vec<_> = bars.iter().map(|bar| bar["title"].clone()).collect();
        assert_eq!(titles, vec!["Cursor", "Third Party"]);
        assert_eq!(bars[0]["remainingPercent"], 30);
        assert_eq!(bars[0]["severity"], "warn");
        for bar in bars {
            assert_eq!(bar["breakdown"], true);
            assert!(
                bar["paceFraction"].is_null(),
                "breakdown parts carry no pace"
            );
        }
        assert_eq!(cursor["countdown"], "2w");
        assert_eq!(cursor["label"], strip[0].label);
        assert_eq!(cursor["urgent"], false);

        // Grok Bot is an extra window of Cursor: drawn only when
        // `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` selects it, as a bar of
        // Cursor's unit with its own pace, as on the strip. Two bar slots
        // exist and positional windows fill them first; with none free it
        // draws as its own unit.
        let selecting = RenderConfig {
            sketchybar_extra_windows: vec!["cursor.grok-bot".into()],
            ..config()
        };
        let full = state(&source, &selecting, &settings());
        let full_titles: Vec<_> = ring(&full, "cursor")["bars"]
            .as_array()
            .expect("bars")
            .iter()
            .map(|bar| bar["title"].clone())
            .collect();
        assert_eq!(full_titles, vec!["Cursor", "Third Party"]);
        assert_eq!(units(&full), vec!["cursor", "cursor.p0"]);
        let grok = ring(&full, "cursor.p0");
        assert_eq!(grok["poolName"], "Grok Bot");
        assert_eq!(grok["pool"], "G");
        // An `@id` entry draws the window as its own unit with that CodexBar
        // logo, as on the strip; the provider's unit keeps its own logo.
        let folder =
            std::env::temp_dir().join(format!("showy-quota-state-logo.{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        for id in ["cursor", "grok"] {
            std::fs::write(folder.join(format!("ProviderIcon-{id}.svg")), "<svg/>").expect("logo");
        }
        let root = folder.to_str().expect("utf-8 path").to_owned();
        let with_logo = state(
            &source,
            &RenderConfig {
                sketchybar_extra_windows: vec!["cursor.grok-bot@grok".into()],
                codexbar_resources: root.clone(),
                ..config()
            },
            &settings(),
        );
        std::fs::remove_dir_all(&folder).expect("cleanup");
        assert_eq!(units(&with_logo), vec!["cursor", "cursor.p0"]);
        assert_eq!(
            ring(&with_logo, "cursor")["logo"],
            format!("{root}/ProviderIcon-cursor.svg")
        );
        let grok = ring(&with_logo, "cursor.p0");
        assert_eq!(grok["logo"], format!("{root}/ProviderIcon-grok.svg"));
        assert!(grok["pool"].is_null(), "the logo replaces the letter");
        assert_eq!(grok["poolName"], "Grok Bot");
        let roomy = self::source(json!([{
            "provider": "cursor",
            "rateWindowLabels": {"primary": "Total", "secondary": "Cursor"},
            "usage": {
                "primary": {"usedPercent": 40, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                "secondary": {"usedPercent": 70, "resetsAt": "2099-01-16T00:00:00Z", "windowMinutes": 43200},
                "extraRateWindows": [
                    {"id": "grok-bot", "title": "Grok Bot",
                     "window": {"usedPercent": 90, "resetsAt": "2099-01-01T00:20:00Z", "windowMinutes": 300}}
                ]
            }
        }]));
        let selected = state(&roomy, &selecting, &settings());
        assert_eq!(units(&selected), vec!["cursor"]);
        let cursor = ring(&selected, "cursor");
        let bars = cursor["bars"].as_array().expect("bars");
        let titles: Vec<_> = bars.iter().map(|bar| bar["title"].clone()).collect();
        assert_eq!(titles, vec!["Cursor", "Grok Bot"]);
        let grok = &bars[1];
        assert_eq!(grok["remainingPercent"], 10);
        assert_eq!(grok["severity"], "bad");
        assert_eq!(grok["breakdown"], false);
        assert!(
            grok["paceFraction"].is_number(),
            "a selected extra keeps its own pace"
        );
        assert_eq!(
            cursor["countdown"], "2w",
            "the label counts to the shortest positional window, never to an extra"
        );
        assert_eq!(cursor["urgent"], false);
    }

    #[test]
    fn antigravity_rings_are_its_two_pools() {
        let source = source(
            serde_json::from_str(include_str!(
                "../../../test/fixtures/codexbar-antigravity-quad.json"
            ))
            .expect("fixture"),
        );
        let state = state(&source, &config(), &settings());
        assert_eq!(units(&state), vec!["antigravity.g", "antigravity.c"]);

        let gemini = ring(&state, "antigravity.g");
        assert_eq!(gemini["pool"], "G");
        assert_eq!(gemini["poolName"], "Gemini");
        assert_eq!(gemini["title"], "Antigravity · G = Gemini pool");
        assert_eq!(gemini["name"], "Antigravity");
        // An empty weekly ring blocks the session bar; the countdown is the
        // weekly refill, marked as on the strip.
        assert_eq!(gemini["ring"]["title"], "Gemini Weekly");
        assert_eq!(gemini["ring"]["remainingPercent"], 0);
        assert_eq!(gemini["ring"]["severity"], "bad");
        let session = &gemini["bars"][0];
        assert_eq!(session["title"], "Gemini Session");
        assert_eq!(session["remainingPercent"], 65);
        assert_eq!(session["blocked"], true);
        assert!(
            session["paceFraction"].is_null(),
            "a blocked bar has no pace"
        );
        assert_eq!(gemini["countdown"], "↻2d");
        assert_eq!(gemini["countdownTitle"], "Gemini Weekly");

        let other = ring(&state, "antigravity.c");
        assert_eq!(other["pool"], "C");
        assert_eq!(other["poolName"], "Claude + GPT");
        assert_eq!(other["ring"]["remainingPercent"], 18);
        assert_eq!(other["bars"][0]["remainingPercent"], 90);
        assert_eq!(other["bars"][0]["blocked"], false);
        assert!(other["bars"][0]["paceFraction"].is_number());
    }

    #[test]
    fn antigravity_provider_windows_are_its_pools_not_their_mirrors() {
        // Its primary/secondary mirror the Gemini and Claude + GPT weeklies;
        // the SketchyBar rows draw the four pools only, and so must the rows
        // that read `presentation.providers`.
        let source = source(
            serde_json::from_str(include_str!(
                "../../../test/fixtures/codexbar-antigravity-quad.json"
            ))
            .expect("fixture"),
        );
        let pooled = state(&source, &config(), &settings());
        let antigravity = &pooled["presentation"]["providers"][0];
        let slots: Vec<_> = antigravity["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .map(|window| window["slot"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(slots, vec!["extra:1", "extra:2", "extra:3", "extra:4"]);
        assert_eq!(
            antigravity["worstWindow"], "extra:2",
            "the empty Gemini Weekly pool is still the worst window"
        );

        // A provider whose extras are separate limits keeps its slots.
        let codex = self::source(json!([{
            "provider": "codex",
            "usage": {
                "primary": {"usedPercent": 40, "resetsAt": "2099-01-01T03:00:00Z", "windowMinutes": 300},
                "secondary": {"usedPercent": 20, "resetsAt": "2099-01-07T00:00:00Z", "windowMinutes": 10080},
                "extraRateWindows": [
                    {"id": "spark", "title": "Spark",
                     "window": {"usedPercent": 10, "resetsAt": "2099-01-07T00:00:00Z", "windowMinutes": 10080}},
                    {"id": "spark-5h", "title": "Spark 5h",
                     "window": {"usedPercent": 5, "resetsAt": "2099-01-01T03:00:00Z", "windowMinutes": 300}},
                    {"id": "other", "title": "Other",
                     "window": {"usedPercent": 5, "resetsAt": "2099-01-02T00:00:00Z", "windowMinutes": 1440}}
                ]
            }
        }]));
        let state = state(&codex, &config(), &settings());
        let slots: Vec<_> = state["presentation"]["providers"][0]["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .map(|window| window["slot"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            slots,
            vec!["primary", "secondary", "extra:1", "extra:2", "extra:3"]
        );
    }

    #[test]
    fn stale_rings_keep_their_band_and_drop_pace() {
        let payload: Value = serde_json::from_str(include_str!(
            "../../../test/fixtures/codexbar-antigravity-quad.json"
        ))
        .expect("fixture");
        // The whole cache is old: every unit stale, no per-provider mark.
        let mut old = source(payload.clone());
        old.cache_age_seconds = Some(1_500);
        let whole = state(&old, &config(), &settings());
        let gemini = ring(&whole, "antigravity.g");
        assert_eq!(gemini["stale"], true);
        assert_eq!(gemini["staleMark"], false);
        assert_eq!(gemini["ring"]["remainingPercent"], 0);
        assert_eq!(
            gemini["ring"]["severity"], "bad",
            "an empty pool reads red even when stale"
        );
        assert_eq!(
            gemini["bars"][0]["blocked"], false,
            "stale data claims no block"
        );
        for unit in rings(&whole) {
            assert!(unit["ring"]["paceFraction"].is_null(), "stale: no pace");
            for bar in unit["bars"].as_array().expect("bars") {
                assert!(bar["paceFraction"].is_null(), "stale: no pace");
            }
        }
        let note = gemini["staleNote"].as_str().expect("stale note");
        assert!(note.starts_with("Last refresh 25m ago"), "{note}");

        // Only this provider's slice is old: the unit carries the stale mark
        // in its label, and the countdown stays glyph-free.
        let mut slice = source(payload);
        slice.provider_meta = vec![ProviderCacheMeta {
            provider: String::from("antigravity"),
            source: String::from("serve"),
            updated_at: Some(NOW - 1_500),
        }];
        let marked = state(&slice, &config(), &settings());
        let gemini = ring(&marked, "antigravity.g");
        assert_eq!(gemini["stale"], true);
        assert_eq!(gemini["staleMark"], true);
        let label = gemini["label"].as_str().expect("label");
        let countdown = gemini["countdown"].as_str().expect("countdown");
        assert_eq!(label, format!("{}{countdown}", config().stale_glyph));
    }

    #[test]
    fn idle_ring_and_errored_unit() {
        let state = state(
            &source(json!([
                {"provider": "codex", "usage": {"primary": {"usedPercent": 0, "windowMinutes": 300}}},
                {"provider": "claude", "error": {"message": "network timeout"},
                 "usage": {"primary": {"usedPercent": 30, "windowMinutes": 300}}},
                {"provider": "gemini", "error": {"message": "network timeout"}}
            ])),
            &config(),
            &settings(),
        );
        let codex = ring(&state, "codex");
        assert_eq!(codex["ring"]["remainingPercent"], 100);
        assert_eq!(codex["ring"]["resetText"], "idle");
        assert!(codex["ring"]["minutesUntilReset"].is_null());
        assert!(codex["ring"]["paceFraction"].is_null());
        assert_eq!(codex["countdown"], "idle");
        assert!(codex["note"].as_str().expect("note").starts_with("idle = "));

        let claude = ring(&state, "claude");
        assert_eq!(claude["error"]["kind"], "net");
        assert_eq!(claude["error"]["lastRemaining"], 70);
        assert_eq!(claude["ring"]["remainingPercent"], 70, "the last-known arc");
        assert_eq!(claude["urgent"], false);
        let gemini = ring(&state, "gemini");
        assert!(
            gemini["ring"]["remainingPercent"].is_null(),
            "no invented 0"
        );
        assert!(gemini["ring"]["severity"].is_null());
    }

    #[test]
    fn unreadable_cache_has_no_rings() {
        let source = StateSource {
            payload: None,
            source: String::from("unknown"),
            provider_meta: Vec::new(),
            cache_age_seconds: None,
        };
        assert_eq!(
            state(&source, &config(), &settings())["presentation"]["rings"],
            json!([])
        );
    }
}
