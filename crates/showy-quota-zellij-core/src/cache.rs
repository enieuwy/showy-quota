use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::codexbar::{ProviderCacheMeta, MAX_USAGE_JSON_BYTES};

pub const MISSING_AGE_SECONDS: i64 = 999_999_999;
const DEFAULT_REFRESH_SECONDS: i64 = 120;
const DEFAULT_CLI_TIMEOUT_SECONDS: i64 = 20;
const DEFAULT_LOCK_WAIT_TENTHS: i64 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheFreshness {
    pub age_seconds: i64,
    pub stale: bool,
    pub source: String,
    pub degraded_cli: bool,
    /// One entry per provider the envelope described. Empty for a legacy
    /// `cache@1` envelope or a bare array, in which case every provider is
    /// exactly as fresh as the file.
    pub providers: Vec<ProviderFreshness>,
}

/// How old one provider's slice is, independent of the cache file's mtime.
///
/// The fetcher carries a provider forward from the previous cache when its
/// own refresh fails, so the file mtime describes the publish, not the
/// record. Without this the strip paints a week-old slice with the same
/// confidence as one fetched a second ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFreshness {
    pub provider: String,
    pub source: String,
    pub updated_at: Option<i64>,
    pub age_seconds: i64,
    pub stale: bool,
}

/// Freshness facts with an explicitly unknown age for payload-only callers.
#[derive(Clone, serde::Serialize)]
pub(crate) struct SliceFreshness {
    pub(crate) source: String,
    #[serde(rename = "updatedAt")]
    pub(crate) updated_at: Option<i64>,
    #[serde(rename = "ageSeconds")]
    pub(crate) age_seconds: Option<i64>,
    pub(crate) stale: bool,
}

pub(crate) fn is_stale(age: Option<i64>, stale_after: i64) -> bool {
    age.is_some_and(|age| age > stale_after)
}

pub(crate) fn slice_freshness(
    source: &str,
    entry: Option<&ProviderCacheMeta>,
    file_age: Option<i64>,
    now_epoch: i64,
    stale_after: i64,
) -> SliceFreshness {
    let updated_at = entry.and_then(|meta| meta.updated_at);
    let age_seconds = updated_at
        .map(|epoch| age_seconds(now_epoch, Some(epoch)))
        .or(file_age);
    SliceFreshness {
        source: entry.map_or_else(|| source.to_owned(), |meta| meta.source.clone()),
        updated_at,
        age_seconds,
        stale: is_stale(age_seconds, stale_after),
    }
}

/// Tri-state override shared by cache readers and state. The caller chooses
/// whether the envelope source represents a visible row.
pub(crate) fn degraded_cli(override_value: Option<&str>, derived: impl FnOnce() -> bool) -> bool {
    match override_value {
        Some("1") => true,
        Some(value) if !value.is_empty() => false,
        _ => derived(),
    }
}

impl CacheFreshness {
    /// Providers whose own slice crossed the stale horizon. Empty when the
    /// whole cache is stale: the strip already says so once, and repeating it
    /// per chunk adds no information.
    pub fn stale_providers(&self) -> Vec<String> {
        if self.stale {
            return Vec::new();
        }
        self.providers
            .iter()
            .filter(|provider| provider.stale)
            .map(|provider| provider.provider.clone())
            .collect()
    }
}

#[derive(Debug)]
pub struct CacheSnapshot {
    pub payload: Vec<u8>,
    pub freshness: CacheFreshness,
}

#[derive(Debug)]
pub struct CacheReadError {
    path: PathBuf,
    source: io::Error,
}

impl CacheReadError {
    pub fn for_path(path: PathBuf, source: io::Error) -> Self {
        Self { path, source }
    }
}

impl fmt::Display for CacheReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "failed to read cache payload {}: {}",
            self.path.display(),
            self.source
        )
    }
}

impl std::error::Error for CacheReadError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachePaths {
    pub usage_file: PathBuf,
}

pub fn read_cache_from_env(now_epoch: i64) -> Result<CacheSnapshot, CacheReadError> {
    let (transport, mtime_epoch) = read_cache_transport_from_env()?;
    let freshness = freshness_from_parts(
        mtime_epoch,
        now_epoch,
        stale_after_seconds_from_env(),
        transport.source,
        env::var("SHOWY_QUOTA_DEGRADED_CLI").ok(),
        &transport.provider_meta,
    );
    Ok(CacheSnapshot {
        payload: transport.payload,
        freshness,
    })
}

/// Read the transport without imposing a surface's freshness policy.
pub(crate) fn read_cache_transport_from_env(
) -> Result<(crate::codexbar::CacheTransport, Option<i64>), CacheReadError> {
    let paths = cache_paths_from_env();
    // Payload and source share one atomic publish; never read metadata from
    // a separate file that could belong to another generation.
    let (raw, mtime_epoch) =
        read_usage_payload(&paths.usage_file).map_err(|source| CacheReadError {
            path: paths.usage_file,
            source,
        })?;
    Ok((crate::codexbar::unwrap_cache_transport(raw), mtime_epoch))
}

fn read_usage_payload(path: &PathBuf) -> io::Result<(Vec<u8>, Option<i64>)> {
    let file = fs::File::open(path)?;
    let mtime_epoch = file
        .metadata()
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .map(system_time_epoch);
    let payload = read_bounded_payload(file)?;
    Ok((payload, mtime_epoch))
}

fn read_bounded_payload(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut payload = Vec::new();
    reader
        .take((MAX_USAGE_JSON_BYTES + 1) as u64)
        .read_to_end(&mut payload)?;
    if payload.len() > MAX_USAGE_JSON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "CodexBar usage payload exceeds size cap",
        ));
    }
    Ok(payload)
}

pub fn cache_paths_from_env() -> CachePaths {
    let cache_dir = env_nonempty("SHOWY_QUOTA_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(default_cache_dir);
    let usage_file = env_nonempty("SHOWY_QUOTA_USAGE_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir.join("usage.json"));
    CachePaths { usage_file }
}

pub fn freshness_for_paths(paths: &CachePaths, now_epoch: i64, source: String) -> CacheFreshness {
    let mtime_epoch = fs::metadata(&paths.usage_file)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .map(system_time_epoch);
    freshness_from_parts(
        mtime_epoch,
        now_epoch,
        stale_after_seconds_from_env(),
        source,
        env::var("SHOWY_QUOTA_DEGRADED_CLI").ok(),
        &[],
    )
}

pub fn freshness_from_parts(
    mtime_epoch: Option<i64>,
    now_epoch: i64,
    stale_after_seconds: i64,
    source: String,
    degraded_cli_env: Option<String>,
    provider_meta: &[ProviderCacheMeta],
) -> CacheFreshness {
    freshness_from_parts_filtered(
        mtime_epoch,
        now_epoch,
        stale_after_seconds,
        source,
        degraded_cli_env,
        provider_meta,
        None,
    )
}

/// [`freshness_from_parts`] restricted to the providers the caller actually
/// renders. Provider metadata describes the whole envelope, but the degraded
/// marker answers "is a CLI-sourced slice visible": a CLI entry the
/// allow/exclude lists removed must not paint the marker, and an entry for a
/// provider absent from the payload must not either. Pass the rendered
/// provider ids (post-validation, post-filter); `None` keeps the legacy
/// whole-envelope behaviour for callers with no payload view.
pub fn freshness_from_parts_filtered(
    mtime_epoch: Option<i64>,
    now_epoch: i64,
    stale_after_seconds: i64,
    source: String,
    degraded_cli_env: Option<String>,
    provider_meta: &[ProviderCacheMeta],
    visible_providers: Option<&[String]>,
) -> CacheFreshness {
    let file_age_seconds = age_seconds(now_epoch, mtime_epoch);
    let stale_after = stale_after_seconds;
    let stale = is_stale(Some(file_age_seconds), stale_after);
    // A provider with no recorded timestamp is as fresh as the file: a
    // legacy envelope must not invent per-provider staleness.
    let providers: Vec<ProviderFreshness> = provider_meta
        .iter()
        .map(|meta| {
            let facts = slice_freshness(
                &source,
                Some(meta),
                Some(file_age_seconds),
                now_epoch,
                stale_after,
            );
            ProviderFreshness {
                provider: meta.provider.clone(),
                source: facts.source,
                updated_at: facts.updated_at,
                age_seconds: facts
                    .age_seconds
                    .expect("cache file age always has a sentinel"),
                stale: facts.stale,
            }
        })
        .collect();
    // Tri-state, matching the shell driver: SHOWY_QUOTA_DEGRADED_CLI="1" forces
    // the marker on; any other non-empty value (e.g. "0") forces it off; unset
    // or empty derives it from the cache source. A two-state
    // `== Some("1") || source == "cli"` wrongly ignored the explicit "0" off.
    //
    // A serve publish that carried a provider forward from an earlier CLI
    // fallback labels the publish `serve` while one slice is still
    // CLI-sourced, so the per-provider sources decide too — but only for
    // slices the caller renders.
    let rendered_cli = |provider: &str| match visible_providers {
        Some(visible) => visible.iter().any(|name| name == provider),
        None => true,
    };
    let degraded_cli = degraded_cli(degraded_cli_env.as_deref(), || {
        source == "cli"
            || providers
                .iter()
                .any(|provider| provider.source == "cli" && rendered_cli(&provider.provider))
    });
    CacheFreshness {
        age_seconds: file_age_seconds,
        stale,
        source,
        degraded_cli,
        providers,
    }
}

pub fn age_seconds(now_epoch: i64, mtime_epoch: Option<i64>) -> i64 {
    let Some(mtime_epoch) = mtime_epoch else {
        return MISSING_AGE_SECONDS;
    };
    let diff = i128::from(now_epoch) - i128::from(mtime_epoch);
    diff.abs().min(i128::from(i64::MAX)) as i64
}

/// Cache age past which a surface reports stale data: two refresh intervals
/// plus one fetch. A healthy cycle lands at refresh + one surface tick + one
/// fetch, and the fetch was never budgeted: under load a CLI fetch that
/// normally takes 18 s ran over 60 s, pushed the cache past a bare
/// 2 x refresh, and greyed every unit while the fetch was still on its way.
/// The CLI timeout bounds one fetch (providers run in parallel).
pub fn stale_after_seconds(refresh_seconds: i64, cli_timeout_seconds: i64) -> i64 {
    refresh_seconds
        .saturating_mul(2)
        .saturating_add(cli_timeout_seconds)
}

pub fn stale_after_seconds_from_env() -> i64 {
    stale_after_seconds(refresh_seconds_from_env(), cli_timeout_seconds_from_env())
}

/// `SHOWY_QUOTA_REFRESH_SECONDS`, the fetcher's refresh interval.
pub fn refresh_seconds_from_env() -> i64 {
    env::var("SHOWY_QUOTA_REFRESH_SECONDS")
        .ok()
        .and_then(|value| parse_refresh_seconds(&value))
        .unwrap_or(DEFAULT_REFRESH_SECONDS)
}

/// Same parse as the fetcher's codexbar_cli_timeout_seconds: a non-number
/// or 0 takes the default, a value past 300 is capped at 300.
pub fn cli_timeout_seconds_from_env() -> i64 {
    env::var("SHOWY_QUOTA_CODEXBAR_CLI_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| parse_refresh_seconds(&value))
        .filter(|value| *value > 0)
        .map_or(DEFAULT_CLI_TIMEOUT_SECONDS, |value| value.min(300))
}

/// Backstop for one `showy-quota refresh`: the fetcher's cache-lock wait
/// (`SHOWY_QUOTA_LOCK_WAIT_TENTHS`, default 100, capped 36000, as the
/// fetcher reads it), then up to four CLI runs, plus a minute of slack. A
/// surface that starts a refresh stops waiting after this many seconds.
pub fn refresh_timeout_seconds_from_env() -> i64 {
    let lock_wait_tenths = env::var("SHOWY_QUOTA_LOCK_WAIT_TENTHS")
        .ok()
        .and_then(|value| parse_refresh_seconds(&value))
        .unwrap_or(DEFAULT_LOCK_WAIT_TENTHS)
        .min(36_000);
    refresh_timeout_seconds(lock_wait_tenths, cli_timeout_seconds_from_env())
}

pub fn refresh_timeout_seconds(lock_wait_tenths: i64, cli_timeout_seconds: i64) -> i64 {
    (lock_wait_tenths + 9) / 10 + cli_timeout_seconds.saturating_mul(4) + 60
}

pub fn parse_refresh_seconds(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.len() > 18 || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

fn env_nonempty(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn default_cache_dir() -> PathBuf {
    if let Some(xdg) = env_nonempty("XDG_CACHE_HOME") {
        return PathBuf::from(xdg).join("showy-quota");
    }
    env_nonempty("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
        .join(".cache")
        .join("showy-quota")
}
pub fn system_time_epoch(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_secs().min(i64::MAX as u64) as i64,
        Err(err) => -(err.duration().as_secs().min(i64::MAX as u64) as i64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(provider: &str, source: &str, updated_at: Option<i64>) -> ProviderCacheMeta {
        ProviderCacheMeta {
            provider: provider.into(),
            source: source.into(),
            updated_at,
        }
    }

    #[test]
    fn freshness_matches_shell_age_stale_and_degraded_rules() {
        let fresh = freshness_from_parts(Some(1_000), 1_100, 120, "serve".into(), None, &[]);
        assert_eq!(fresh.age_seconds, 100);
        assert!(!fresh.stale);
        assert!(!fresh.degraded_cli);

        let boundary = freshness_from_parts(Some(1_000), 1_120, 120, "serve".into(), None, &[]);
        assert_eq!(boundary.age_seconds, 120);
        assert!(!boundary.stale);

        let stale = freshness_from_parts(Some(1_000), 1_121, 120, "serve".into(), None, &[]);
        assert_eq!(stale.age_seconds, 121);
        assert!(stale.stale);

        let future = freshness_from_parts(Some(1_300), 1_000, 240, "serve".into(), None, &[]);
        assert_eq!(future.age_seconds, 300);
        assert!(future.stale);

        let source_cli = freshness_from_parts(Some(1_000), 1_000, 240, "cli".into(), None, &[]);
        assert!(source_cli.degraded_cli);

        let env_cli = freshness_from_parts(
            Some(1_000),
            1_000,
            120,
            "serve".into(),
            Some("1".into()),
            &[],
        );
        assert!(env_cli.degraded_cli);

        // Tri-state override: an explicit non-"1" value forces the marker off
        // even when the source is cli (matches the shell's -z guard).
        let forced_off =
            freshness_from_parts(Some(1_000), 1_000, 240, "cli".into(), Some("0".into()), &[]);
        assert!(!forced_off.degraded_cli);
        let empty_derives = freshness_from_parts(
            Some(1_000),
            1_000,
            120,
            "cli".into(),
            Some(String::new()),
            &[],
        );
        assert!(empty_derives.degraded_cli);
    }

    #[test]
    fn carried_forward_provider_is_stale_inside_a_fresh_cache() {
        // The file was published a second ago, but `claude`'s slice was
        // carried forward from a fetch 10 minutes back: the strip must mark
        // that one chunk and leave the rest alone.
        let freshness = freshness_from_parts(
            Some(1_999),
            2_000,
            60,
            "cli".into(),
            None,
            &[
                meta("codex", "cli", Some(2_000)),
                meta("claude", "cli", Some(1_400)),
            ],
        );
        assert!(!freshness.stale, "the cache itself just refreshed");
        assert_eq!(freshness.stale_providers(), vec![String::from("claude")]);
        let claude = &freshness.providers[1];
        assert_eq!(claude.age_seconds, 600);
        assert!(claude.stale);
        assert!(!freshness.providers[0].stale);
    }

    #[test]
    fn whole_cache_staleness_suppresses_per_provider_markers() {
        let freshness = freshness_from_parts(
            Some(1_000),
            2_000,
            60,
            "cli".into(),
            None,
            &[meta("codex", "cli", Some(1_000))],
        );
        assert!(freshness.stale);
        assert!(
            freshness.stale_providers().is_empty(),
            "the strip already carries one stale marker"
        );
    }

    #[test]
    fn provider_without_timestamp_inherits_file_freshness() {
        let freshness = freshness_from_parts(
            Some(1_900),
            2_000,
            120,
            "serve".into(),
            None,
            &[meta("codex", "serve", None)],
        );
        assert_eq!(freshness.providers[0].age_seconds, 100);
        assert!(!freshness.providers[0].stale);
    }

    #[test]
    fn cli_sourced_slice_degrades_a_serve_publish() {
        let freshness = freshness_from_parts(
            Some(2_000),
            2_000,
            60,
            "serve".into(),
            None,
            &[
                meta("codex", "serve", Some(2_000)),
                meta("claude", "cli", Some(2_000)),
            ],
        );
        assert!(freshness.degraded_cli);
    }

    #[test]
    fn filtered_out_cli_slice_does_not_degrade_visible_serve_rows() {
        // The marker answers "is a CLI-sourced slice visible": a CLI entry
        // the allow-list removed, or an entry for a provider absent from the
        // payload, must not paint it.
        let meta = [
            meta("codex", "serve", Some(2_000)),
            meta("claude", "cli", Some(2_000)),
            meta("ghost", "cli", Some(2_000)),
        ];
        let filtered = freshness_from_parts_filtered(
            Some(2_000),
            2_000,
            60,
            "serve".into(),
            None,
            &meta,
            Some(&[String::from("codex")]),
        );
        assert!(!filtered.degraded_cli);
        let unfiltered = freshness_from_parts(Some(2_000), 2_000, 60, "serve".into(), None, &meta);
        assert!(unfiltered.degraded_cli);
    }

    #[test]
    fn bounded_payload_reader_rejects_oversize_input() {
        let payload = vec![b' '; MAX_USAGE_JSON_BYTES + 1];
        let error = read_bounded_payload(std::io::Cursor::new(payload))
            .expect_err("oversize payload must fail");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn missing_mtime_uses_shell_sentinel() {
        let freshness = freshness_from_parts(None, 1_000, 120, "unknown".into(), None, &[]);
        assert_eq!(freshness.age_seconds, MISSING_AGE_SECONDS);
        assert!(freshness.stale);
        assert!(!freshness.degraded_cli);
    }

    #[test]
    fn refresh_seconds_parse_is_defensive() {
        assert_eq!(parse_refresh_seconds("0"), Some(0));
        assert_eq!(parse_refresh_seconds("120"), Some(120));
        assert_eq!(parse_refresh_seconds("000120"), Some(120));
        assert_eq!(parse_refresh_seconds(""), None);
        assert_eq!(parse_refresh_seconds("12x"), None);
        assert_eq!(parse_refresh_seconds("1234567890123456789"), None);
    }

    #[test]
    fn stale_limit_leaves_room_for_one_fetch() {
        // 120 s refresh, 45 s CLI timeout: a 60 s tick plus a 64 s fetch
        // lands at 244 s, which must still read as fresh.
        let limit = stale_after_seconds(120, 45);
        assert_eq!(limit, 285);
        let slow_cycle = freshness_from_parts(Some(1_000), 1_244, limit, "cli".into(), None, &[]);
        assert!(!slow_cycle.stale);
        assert_eq!(stale_after_seconds(120, 20), 260);
    }

    fn env_test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
            std::sync::LazyLock::new(|| std::sync::Mutex::new(()));
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn unique_temp_cache_dir(label: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "showy-quota-cache-test-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp cache dir");
        dir
    }

    #[test]
    fn read_cache_from_env_reports_envelope_source() {
        let _guard = env_test_lock();
        let dir = unique_temp_cache_dir("envelope");
        fs::write(
            dir.join("usage.json"),
            br#"{"schema":"showy-quota/cache@1","source":"serve","providers":[{"provider":"codex"}]}"#,
        )
        .expect("write envelope cache file");
        env::set_var("SHOWY_QUOTA_CACHE_DIR", &dir);
        env::remove_var("SHOWY_QUOTA_USAGE_FILE");
        let snapshot = read_cache_from_env(1_000);
        env::remove_var("SHOWY_QUOTA_CACHE_DIR");
        fs::remove_dir_all(&dir).ok();
        let snapshot = snapshot.expect("read envelope cache");
        assert_eq!(snapshot.freshness.source, "serve");
        assert_eq!(snapshot.payload, br#"[{"provider":"codex"}]"#.to_vec());
    }

    #[test]
    fn read_cache_from_env_legacy_bare_array_reports_unknown_source() {
        let _guard = env_test_lock();
        let dir = unique_temp_cache_dir("legacy-array");
        fs::write(dir.join("usage.json"), br#"[{"provider":"codex"}]"#)
            .expect("write legacy cache file");
        env::set_var("SHOWY_QUOTA_CACHE_DIR", &dir);
        env::remove_var("SHOWY_QUOTA_USAGE_FILE");
        let snapshot = read_cache_from_env(1_000);
        env::remove_var("SHOWY_QUOTA_CACHE_DIR");
        fs::remove_dir_all(&dir).ok();
        let snapshot = snapshot.expect("read legacy cache");
        assert_eq!(snapshot.freshness.source, "unknown");
        assert_eq!(snapshot.payload, br#"[{"provider":"codex"}]"#.to_vec());
    }
}
