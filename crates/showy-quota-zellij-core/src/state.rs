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
    age_seconds, cache_paths_from_env, cli_timeout_seconds_from_env, parse_refresh_seconds,
    read_cache_from_env, refresh_seconds_from_env, refresh_timeout_seconds_from_env,
    stale_after_seconds_from_env, system_time_epoch, MISSING_AGE_SECONDS,
};
use crate::codexbar::{CacheTransport, ProviderCacheMeta};
use crate::config::RenderConfig;
use crate::metrics::{
    provider_metrics_presented, provider_presentations, FilteredMetrics, ProviderMetric,
    ProviderPresentation, SliceFreshness,
};
use crate::render::empty_reason;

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
        match read_cache_from_env(now_epoch) {
            Ok(snapshot) => Self {
                payload: Some(snapshot.payload),
                provider_meta: snapshot
                    .freshness
                    .providers
                    .iter()
                    .map(|provider| ProviderCacheMeta {
                        provider: provider.provider.clone(),
                        source: provider.source.clone(),
                        updated_at: provider.updated_at,
                    })
                    .collect(),
                source: snapshot.freshness.source,
                cache_age_seconds: Some(snapshot.freshness.age_seconds)
                    .filter(|age| *age != MISSING_AGE_SECONDS),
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
        records: Vec::new(),
        visible_providers: Vec::new(),
        total: 0,
        candidates: 0,
    });

    let stale_after = settings.stale_after_seconds;
    // `--stale` forces the snapshot stale, as for every other surface.
    let whole_stale = settings.force_stale
        || source
            .cache_age_seconds
            .is_some_and(|age| age > stale_after);
    // The published map keeps each slice's own age, exactly like the cache
    // reader: a recent slice in an old file is not a stale slice.
    let provider_freshness: BTreeMap<String, SliceFreshness> = filtered
        .metrics
        .iter()
        .map(|metric| {
            let provider = metric.provider.as_str();
            (
                provider.to_owned(),
                slice_freshness(source, provider, now_epoch, stale_after),
            )
        })
        .collect();
    // A pane draws a wholly stale snapshot (old file, or `--stale`) stale
    // everywhere, as the bars grey every provider.
    let presented = provider_presentations(
        &filtered,
        config,
        now_epoch,
        settings.pace_width,
        |provider| {
            let mut freshness = provider_freshness
                .get(provider)
                .cloned()
                .unwrap_or_else(|| slice_freshness(source, provider, now_epoch, stale_after));
            freshness.stale |= whole_stale;
            freshness
        },
    );

    // The envelope source is only the starting point: a `cli` publish whose
    // slices were all filtered out shows no CLI-sourced row, and a serve
    // publish can carry a CLI-sourced slice forward.
    // `--degraded-cli` forces the marker on, as for every other surface.
    let degraded = settings.force_degraded_cli
        || match settings.degraded_cli.as_deref() {
            Some("1") => true,
            Some(value) if !value.is_empty() => false,
            _ => {
                (source.source == "cli" && !filtered.metrics.is_empty())
                    || provider_freshness
                        .values()
                        .any(|freshness| freshness.source == "cli")
            }
        };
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
        },
    };
    serde_json::to_string(&document).expect("state document serializes")
}

/// One provider's slice freshness from the envelope's `providerMeta`. The
/// file's mtime dates the publish, not each record: a provider whose fetch
/// failed is republished with its previous slice, and only the map says so.
/// A provider the map does not describe is as old as the file and takes the
/// envelope source.
fn slice_freshness(
    source: &StateSource,
    provider: &str,
    now_epoch: i64,
    stale_after: i64,
) -> SliceFreshness {
    let entry = source
        .provider_meta
        .iter()
        .find(|meta| meta.provider == provider);
    let updated_at = entry.and_then(|meta| meta.updated_at);
    let age = match updated_at {
        Some(updated_at) => Some(age_seconds(now_epoch, Some(updated_at))),
        None => source.cache_age_seconds,
    };
    SliceFreshness {
        source: entry.map_or_else(|| source.source.clone(), |meta| meta.source.clone()),
        updated_at,
        age_seconds: age,
        stale: age.is_some_and(|age| age > stale_after),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::config::ThresholdOverride;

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
}
