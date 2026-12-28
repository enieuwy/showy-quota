use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::Deserialize;

/// Every parse fills in the window lengths CodexBar leaves out (see the
/// [`Deserialize`] impl), so each surface reads the same windows.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(remote = "Self")]
pub struct ProviderRecord {
    pub provider: String,
    #[serde(default)]
    pub error: Option<serde_json::Value>,
    #[serde(default)]
    pub usage: Option<Usage>,
    // Optional incident extension: a malformed block must never hide valid
    // quota windows, so this deserializes defensively (`None` on any shape
    // that is not an object with string fields).
    #[serde(default, deserialize_with = "deserialize_status")]
    pub status: Option<ProviderStatus>,
    /// CodexBar's display names for the positional slots (`{"primary":
    /// "Total", ...}`). Non-string entries are dropped.
    #[serde(
        rename = "rateWindowLabels",
        default,
        deserialize_with = "lenient_string_map"
    )]
    pub rate_window_labels: BTreeMap<String, String>,
    /// Prepaid credit balance (Codex `credits`).
    #[serde(default, deserialize_with = "lenient")]
    pub credits: Option<ProviderCredits>,
}

impl<'de> Deserialize<'de> for ProviderRecord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // The inherent `deserialize` that `remote = "Self"` derives.
        let mut record = Self::deserialize(deserializer)?;
        record.infer_calendar_months();
        Ok(record)
    }
}

impl ProviderRecord {
    /// A calendar-month provider's window without `windowMinutes` but with a
    /// `resetsAt` at midnight on the 1st runs for the month before that
    /// reset. Its length then drives the pace mark, the length label, the
    /// horizon and the visibility like any stated length.
    fn infer_calendar_months(&mut self) {
        if !windows_are_calendar_months(&self.provider) {
            return;
        }
        let Some(usage) = self.usage.as_mut() else {
            return;
        };
        let extras = usage
            .extra_rate_windows
            .iter_mut()
            .filter_map(|named| named.window.as_mut());
        for window in [
            usage.primary.as_mut(),
            usage.secondary.as_mut(),
            usage.tertiary.as_mut(),
        ]
        .into_iter()
        .flatten()
        .chain(extras)
        {
            if window.window_minutes.is_none() {
                window.window_minutes = window
                    .resets_at
                    .as_deref()
                    .and_then(crate::reset::calendar_month_ending);
            }
        }
    }
}

/// Optional presentation blocks never cost a record its quota windows: a
/// field of the wrong shape reads as absent instead of failing the record.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// [`lenient`] for arrays: a malformed element is dropped, not the array.
fn lenient_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
        _ => Vec::new(),
    })
}

fn lenient_string_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Object(map)) => map
            .into_iter()
            .filter_map(|(key, value)| match value {
                serde_json::Value::String(text) => Some((key, text)),
                _ => None,
            })
            .collect(),
        _ => BTreeMap::new(),
    })
}

fn deserialize_status<'de, D>(deserializer: D) -> Result<Option<ProviderStatus>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(None);
    };
    let serde_json::Value::Object(map) = value else {
        return Ok(None);
    };
    let field = |name: &str| match map.get(name) {
        Some(serde_json::Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    let status = ProviderStatus {
        indicator: field("indicator"),
        url: field("url"),
        description: field("description"),
    };
    if status.indicator.is_none() && status.url.is_none() {
        return Ok(None);
    }
    Ok(Some(status))
}

/// Optional CodexBar provider status block (`status.indicator` +
/// `status.url`, with the page's `status.description`). SketchyBar tints
/// provider icons and points click-through at the status page when an
/// incident is active.
#[derive(Debug, Clone, Deserialize)]
pub struct ProviderStatus {
    #[serde(default)]
    pub indicator: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub primary: Option<UsageWindow>,
    #[serde(default)]
    pub secondary: Option<UsageWindow>,
    #[serde(default)]
    pub tertiary: Option<UsageWindow>,
    #[serde(rename = "extraRateWindows", default)]
    pub extra_rate_windows: Vec<NamedWindow>,
    /// Spend against a provider's own money cap (Claude/Cursor extra usage).
    #[serde(rename = "providerCost", default, deserialize_with = "lenient")]
    pub provider_cost: Option<ProviderCost>,
    /// Codex banked rate-limit resets.
    #[serde(rename = "codexResetCredits", default, deserialize_with = "lenient")]
    pub codex_reset_credits: Option<ResetCredits>,
    /// CodexBar's free-form detail sections (`Limit Reset Credits`, ...).
    #[serde(default, deserialize_with = "lenient_vec")]
    pub details: Vec<DetailSection>,
    #[serde(rename = "loginMethod", default, deserialize_with = "lenient")]
    pub login_method: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub identity: Option<UsageIdentity>,
    #[serde(rename = "updatedAt", default, deserialize_with = "lenient")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderCost {
    #[serde(default, deserialize_with = "lenient")]
    pub used: Option<f64>,
    #[serde(default, deserialize_with = "lenient")]
    pub limit: Option<f64>,
    #[serde(default, deserialize_with = "lenient")]
    pub balance: Option<f64>,
    #[serde(rename = "currencyCode", default, deserialize_with = "lenient")]
    pub currency_code: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResetCredits {
    #[serde(rename = "availableCount", default, deserialize_with = "lenient")]
    pub available_count: Option<i64>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub credits: Vec<ResetCredit>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResetCredit {
    #[serde(default, deserialize_with = "lenient")]
    pub expires_at: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DetailSection {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub rows: Vec<DetailRow>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DetailRow {
    #[serde(default, deserialize_with = "lenient")]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub value: Option<String>,
    #[serde(rename = "secondaryValue", default, deserialize_with = "lenient")]
    pub secondary_value: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UsageIdentity {
    #[serde(rename = "loginMethod", default, deserialize_with = "lenient")]
    pub login_method: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderCredits {
    #[serde(default, deserialize_with = "lenient")]
    pub remaining: Option<f64>,
    #[serde(rename = "updatedAt", default, deserialize_with = "lenient")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UsageWindow {
    #[serde(rename = "usedPercent", default)]
    pub used_percent: Option<f64>,
    #[serde(rename = "resetsAt", default)]
    pub resets_at: Option<String>,
    #[serde(rename = "resetDescription", default)]
    pub reset_description: Option<String>,
    #[serde(rename = "windowMinutes", default)]
    pub window_minutes: Option<i64>,
}

/// An additional named rate window CodexBar carries losslessly in
/// `usage.extraRateWindows` (per-model / per-horizon pools). `usage_known ==
/// Some(false)` marks a window whose `usedPercent` is a placeholder, not a real
/// measurement, and must not be rendered as live quota.
#[derive(Debug, Clone, Deserialize)]
pub struct NamedWindow {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub window: Option<UsageWindow>,
    #[serde(rename = "usageKnown", default)]
    pub usage_known: Option<bool>,
    /// Set by the fetcher, never by CodexBar: the epoch second this window
    /// was last measured, on a window a later fetch no longer sent (see
    /// [`carry_missing_extra_windows`]). Its values are last-known, so every
    /// surface draws it stale.
    #[serde(rename = "showyQuotaLastKnownAt", default)]
    pub last_known_at: Option<i64>,
    /// Index into the owning prepared provider's window facts. Native
    /// preparation sets it; payloads cannot supply it.
    #[serde(skip)]
    pub(crate) prepared_index: Option<usize>,
}

impl UsageWindow {
    pub fn used_pct_floor(&self) -> i32 {
        pct(self.used_percent)
    }

    /// Whether `other` has the same length and a reset at most a minute away
    /// (CodexBar can shift `resetsAt` by a second between fetches). Without two
    /// timestamps the reset text must match exactly. Only [`mirrored_slots`]
    /// may treat this as identity, and only for model-pool providers.
    fn near_pool_window(&self, other: &UsageWindow) -> bool {
        if self.window_minutes() != other.window_minutes() {
            return false;
        }
        match (self.reset_instant(), other.reset_instant()) {
            (Some(a), Some(b)) => a.abs_diff(b) <= 60,
            _ => self.reset_value() == other.reset_value(),
        }
    }

    fn reset_instant(&self) -> Option<i64> {
        crate::reset::parse_offset_datetime(self.resets_at.as_deref()?.trim())
    }

    pub fn reset_value(&self) -> Option<&str> {
        self.resets_at
            .as_deref()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                self.reset_description
                    .as_deref()
                    .filter(|value| !value.is_empty())
            })
    }

    pub fn window_minutes(&self) -> Option<i64> {
        self.window_minutes.filter(|value| *value >= 0)
    }
}

impl Usage {
    pub fn has_renderable_window(&self) -> bool {
        [
            self.primary.as_ref(),
            self.secondary.as_ref(),
            self.tertiary.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|window| window.used_percent.is_some())
    }

    /// No window object at all, positional or extra. Distinct from a window
    /// that exists with a null `usedPercent`, which is unused quota (idle).
    pub fn reports_no_window(&self) -> bool {
        self.primary.is_none()
            && self.secondary.is_none()
            && self.tertiary.is_none()
            && self.extra_rate_windows.is_empty()
    }

    /// Semantic positional slots for the renderers. A window occupies a slot
    /// only when it reports a numeric `usedPercent`. When the primary slot is
    /// absent, the present windows left-compact into the leading slots so the
    /// live window drives the primary row and countdown instead of an empty
    /// top row and an `idle` label — e.g. Codex after OpenAI temporarily
    /// removed the 5h limit, where `usage.primary` is null and the weekly cap
    /// is the live window. A present primary leaves the slots in positional
    /// order (no shifting). This is a render-layer view only; the raw
    /// positional windows stay untouched (e.g. `showy-quota-state`).
    pub fn render_slots(&self) -> [Option<&UsageWindow>; 3] {
        let raw = [
            slot(self.primary.as_ref()),
            slot(self.secondary.as_ref()),
            slot(self.tertiary.as_ref()),
        ];
        if raw[0].is_some() {
            return raw;
        }
        let mut compacted: [Option<&UsageWindow>; 3] = [None, None, None];
        for (index, window) in raw.into_iter().flatten().enumerate() {
            compacted[index] = Some(window);
        }
        compacted
    }
}

/// A window occupies its positional slot only when it reports a numeric
/// `usedPercent`; a present-but-empty object never counts as live quota.
fn slot(window: Option<&UsageWindow>) -> Option<&UsageWindow> {
    window.filter(|window| window.used_percent.is_some())
}

/// Upper bound on a CodexBar usage payload accepted by the parser. Mirrors the
/// `--max-filesize` ceiling the shell fetcher applies to the HTTP `/usage`
/// probe so the CLI-fallback and cache parse paths are bounded too: a buggy or
/// compromised `codexbar` emitting multi-gigabyte JSON cannot exhaust memory on
/// every render tick.
pub const MAX_USAGE_JSON_BYTES: usize = 5 * 1024 * 1024;

/// Parse the CodexBar usage array transport. Only transport-level failures
/// (unparseable JSON, non-array top level, oversize payload) are fatal; a
/// record with an invalid provider id is dropped rather than discarding the
/// whole payload, so one malformed provider cannot blank the strip for every
/// other provider. An all-invalid array yields `Ok(vec![])`. A positional
/// window without `usedPercent` stays available as idle quota; a live sibling
/// still renders through [`Usage::render_slots`].
///
/// Because invalid records are dropped, the result is a strict SUBSEQUENCE of
/// the input array. A caller that also needs the raw JSON element a record came
/// from MUST use [`parse_usage_payload_indexed`] and index by the returned
/// position — zipping this list against the raw array pairs record `i` with
/// element `i`, which silently binds one provider's validated id to another
/// record's data as soon as anything is dropped.
pub fn parse_usage_payload(payload: &[u8]) -> Result<Vec<ProviderRecord>, serde_json::Error> {
    Ok(parse_usage_payload_indexed(payload)?
        .into_iter()
        .map(|(_, record)| record)
        .collect())
}

/// [`parse_usage_payload`], but each surviving record is paired with its index
/// in the original JSON array so a caller can recover the exact raw element it
/// was parsed from.
pub fn parse_usage_payload_indexed(
    payload: &[u8],
) -> Result<Vec<(usize, ProviderRecord)>, serde_json::Error> {
    if payload.len() > MAX_USAGE_JSON_BYTES {
        return Err(serde_json::Error::io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "CodexBar usage payload exceeds size cap",
        )));
    }
    let records: Vec<ProviderRecord> = serde_json::from_slice(payload)?;
    Ok(records
        .into_iter()
        .enumerate()
        .filter(|(_, record)| valid_provider_id(&record.provider))
        .collect())
}

/// One provider's slice metadata from the cache envelope: where that record
/// came from and when it was last refreshed. A provider whose fresh fetch
/// failed is carried forward from the previous cache with its ORIGINAL
/// timestamp, so this is the only way to tell a live record from a preserved
/// one — the cache file's own mtime says every record is as new as the
/// publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCacheMeta {
    pub provider: String,
    pub source: String,
    pub updated_at: Option<i64>,
}

/// The payload plus the envelope metadata that describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheTransport {
    pub payload: Vec<u8>,
    pub source: String,
    pub provider_meta: Vec<ProviderCacheMeta>,
}

/// A cache file or `--json` input is either a bare CodexBar provider array
/// (legacy transport; degrades to `source = "unknown"`) or a cache envelope
/// object `{"schema":"showy-quota/cache@2","source":"serve"|"cli"|"unknown","providers":[...],"providerMeta":{...}}`.
/// Dispatches on the first non-whitespace byte and, for an envelope,
/// extracts `providers` via [`serde_json::value::RawValue`] so the inner
/// array (up to [`MAX_USAGE_JSON_BYTES`]) is sliced out verbatim rather than
/// parsed into [`ProviderRecord`]s and re-serialized — this runs on every
/// render tick.
///
/// Any shape this does not recognize as a well-formed envelope — oversize
/// input, unparseable JSON, a missing `providers` field — degrades to the
/// original bytes with `source = "unknown"` rather than erroring: a
/// genuinely corrupt payload is already handled by the caller's existing
/// validity/quarantine path, and this helper must never become a new hard
/// failure point. An envelope with an absent, null, or non-string `source`
/// likewise degrades only the source to `"unknown"`, keeping the extracted
/// `providers` array. A `cache@1` envelope simply has no `providerMeta`, so
/// per-provider freshness degrades to the whole-cache freshness.
pub fn unwrap_cache_transport(bytes: Vec<u8>) -> CacheTransport {
    let degraded = |bytes: Vec<u8>| CacheTransport {
        payload: bytes,
        source: String::from("unknown"),
        provider_meta: Vec::new(),
    };
    if bytes.len() > MAX_USAGE_JSON_BYTES {
        return degraded(bytes);
    }
    match bytes.iter().find(|byte| !byte.is_ascii_whitespace()) {
        Some(b'{') => match serde_json::from_slice::<CacheEnvelope>(&bytes) {
            Ok(envelope) => {
                let payload = envelope.providers.get().as_bytes().to_vec();
                // Constrain to the tokens the publisher writes, mirroring the
                // shell's `showy_quota_cache_source`. `usage.json` is now an
                // attacker-shaped data document rather than a private one-token
                // metadata file, and this value is reachable through the public
                // `CacheFreshness.source`, so it must not carry arbitrary text.
                let source = cache_source_token(envelope.source.as_ref());
                CacheTransport {
                    payload,
                    source,
                    provider_meta: provider_meta_entries(envelope.provider_meta.as_ref()),
                }
            }
            Err(_) => degraded(bytes),
        },
        _ => degraded(bytes),
    }
}

fn cache_source_token(value: Option<&serde_json::Value>) -> String {
    match value.and_then(serde_json::Value::as_str) {
        Some(value @ ("serve" | "cli")) => String::from(value),
        _ => String::from("unknown"),
    }
}

/// Read the envelope's `providerMeta` map. Every field is optional and every
/// malformed entry is dropped rather than failing the read: metadata that is
/// missing costs a provider its individual stale marker, metadata that is
/// trusted blindly would let cache content drive arbitrary strings into the
/// public freshness surface.
fn provider_meta_entries(value: Option<&serde_json::Value>) -> Vec<ProviderCacheMeta> {
    let Some(serde_json::Value::Object(map)) = value else {
        return Vec::new();
    };
    map.iter()
        // A non-object entry describes nothing: it counts as absent, so the
        // provider inherits the envelope source like an unlisted one.
        .filter(|(provider, entry)| valid_provider_id(provider) && entry.is_object())
        .map(|(provider, entry)| ProviderCacheMeta {
            provider: provider.clone(),
            source: cache_source_token(entry.get("source")),
            updated_at: entry
                .get("updatedAt")
                .and_then(serde_json::Value::as_i64)
                .filter(|epoch| *epoch >= 0),
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct CacheEnvelope {
    providers: Box<serde_json::value::RawValue>,
    #[serde(default)]
    source: Option<serde_json::Value>,
    #[serde(rename = "providerMeta", default)]
    provider_meta: Option<serde_json::Value>,
}

/// The cache validity rule shared by the fetcher and the state surface: a
/// provider array is usable when it is empty (CodexBar reports no providers)
/// or has at least one usable record. Malformed siblings may stay beside a
/// usable record; an array of nothing but malformed records is not a cache.
pub fn cache_payload_is_usable(records: &[serde_json::Value]) -> bool {
    records.is_empty() || records.iter().any(cache_record_is_usable)
}

/// Match the shell cache reader: a valid provider id, a well-shaped optional
/// status block, and a usage object whose windows have the documented types.
pub fn cache_record_is_usable(record: &serde_json::Value) -> bool {
    if !record["provider"].as_str().is_some_and(valid_provider_id) {
        return false;
    }
    let status = &record["status"];
    if !status.is_null()
        && (!status.is_object()
            || ["indicator", "url"]
                .iter()
                .any(|field| !status[*field].is_null() && !status[*field].is_string()))
    {
        return false;
    }
    let usage = &record["usage"];
    if usage.is_null() {
        return true;
    }
    if !usage.is_object()
        || ["primary", "secondary", "tertiary"]
            .iter()
            .any(|field| !usage[*field].is_null() && !cache_usage_window_is_usable(&usage[*field]))
    {
        return false;
    }
    match usage.get("extraRateWindows") {
        None => true,
        Some(serde_json::Value::Array(windows)) => windows.iter().all(|window| {
            window.is_object()
                && ["id", "title"]
                    .iter()
                    .all(|field| window[*field].is_null() || window[*field].is_string())
                && (window["usageKnown"].is_null() || window["usageKnown"].is_boolean())
                && (window["window"].is_null() || cache_usage_window_is_usable(&window["window"]))
        }),
        _ => false,
    }
}

fn cache_usage_window_is_usable(window: &serde_json::Value) -> bool {
    window.is_object()
        && ["usedPercent", "remainingPercent"]
            .iter()
            .all(|field| window[*field].is_null() || window[*field].is_number())
        && ["resetsAt", "resetDescription"]
            .iter()
            .all(|field| window[*field].is_null() || window[*field].is_string())
        && (window["windowMinutes"].is_null() || window["windowMinutes"].as_i64().is_some())
}

pub fn payload_has_renderable_provider(records: &[ProviderRecord]) -> bool {
    records.iter().any(is_renderable)
}

/// A provider CodexBar returned that cannot draw a usage bar: either it
/// reported an error, or it answered without any window object at all (Muse
/// Code while its server withholds quota). Both draw greyed in place instead
/// of vanishing. A window with a null `usedPercent` is unused quota and stays
/// idle, not errored.
pub fn is_errored(record: &ProviderRecord) -> bool {
    valid_provider_id(&record.provider)
        && !is_renderable(record)
        && (record.error.is_some() || is_windowless(record))
}

/// No error and no window object: CodexBar answered but withheld quota.
pub(crate) fn is_windowless(record: &ProviderRecord) -> bool {
    record.usage.as_ref().is_none_or(Usage::reports_no_window)
}

pub(crate) fn is_renderable(record: &ProviderRecord) -> bool {
    record.error.is_none()
        && valid_provider_id(&record.provider)
        && record
            .usage
            .as_ref()
            .is_some_and(Usage::has_renderable_window)
}

/// CodexBar answered for this provider but measured nothing: no positional
/// window with a numeric `usedPercent`, and either an `error` or only
/// `usageKnown:false` extra windows (its offline fallback, e.g. Antigravity's
/// `antigravity-offline-conversations` placeholder when live probes fail).
/// A record with no window at all and no error (Muse withholding quota) is
/// not covered: it renders greyed in place. Mirrors the shell fetcher's
/// `merge_error_records_with_last_known_usage` predicate.
pub fn measured_nothing(record: &ProviderRecord) -> bool {
    let usage = record.usage.as_ref();
    if usage.is_some_and(Usage::has_renderable_window) {
        return false;
    }
    record.error.is_some()
        || usage.is_some_and(|usage| {
            !usage.extra_rate_windows.is_empty()
                && usage
                    .extra_rate_windows
                    .iter()
                    .all(|window| window.usage_known == Some(false))
        })
}

/// Keep the previous record's `usage` beside a fresh record that measured
/// nothing, when the previous one had a usable window. Returns whether the
/// usage was carried; the caller then keeps the previous measurement time.
/// A fresh record that measured its own usable usage always wins.
pub fn carry_last_known_usage(fresh: &mut serde_json::Value, previous: &serde_json::Value) -> bool {
    let parse =
        |value: &serde_json::Value| serde_json::from_value::<ProviderRecord>(value.clone()).ok();
    let (Some(fresh_record), Some(previous_record)) = (parse(fresh), parse(previous)) else {
        return false;
    };
    if fresh_record.provider != previous_record.provider
        || !measured_nothing(&fresh_record)
        || !previous_record
            .usage
            .as_ref()
            .is_some_and(Usage::has_renderable_window)
    {
        return false;
    }
    let (Some(usage), Some(object)) = (previous.get("usage"), fresh.as_object_mut()) else {
        return false;
    };
    object.insert("usage".to_owned(), usage.clone());
    true
}

/// JSON key of [`NamedWindow::last_known_at`].
pub const LAST_KNOWN_AT_KEY: &str = "showyQuotaLastKnownAt";

/// Keep each measured extra window the previous record had and the fresh
/// record no longer sends, stamped with its measurement time, so it goes
/// stale in place instead of vanishing (CodexBar drops a window whose second
/// endpoint failed, e.g. Cursor's Grok Bot). `previous_measured_at` is the
/// previous record's measurement time; a window carried before keeps its own
/// stamp. A window is dropped once it is over: its reset has passed, or,
/// without a parseable reset, one window length after the stamp. Only a
/// fresh record that measured usage gains windows; one that measured nothing
/// takes the whole previous usage ([`carry_last_known_usage`]). The result
/// never grows past the larger of the two records CodexBar sent (plus the
/// new stamps): disjoint ids cannot add up past the payload cap, and a
/// record that would has nothing carried. Returns whether any window was
/// carried.
pub fn carry_missing_extra_windows(
    fresh: &mut serde_json::Value,
    previous: &serde_json::Value,
    previous_measured_at: i64,
    now_epoch: i64,
) -> bool {
    if fresh.get("provider").is_none() || fresh.get("provider") != previous.get("provider") {
        return false;
    }
    match serde_json::from_value::<ProviderRecord>(fresh.clone()) {
        Ok(record)
            if record.error.is_none()
                && record
                    .usage
                    .as_ref()
                    .is_some_and(Usage::has_renderable_window) => {}
        _ => return false,
    }
    let Some(previous_extras) = previous
        .pointer("/usage/extraRateWindows")
        .and_then(serde_json::Value::as_array)
    else {
        return false;
    };
    let Some(usage) = fresh
        .get_mut("usage")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };
    let fresh_ids: Vec<String> = usage
        .get("extraRateWindows")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|extra| extra.get("id")?.as_str().map(str::to_owned))
        .collect();
    let mut new_stamps = 0usize;
    let carried: Vec<serde_json::Value> = previous_extras
        .iter()
        .filter_map(|extra| {
            let id = extra.get("id")?.as_str()?;
            let window = serde_json::from_value::<NamedWindow>(extra.clone()).ok()?;
            if fresh_ids.iter().any(|fresh_id| fresh_id == id) || window.usage_known == Some(false)
            {
                return None;
            }
            let measured = window.window.as_ref()?;
            measured.used_percent.filter(|used| used.is_finite())?;
            let last_known_at = window.last_known_at.unwrap_or(previous_measured_at);
            let over_at = match measured.reset_instant() {
                Some(reset) => reset,
                None => last_known_at.checked_add(measured.window_minutes()?.checked_mul(60)?)?,
            };
            if over_at <= now_epoch {
                return None;
            }
            let mut kept = extra.clone();
            if window.last_known_at.is_none() {
                new_stamps += 1;
            }
            kept.as_object_mut()?
                .insert(LAST_KNOWN_AT_KEY.to_owned(), last_known_at.into());
            Some(kept)
        })
        .collect();
    if carried.is_empty() {
        return false;
    }
    let size =
        |value: &serde_json::Value| serde_json::to_vec(value).map_or(usize::MAX, |b| b.len());
    // `,"showyQuotaLastKnownAt":<epoch>` is at most this many bytes.
    const STAMP_BYTES: usize = 48;
    let limit = size(fresh)
        .max(size(previous))
        .saturating_add(new_stamps.saturating_mul(STAMP_BYTES));
    let mut grown = fresh.clone();
    let Some(usage) = grown
        .get_mut("usage")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };
    let extras = usage
        .entry("extraRateWindows")
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    if !extras.is_array() {
        *extras = serde_json::Value::Array(Vec::new());
    }
    extras.as_array_mut().unwrap().extend(carried);
    if size(&grown) > limit {
        return false;
    }
    *fresh = grown;
    true
}

/// Remove every extra window the fetcher kept ([`LAST_KNOWN_AT_KEY`]) from a
/// raw record, leaving what CodexBar itself sent. Returns whether any went.
/// Kept windows give way first when a payload would pass the size cap.
pub fn drop_kept_extra_windows(record: &mut serde_json::Value) -> bool {
    let Some(extras) = record
        .pointer_mut("/usage/extraRateWindows")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return false;
    };
    let before = extras.len();
    extras.retain(|extra| extra.get(LAST_KNOWN_AT_KEY).is_none());
    extras.len() != before
}

/// Shared provider-id predicate, byte-for-byte with the shell's
/// `valid_provider_id`: the character-class check plus rejection of leading
/// dashes (argv flag injection) and the path components `.` and `..`, which
/// would escape per-provider stamp paths in the shell data plane.
pub fn valid_provider_id(provider: &str) -> bool {
    !provider.is_empty()
        && provider.len() <= 64
        && !provider.starts_with('-')
        && provider != "."
        && provider != ".."
        && provider
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// Whether a provider's `extraRateWindows` are its model pools: the complete
/// per-family set, which the positional slots only partly repeat (Antigravity
/// fills `primary`/`secondary` from different families). For every other
/// provider the extras are separate limits (model sub-limits, other plans,
/// overage), never copies of a slot. CodexBar's payload does not mark the
/// difference, so this is the one place that knows it; each surface asks here
/// instead of naming the provider.
pub(crate) fn extras_are_model_pools(provider: &str) -> bool {
    provider == "antigravity"
}

/// Which positional `slots` an extra window mirrors, one extra per slot.
/// Exact length + reset pairs come first. A model-pool provider also pairs a
/// reset up to a minute away (CodexBar jitter), but only when the slot and the
/// extra each have exactly one such candidate left. Other providers' extras
/// are independent limits, so a near reset there is not a mirror.
pub(crate) fn mirrored_slots(
    provider: &str,
    slots: &[&UsageWindow],
    extras: &[&UsageWindow],
) -> Vec<bool> {
    mirrored_slots_among(provider, slots, extras, &[])
}

/// The index of the extra that mirrors each slot, by the rules of
/// [`mirrored_slots_among`].
pub(crate) fn mirror_extras(
    provider: &str,
    slots: &[&UsageWindow],
    extras: &[&UsageWindow],
    exact_only: &[&UsageWindow],
) -> Vec<Option<usize>> {
    pair_slots(provider, slots, extras, exact_only).1
}

/// [`mirrored_slots`] for a surface that also holds windows without live
/// usage (`usageKnown:false` placeholders, last-known windows). Such an
/// `exact_only` window pairs with the slot that has its own length and
/// reset, after the live `extras` took their exact pairs. A near reset is
/// never evidence for it.
pub(crate) fn mirrored_slots_among(
    provider: &str,
    slots: &[&UsageWindow],
    extras: &[&UsageWindow],
    exact_only: &[&UsageWindow],
) -> Vec<bool> {
    pair_slots(provider, slots, extras, exact_only).0
}

/// Per slot: whether any window mirrors it, and the live extra that does.
fn pair_slots(
    provider: &str,
    slots: &[&UsageWindow],
    extras: &[&UsageWindow],
    exact_only: &[&UsageWindow],
) -> (Vec<bool>, Vec<Option<usize>>) {
    let same_window = |slot: &UsageWindow, extra: &UsageWindow| {
        extra.window_minutes() == slot.window_minutes() && extra.reset_value() == slot.reset_value()
    };
    let mut mirrored = vec![false; slots.len()];
    let mut pairs = vec![None; slots.len()];
    let mut used = vec![false; extras.len()];
    for ((slot, mirror), pair) in slots.iter().zip(mirrored.iter_mut()).zip(pairs.iter_mut()) {
        if let Some(index) =
            (0..extras.len()).find(|&index| !used[index] && same_window(slot, extras[index]))
        {
            used[index] = true;
            *mirror = true;
            *pair = Some(index);
        }
    }
    let mut exact_only_used = vec![false; exact_only.len()];
    for (slot, mirror) in slots.iter().zip(mirrored.iter_mut()) {
        if *mirror {
            continue;
        }
        if let Some(index) = (0..exact_only.len())
            .find(|&index| !exact_only_used[index] && same_window(slot, exact_only[index]))
        {
            exact_only_used[index] = true;
            *mirror = true;
        }
    }
    if extras_are_model_pools(provider) {
        // Check both directions against the same exact matches. An ambiguous
        // slot still competes for every extra, even if it cannot take one.
        for (slot_index, slot) in slots.iter().enumerate() {
            if mirrored[slot_index] {
                continue;
            }
            let mut candidates = extras
                .iter()
                .enumerate()
                .filter(|(i, extra)| !used[*i] && slot.near_pool_window(extra));
            let Some((extra_index, extra)) = candidates.next() else {
                continue;
            };
            if candidates.next().is_none()
                && !slots.iter().enumerate().any(|(i, other)| {
                    i != slot_index && !mirrored[i] && other.near_pool_window(extra)
                })
            {
                pairs[slot_index] = Some(extra_index);
            }
        }
        for (mirror, pair) in mirrored.iter_mut().zip(&pairs) {
            *mirror |= pair.is_some();
        }
    }
    (mirrored, pairs)
}

/// Whether a provider's windows run for calendar months. CodexBar sends
/// Mistral's spend windows (`Included API`, `Monthly Plan`) with a `resetsAt`
/// on the 1st of the next month but no `windowMinutes`; without a length no
/// surface can place the pace mark. This is the one place that knows it.
pub(crate) fn windows_are_calendar_months(provider: &str) -> bool {
    provider == "mistral"
}

fn pct(value: Option<f64>) -> i32 {
    match value {
        Some(value) if value.is_finite() => value.floor().clamp(0.0, 100.0) as i32,
        _ => -1,
    }
}

/// Provider inventory record returned by `codexbar config providers --format json`.
/// Only `provider` and `enabled` matter for fallback discovery; other fields
/// (e.g. `defaultEnabled`, `displayName`) are intentionally ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct ProviderConfigRecord {
    pub provider: String,
    #[serde(default)]
    pub enabled: bool,
}

/// Parse the output of `codexbar config providers --format json [--pretty]`.
/// Returns the enabled, validated provider ids in the order CodexBar
/// reported them (duplicates collapsed), or an error when the payload is not
/// a JSON array.
///
/// Mirror of the shell fetcher's strict discovery contract: ANY enabled
/// record whose id fails [`valid_provider_id`] marks the whole inventory as
/// untrustworthy and is a discovery failure — silently dropping a corrupted
/// record would hide a real provider without an error, and an all-invalid
/// inventory must never publish an empty cache over real data. An empty
/// array (or all-disabled response) is a canonical empty inventory and
/// returns `Ok(vec![])` so callers can decide to publish `[]` rather than
/// block.
pub fn parse_provider_config_payload(payload: &[u8]) -> Result<Vec<String>, ProviderConfigError> {
    let raw: Vec<ProviderConfigRecord> =
        serde_json::from_slice(payload).map_err(ProviderConfigError::Parse)?;
    let mut enabled_valid: Vec<String> = Vec::new();
    for record in raw {
        if !record.enabled {
            continue;
        }
        if !valid_provider_id(&record.provider) {
            return Err(ProviderConfigError::InvalidInventory);
        }
        if !enabled_valid.iter().any(|id| id == &record.provider) {
            enabled_valid.push(record.provider);
        }
    }
    Ok(enabled_valid)
}

#[derive(Debug)]
pub enum ProviderConfigError {
    /// The discovery payload was not a JSON array of provider config records.
    Parse(serde_json::Error),
    /// The discovery payload had an enabled record whose id failed
    /// [`valid_provider_id`]; the inventory is untrustworthy, treat as a
    /// discovery failure rather than dropping records or publishing empty.
    InvalidInventory,
}

impl std::fmt::Display for ProviderConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(err) => write!(f, "invalid codexbar config providers payload: {err}"),
            Self::InvalidInventory => {
                f.write_str("codexbar config providers returned invalid provider ids")
            }
        }
    }
}

impl std::error::Error for ProviderConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(err) => Some(err),
            Self::InvalidInventory => None,
        }
    }
}

/// Extract the regex-validated, first-seen provider ids from an aggregate
/// `codexbar usage` payload. Useful when CodexBar's `config providers`
/// command is unavailable but a prior cached usage payload exists.
pub fn provider_ids_from_records(records: &[ProviderRecord]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for record in records {
        if !valid_provider_id(&record.provider) {
            continue;
        }
        if !seen.iter().any(|id| id == &record.provider) {
            seen.push(record.provider.clone());
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    fn reset_window(resets_at: &str) -> super::UsageWindow {
        serde_json::from_str(&format!(
            r#"{{"windowMinutes":10080,"usedPercent":10,"resetsAt":"{resets_at}"}}"#
        ))
        .expect("window")
    }

    #[test]
    fn model_pool_mirror_tolerates_reset_jitter() {
        let slot = reset_window("2026-12-11T10:00:00Z");
        let jittered = reset_window("2026-12-11T10:00:01Z");
        let far = reset_window("2026-12-11T10:05:00Z");
        assert_eq!(
            super::mirrored_slots("antigravity", &[&slot], &[&jittered]),
            [true]
        );
        assert_eq!(
            super::mirrored_slots("antigravity", &[&slot], &[&far]),
            [false]
        );
    }

    #[test]
    fn ambiguous_slot_still_competes_for_a_unique_slots_only_candidate() {
        let first = reset_window("2026-12-11T10:00:00Z");
        let second = reset_window("2026-12-11T10:01:00Z");
        let shared = reset_window(" 2026-12-11T10:00:30Z ");
        let other = reset_window("2026-12-11T10:01:30Z");
        assert_eq!(
            mirrored_slots("antigravity", &[&first, &second], &[&shared, &other]),
            [false, false]
        );
    }

    #[test]
    fn near_reset_of_an_independent_limit_is_not_a_mirror() {
        let weekly = reset_window("2026-12-11T10:00:00Z");
        let scoped = reset_window("2026-12-11T10:00:30Z");
        assert_eq!(
            super::mirrored_slots("claude", &[&weekly], &[&scoped]),
            [false]
        );
    }

    #[test]
    fn one_extra_never_mirrors_two_slots() {
        let first = reset_window("2026-12-11T10:00:00Z");
        let second = reset_window("2026-12-11T10:00:30Z");
        let exact = reset_window("2026-12-11T10:00:00Z");
        assert_eq!(
            super::mirrored_slots("antigravity", &[&first, &second], &[&exact]),
            [true, false]
        );
        // Two slots near one extra: neither mirror is unambiguous.
        let between = reset_window("2026-12-11T10:00:15Z");
        assert_eq!(
            super::mirrored_slots("antigravity", &[&first, &second], &[&between]),
            [false, false]
        );
    }

    use super::*;

    /// Cursor with its Grok Bot extra (7d, resets at `grok_reset`), as the
    /// fetch before CodexBar's second endpoint failed.
    fn cursor_with_grok(grok_reset: &str) -> serde_json::Value {
        serde_json::json!({"provider": "cursor", "usage": {
            "primary": {"usedPercent": 20, "resetsAt": "2099-01-31T00:00:00Z", "windowMinutes": 44640},
            "extraRateWindows": [{"id": "cursor-grok-bot", "title": "Grok Bot",
                "window": {"usedPercent": 40, "resetsAt": grok_reset, "windowMinutes": 10080}}]}})
    }

    /// The same Cursor answer with no `extraRateWindows` key, as CodexBar
    /// sends it when the Grok Bot endpoint failed.
    fn cursor_without_grok() -> serde_json::Value {
        serde_json::json!({"provider": "cursor", "usage": {
            "primary": {"usedPercent": 25, "resetsAt": "2099-01-31T00:00:00Z", "windowMinutes": 44640}}})
    }

    #[test]
    fn mistral_windows_run_for_calendar_months() {
        let window = |reset: &str| serde_json::json!({"usedPercent": 9, "resetsAt": reset});
        let records = parse_usage_payload(
            serde_json::json!([
                {"provider": "mistral", "usage": {
                    "primary": window("2027-01-01T00:00:00Z"),
                    "secondary": window("2027-03-01T00:00:00+01:00"),
                    "tertiary": window("2027-01-01T06:00:00Z"),
                    "extraRateWindows": [
                        {"id": "leap", "window": window("2028-03-01T00:00:00Z")},
                        {"id": "stated", "window": {"usedPercent": 0, "resetsAt": "2027-01-01T00:00:00Z", "windowMinutes": 300}},
                        {"id": "description", "window": {"usedPercent": 0, "resetDescription": "$0.00 / $150.00"}}]}},
                {"provider": "cursor", "usage": {"primary": window("2027-01-01T00:00:00Z")}}
            ])
            .to_string()
            .as_bytes(),
        )
        .expect("parses");
        let usage = records[0].usage.as_ref().unwrap();
        let minutes = |window: &Option<UsageWindow>| window.as_ref().unwrap().window_minutes();
        assert_eq!(minutes(&usage.primary), Some(31 * 1_440), "December");
        assert_eq!(
            minutes(&usage.secondary),
            Some(28 * 1_440),
            "February, own offset"
        );
        assert_eq!(minutes(&usage.tertiary), None, "not midnight");
        let extra = |index: usize| minutes(&usage.extra_rate_windows[index].window);
        assert_eq!(extra(0), Some(29 * 1_440), "leap February");
        assert_eq!(extra(1), Some(300), "a stated length stays");
        assert_eq!(extra(2), None, "no reset instant");
        let cursor = records[1].usage.as_ref().unwrap();
        assert_eq!(minutes(&cursor.primary), None, "other providers unchanged");
    }

    #[test]
    fn a_missing_extra_window_is_kept_with_its_measurement_time_until_it_resets() {
        let now = 1_700_000_000; // 2023-11-14T22:13:20Z
        let previous = cursor_with_grok("2023-11-15T00:00:00Z");
        let mut fresh = cursor_without_grok();
        assert!(carry_missing_extra_windows(
            &mut fresh,
            &previous,
            now - 600,
            now
        ));
        let kept = &fresh["usage"]["extraRateWindows"][0];
        assert_eq!(kept["id"], "cursor-grok-bot");
        assert_eq!(kept["window"]["usedPercent"], 40, "last-known values");
        assert_eq!(kept[LAST_KNOWN_AT_KEY], now - 600);
        assert_eq!(
            fresh["usage"]["primary"]["usedPercent"], 25,
            "fresh slots stay"
        );

        // A later fetch without it again keeps the first stamp, not the
        // time of the fetch that carried it.
        let mut again = cursor_without_grok();
        assert!(carry_missing_extra_windows(
            &mut again,
            &fresh,
            now,
            now + 60
        ));
        assert_eq!(
            again["usage"]["extraRateWindows"][0][LAST_KNOWN_AT_KEY],
            now - 600
        );

        // Once its reset passes, the old values describe a finished window.
        let mut late = cursor_without_grok();
        assert!(!carry_missing_extra_windows(
            &mut late,
            &fresh,
            now,
            now + 7_000
        ));
        assert!(late["usage"]["extraRateWindows"].is_null());
    }

    #[test]
    fn padded_reset_expires_a_kept_window_at_the_displayed_instant() {
        let previous = cursor_with_grok(" 2023-11-14T22:13:20Z ");
        assert!(!carry_missing_extra_windows(
            &mut cursor_without_grok(),
            &previous,
            1_699_999_900,
            1_700_000_000
        ));
    }

    #[test]
    fn carried_windows_never_grow_a_record_past_the_larger_one_codexbar_sent() {
        let now = 1_700_000_000;
        let big = |id: &str| {
            serde_json::json!({"id": id, "title": "x".repeat(4_000),
                "window": {"usedPercent": 10, "resetsAt": "2099-01-01T00:00:00Z", "windowMinutes": 10080}})
        };
        // Disjoint ids each fit alone; together they would double the record.
        let mut previous = cursor_without_grok();
        previous["usage"]["extraRateWindows"] = serde_json::json!([big("a")]);
        let mut fresh = cursor_without_grok();
        fresh["usage"]["extraRateWindows"] = serde_json::json!([big("b")]);
        let before = fresh.clone();
        assert!(!carry_missing_extra_windows(
            &mut fresh,
            &previous,
            now - 600,
            now
        ));
        assert_eq!(fresh, before, "nothing carried, nothing changed");

        // The ordinary case, a window CodexBar dropped, fits and is kept.
        let mut dropped = cursor_without_grok();
        assert!(carry_missing_extra_windows(
            &mut dropped,
            &previous,
            now - 600,
            now
        ));
    }

    #[test]
    fn a_kept_extra_window_yields_to_a_fresh_one_and_never_joins_a_failed_answer() {
        let now = 1_700_000_000;
        let previous = cursor_with_grok("2023-11-15T00:00:00Z");

        // CodexBar sends it again: the fresh window wins and nothing is added.
        let mut back = cursor_with_grok("2023-11-15T00:00:00Z");
        back["usage"]["extraRateWindows"][0]["window"]["usedPercent"] = 55.into();
        assert!(!carry_missing_extra_windows(
            &mut back,
            &previous,
            now - 600,
            now
        ));
        let extras = back["usage"]["extraRateWindows"].as_array().unwrap();
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0]["window"]["usedPercent"], 55);
        assert!(extras[0].get(LAST_KNOWN_AT_KEY).is_none());

        // An errored answer takes the whole previous usage instead
        // (carry_last_known_usage); this rule adds nothing to it.
        let mut errored = serde_json::json!({"provider": "cursor", "error": {"message": "x"}});
        assert!(!carry_missing_extra_windows(
            &mut errored,
            &previous,
            now - 600,
            now
        ));

        // Another provider's windows never move across.
        let mut other = cursor_without_grok();
        other["provider"] = "claude".into();
        assert!(!carry_missing_extra_windows(
            &mut other,
            &previous,
            now - 600,
            now
        ));
    }

    #[test]
    fn a_placeholder_or_a_window_without_a_known_end_is_not_kept() {
        let now = 1_700_000_000;
        let mut previous = cursor_with_grok("2023-11-15T00:00:00Z");
        previous["usage"]["extraRateWindows"][0]["usageKnown"] = false.into();
        assert!(!carry_missing_extra_windows(
            &mut cursor_without_grok(),
            &previous,
            now,
            now
        ));

        // No parseable reset: kept for one window length after its stamp.
        let mut previous = cursor_with_grok("");
        previous["usage"]["extraRateWindows"][0]["window"]["resetDescription"] = "soon".into();
        let week = 10_080 * 60;
        assert!(carry_missing_extra_windows(
            &mut cursor_without_grok(),
            &previous,
            now,
            now + week - 1
        ));
        assert!(!carry_missing_extra_windows(
            &mut cursor_without_grok(),
            &previous,
            now,
            now + week
        ));

        // No reset and no length: there is no way to know when it is over.
        previous["usage"]["extraRateWindows"][0]["window"]
            .as_object_mut()
            .unwrap()
            .remove("windowMinutes");
        assert!(!carry_missing_extra_windows(
            &mut cursor_without_grok(),
            &previous,
            now,
            now
        ));
    }

    #[test]
    fn parse_provider_config_keeps_enabled_in_codexbar_order() {
        let payload = br#"[
            {"provider": "codex",      "enabled": true,  "defaultEnabled": true},
            {"provider": "claude",     "enabled": true,  "defaultEnabled": false},
            {"provider": "cursor",     "enabled": false, "defaultEnabled": false},
            {"provider": "opencodego", "enabled": true,  "defaultEnabled": false}
        ]"#;
        let ids = parse_provider_config_payload(payload).expect("valid payload");
        assert_eq!(ids, vec!["codex", "claude", "opencodego"]);
    }

    #[test]
    fn parse_provider_config_dedupes_repeated_ids() {
        let payload = br#"[
            {"provider": "codex", "enabled": true},
            {"provider": "codex", "enabled": true}
        ]"#;
        let ids = parse_provider_config_payload(payload).expect("valid payload");
        assert_eq!(ids, vec!["codex"]);
    }

    #[test]
    fn parse_provider_config_accepts_empty_inventory() {
        let ids = parse_provider_config_payload(b"[]").expect("valid payload");
        assert!(ids.is_empty(), "canonical empty inventory must succeed");
    }

    #[test]
    fn parse_provider_config_all_disabled_is_empty_inventory() {
        let payload = br#"[
            {"provider": "codex",  "enabled": false},
            {"provider": "claude", "enabled": false}
        ]"#;
        let ids = parse_provider_config_payload(payload).expect("valid payload");
        assert!(ids.is_empty());
    }

    #[test]
    fn parse_provider_config_rejects_all_invalid_enabled_ids() {
        let payload = br#"[{"provider": "bad/id", "enabled": true}]"#;
        let err = parse_provider_config_payload(payload).expect_err("must fail");
        assert!(matches!(err, ProviderConfigError::InvalidInventory));
    }

    #[test]
    fn parse_provider_config_rejects_mixed_valid_invalid_inventory() {
        // Strict contract, mirroring the shell fetcher: one corrupted record
        // poisons the batch — dropping it would silently hide a provider.
        let payload = br#"[
            {"provider": "ok.id",  "enabled": true},
            {"provider": "bad/id", "enabled": true}
        ]"#;
        let err = parse_provider_config_payload(payload).expect_err("must fail");
        assert!(matches!(err, ProviderConfigError::InvalidInventory));
    }

    #[test]
    fn parse_provider_config_rejects_dot_provider_ids() {
        let payload = br#"[{"provider": ".", "enabled": true}]"#;
        let err = parse_provider_config_payload(payload).expect_err("must fail");
        assert!(matches!(err, ProviderConfigError::InvalidInventory));
    }

    #[test]
    fn parse_provider_config_rejects_non_array() {
        assert!(matches!(
            parse_provider_config_payload(br#"{"providers": []}"#),
            Err(ProviderConfigError::Parse(_))
        ));
    }

    #[test]
    fn provider_ids_from_records_skips_invalid_and_dedupes() {
        let records = parse_usage_payload(
            br#"[
                {"provider": "claude"},
                {"provider": "codex"},
                {"provider": "claude"}
            ]"#,
        )
        .expect("valid payload");
        let ids = provider_ids_from_records(&records);
        assert_eq!(ids, vec!["claude", "codex"]);
    }

    #[test]
    fn secondary_only_usage_is_renderable_with_semantic_slots() {
        let records = parse_usage_payload(
            br#"[
                {
                    "provider": "antigravity",
                    "usage": {
                        "primary": null,
                        "secondary": {"usedPercent": 0},
                        "tertiary": {"usedPercent": 25}
                    }
                }
            ]"#,
        )
        .expect("valid payload");

        assert!(is_renderable(&records[0]));
        // Slots are semantic: a missing primary stays missing instead of
        // being backfilled by later windows.
        let usage = records[0].usage.as_ref().unwrap();
        assert!(usage.primary.is_none());
        assert_eq!(usage.secondary.as_ref().unwrap().used_percent, Some(0.0));
        assert_eq!(usage.tertiary.as_ref().unwrap().used_percent, Some(25.0));
    }

    #[test]
    fn errored_records_require_error_and_valid_non_renderable_provider() {
        let errored = ProviderRecord {
            provider: "codex".into(),
            error: Some(serde_json::json!({"message": "failed"})),
            usage: None,
            ..ProviderRecord::default()
        };
        assert!(is_errored(&errored));

        let invalid = ProviderRecord {
            provider: "bad/id".into(),
            error: Some(serde_json::json!({"message": "failed"})),
            usage: None,
            ..ProviderRecord::default()
        };
        assert!(!is_errored(&invalid));

        let renderable = ProviderRecord {
            provider: "codex".into(),
            error: None,
            usage: Some(Usage {
                primary: Some(UsageWindow {
                    used_percent: Some(10.0),
                    resets_at: None,
                    reset_description: None,
                    window_minutes: None,
                }),
                secondary: None,
                tertiary: None,
                ..Usage::default()
            }),
            ..ProviderRecord::default()
        };
        assert!(!is_errored(&renderable));
    }

    #[test]
    fn valid_provider_id_accepts_alnum_and_separators() {
        assert!(valid_provider_id("codex"));
        assert!(valid_provider_id("Codex123"));
        assert!(valid_provider_id("open_code.go-1"));
    }

    #[test]
    fn valid_provider_id_rejects_empty_and_invalid_chars() {
        assert!(!valid_provider_id(""));
        assert!(!valid_provider_id("bad/id"));
        assert!(!valid_provider_id("has space"));
        assert!(!valid_provider_id("bang!"));
        // Non-ASCII bytes are rejected even when alphabetic.
        assert!(!valid_provider_id("café"));
    }

    #[test]
    fn valid_provider_id_rejects_leading_dash() {
        assert!(!valid_provider_id("-codex"));
    }

    #[test]
    fn valid_provider_id_rejects_over_64_chars() {
        assert!(valid_provider_id(&"a".repeat(64)));
        assert!(!valid_provider_id(&"a".repeat(65)));
    }

    #[test]
    fn parse_usage_payload_rejects_oversize_input() {
        let mut payload = Vec::with_capacity(MAX_USAGE_JSON_BYTES + 16);
        payload.push(b'[');
        payload.resize(MAX_USAGE_JSON_BYTES + 1, b' ');
        let err = parse_usage_payload(&payload).expect_err("oversize payload must be rejected");
        assert!(
            err.is_io(),
            "size-cap rejection should be an IO-category error"
        );
    }

    #[test]
    fn parse_usage_payload_rejects_non_array_json() {
        assert!(parse_usage_payload(br#"{"provider": "codex"}"#).is_err());
        assert!(parse_usage_payload(b"not json").is_err());
    }

    #[test]
    fn parse_usage_payload_drops_empty_provider_id() {
        let records = parse_usage_payload(br#"[{"provider": ""}]"#).expect("parses");
        assert!(records.is_empty());
    }

    #[test]
    fn parse_usage_payload_drops_invalid_provider_id() {
        let records = parse_usage_payload(br#"[{"provider": "bad/id"}]"#).expect("parses");
        assert!(records.is_empty());
    }

    #[test]
    fn parse_usage_payload_keeps_live_siblings_of_placeholder_windows() {
        for placeholder in [r#"{}"#, r#"{"usedPercent":null}"#] {
            for missing in ["primary", "secondary", "tertiary"] {
                let mut usage = serde_json::json!({
                    "primary": {"usedPercent": 10},
                    "secondary": {"usedPercent": 20},
                    "tertiary": {"usedPercent": 30}
                });
                usage[missing] = serde_json::from_str(placeholder).unwrap();
                let payload = serde_json::to_vec(&serde_json::json!([
                    {"provider": "bad/id"},
                    {"provider": "codex", "usage": usage}
                ]))
                .unwrap();
                let records = parse_usage_payload_indexed(&payload).expect("parses");
                assert_eq!(records.len(), 1);
                assert_eq!(records[0].0, 1);
                let record = &records[0].1;
                assert_eq!(record.provider, "codex");
                assert!(is_renderable(record));
                let slots = record.usage.as_ref().unwrap().render_slots();
                let expected = match missing {
                    "primary" => [Some(20), Some(30), None],
                    "secondary" => [Some(10), None, Some(30)],
                    _ => [Some(10), Some(20), None],
                };
                assert_eq!(
                    slots.map(|slot| slot.map(UsageWindow::used_pct_floor)),
                    expected
                );
            }
        }
    }

    #[test]
    fn parse_usage_payload_keeps_placeholder_as_idle_not_errored() {
        let records = parse_usage_payload(
            br#"[{"provider":"codex","usage":{"primary":{},"secondary":{"usedPercent":null}}}]"#,
        )
        .expect("parses");
        assert_eq!(records.len(), 1);
        assert!(!is_renderable(&records[0]));
        assert!(!is_errored(&records[0]));
        assert!(!is_windowless(&records[0]));
    }

    #[test]
    fn parse_usage_payload_keeps_valid_record_and_drops_invalid_sibling() {
        let payload = br#"[
            {"provider": "codex", "usage": {"primary": {"usedPercent": 5}}},
            {"provider": "bad/id", "usage": {"primary": {"usedPercent": 5}}}
        ]"#;
        let records = parse_usage_payload(payload).expect("parses");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].provider, "codex");
    }

    #[test]
    fn parse_usage_payload_accepts_error_only_and_empty_records() {
        // Error-only records and an empty array are valid by design.
        assert!(parse_usage_payload(br#"[{"provider": "codex", "error": "boom"}]"#).is_ok());
        assert!(parse_usage_payload(b"[]").is_ok());
    }

    #[test]
    fn unwrap_cache_transport_extracts_envelope_providers_and_source() {
        let bytes =
            br#"{"schema":"showy-quota/cache@2","source":"cli","providers":[{"provider":"codex"}]}"#
                .to_vec();
        let transport = unwrap_cache_transport(bytes);
        assert_eq!(transport.payload, br#"[{"provider":"codex"}]"#.to_vec());
        assert_eq!(transport.source, "cli");
        assert!(transport.provider_meta.is_empty());
    }

    #[test]
    fn unwrap_cache_transport_reads_provider_meta() {
        let bytes = br#"{"schema":"showy-quota/cache@2","source":"cli","providers":[],
            "providerMeta":{"codex":{"source":"serve","updatedAt":1700},
                            "claude":{"source":"cli","updatedAt":1500}}}"#
            .to_vec();
        let mut meta = unwrap_cache_transport(bytes).provider_meta;
        meta.sort_by(|a, b| a.provider.cmp(&b.provider));
        assert_eq!(
            meta,
            vec![
                ProviderCacheMeta {
                    provider: String::from("claude"),
                    source: String::from("cli"),
                    updated_at: Some(1500),
                },
                ProviderCacheMeta {
                    provider: String::from("codex"),
                    source: String::from("serve"),
                    updated_at: Some(1700),
                },
            ]
        );
    }

    #[test]
    fn unwrap_cache_transport_rejects_hostile_provider_meta_entries() {
        // An unsafe provider id is dropped; unknown source tokens and
        // non-numeric timestamps degrade the entry instead of propagating
        // cache-controlled strings into the freshness surface.
        let bytes = br#"{"providers":[],"providerMeta":{
            "../escape":{"source":"cli","updatedAt":1},
            "codex":{"source":"pwned","updatedAt":"soon"},
            "claude":{"updatedAt":-5}}}"#
            .to_vec();
        let mut meta = unwrap_cache_transport(bytes).provider_meta;
        meta.sort_by(|a, b| a.provider.cmp(&b.provider));
        assert_eq!(
            meta,
            vec![
                ProviderCacheMeta {
                    provider: String::from("claude"),
                    source: String::from("unknown"),
                    updated_at: None,
                },
                ProviderCacheMeta {
                    provider: String::from("codex"),
                    source: String::from("unknown"),
                    updated_at: None,
                },
            ]
        );
    }

    #[test]
    fn unwrap_cache_transport_ignores_non_object_provider_meta() {
        let bytes = br#"{"providers":[1],"providerMeta":[{"provider":"codex"}]}"#.to_vec();
        assert!(unwrap_cache_transport(bytes).provider_meta.is_empty());
    }

    #[test]
    fn unwrap_cache_transport_treats_non_object_meta_entry_as_absent() {
        // The shell state contract: a non-object entry counts as absent, so
        // the provider inherits the envelope source rather than `unknown`.
        let bytes =
            br#"{"providers":[],"providerMeta":{"codex":"cli","claude":{"source":"serve"}}}"#
                .to_vec();
        let meta = unwrap_cache_transport(bytes).provider_meta;
        assert_eq!(meta.len(), 1);
        assert_eq!(meta[0].provider, "claude");
    }

    #[test]
    fn presentation_blocks_parse_leniently_without_hiding_windows() {
        let records = parse_usage_payload(
            br#"[{"provider":"cursor","rateWindowLabels":{"primary":"Total","secondary":7},
                "credits":{"remaining":"lots"},
                "status":{"indicator":"minor","description":"Degraded","url":"https://s"},
                "usage":{"primary":{"usedPercent":10},"providerCost":{"used":120,"limit":100,"currencyCode":"USD","period":5},
                "codexResetCredits":{"availableCount":2,"credits":[{"expires_at":"2099-01-01T00:00:00Z","status":"available"},7]},
                "details":[{"rows":[{"label":"Limit Reset Credits","value":"2 available"},"bad"]},3],
                "loginMethod":{"bad":true},"identity":{"loginMethod":"Pro"}}}]"#,
        )
        .expect("payload");
        let record = &records[0];
        assert_eq!(record.rate_window_labels.len(), 1);
        assert_eq!(record.rate_window_labels["primary"], "Total");
        assert_eq!(record.credits.as_ref().and_then(|c| c.remaining), None);
        let status = record.status.as_ref().expect("status");
        assert_eq!(status.description.as_deref(), Some("Degraded"));
        let usage = record.usage.as_ref().expect("usage");
        assert!(usage.has_renderable_window());
        let cost = usage.provider_cost.as_ref().expect("cost");
        assert_eq!((cost.used, cost.limit), (Some(120.0), Some(100.0)));
        assert_eq!(cost.period, None);
        let resets = usage.codex_reset_credits.as_ref().expect("resets");
        assert_eq!(resets.available_count, Some(2));
        assert_eq!(resets.credits.len(), 1);
        assert_eq!(usage.details.len(), 1);
        assert_eq!(usage.details[0].rows.len(), 1);
        assert_eq!(usage.login_method, None);
        assert_eq!(
            usage
                .identity
                .as_ref()
                .and_then(|i| i.login_method.as_deref()),
            Some("Pro")
        );
    }

    #[test]
    fn unwrap_cache_transport_leaves_bare_array_unchanged() {
        let bytes = br#"[{"provider":"codex"}]"#.to_vec();
        let transport = unwrap_cache_transport(bytes.clone());
        assert_eq!(transport.payload, bytes);
        assert_eq!(transport.source, "unknown");
    }

    #[test]
    fn unwrap_cache_transport_degrades_missing_source_to_unknown() {
        let bytes = br#"{"schema":"showy-quota/cache@1","providers":[1,2]}"#.to_vec();
        let transport = unwrap_cache_transport(bytes);
        assert_eq!(transport.payload, b"[1,2]".to_vec());
        assert_eq!(transport.source, "unknown");
    }

    #[test]
    fn unwrap_cache_transport_degrades_null_source_to_unknown() {
        let bytes = br#"{"source":null,"providers":[1,2]}"#.to_vec();
        let transport = unwrap_cache_transport(bytes);
        assert_eq!(transport.payload, b"[1,2]".to_vec());
        assert_eq!(transport.source, "unknown");
    }

    #[test]
    fn unwrap_cache_transport_degrades_non_string_source_to_unknown() {
        let bytes = br#"{"source":42,"providers":[1,2]}"#.to_vec();
        let transport = unwrap_cache_transport(bytes);
        assert_eq!(transport.payload, b"[1,2]".to_vec());
        assert_eq!(transport.source, "unknown");
    }

    #[test]
    fn unwrap_cache_transport_malformed_object_degrades_without_panicking() {
        // No `providers` field at all: not a well-formed envelope.
        let bytes = br#"{"schema":"showy-quota/cache@1","source":"cli"}"#.to_vec();
        let transport = unwrap_cache_transport(bytes.clone());
        assert_eq!(
            transport.payload, bytes,
            "malformed envelope must degrade to original bytes"
        );
        assert_eq!(transport.source, "unknown");

        // Truncated/invalid JSON object must not panic either.
        let truncated = br#"{"providers":[1,2"#.to_vec();
        let transport = unwrap_cache_transport(truncated.clone());
        assert_eq!(transport.payload, truncated);
        assert_eq!(transport.source, "unknown");
    }

    #[test]
    fn unwrap_cache_transport_tolerates_leading_whitespace() {
        let envelope_bytes = b"  \n\t{\"source\":\"serve\",\"providers\":[9]}".to_vec();
        let transport = unwrap_cache_transport(envelope_bytes);
        assert_eq!(transport.payload, b"[9]".to_vec());
        assert_eq!(transport.source, "serve");

        let array_bytes = b"   [9]".to_vec();
        let transport = unwrap_cache_transport(array_bytes.clone());
        assert_eq!(transport.payload, array_bytes);
        assert_eq!(transport.source, "unknown");
    }

    #[test]
    fn unwrap_cache_transport_respects_oversize_ceiling() {
        let oversize = vec![b' '; MAX_USAGE_JSON_BYTES + 1];
        let transport = unwrap_cache_transport(oversize.clone());
        assert_eq!(transport.payload, oversize);
        assert_eq!(transport.source, "unknown");
    }
}
