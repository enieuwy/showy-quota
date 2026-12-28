use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use showy_quota_zellij_core::{render_tmux, render_zellij, RenderConfig, RenderOptions};

#[derive(Debug, Clone, Copy)]
enum Format {
    Zellij,
    Tmux,
}

impl Format {
    fn as_arg(self) -> &'static str {
        match self {
            Format::Zellij => "zellij",
            Format::Tmux => "tmux",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Case {
    name: &'static str,
    fixture: &'static str,
    format: Format,
    color: bool,
    now_epoch: i64,
    stale: bool,
    degraded_cli: bool,
    json_stdin: bool,
    env: &'static [(&'static str, &'static str)],
    configure: fn(&mut RenderConfig),
}

#[test]
fn render_cli_matches_in_process_renderer() {
    let cases = [
        Case {
            name: "mixed default color",
            fixture: "codexbar-mixed.json",
            format: Format::Zellij,
            color: true,
            now_epoch: 4_070_908_800,
            stale: false,
            degraded_cli: false,
            json_stdin: true,
            env: &[],
            configure: |_| {},
        },
        Case {
            name: "antigravity quad mono4 color",
            fixture: "codexbar-antigravity-quad.json",
            format: Format::Zellij,
            color: true,
            now_epoch: 4_070_908_800,
            stale: false,
            degraded_cli: false,
            json_stdin: true,
            env: &[
                ("SHOWY_QUOTA_TERMINAL_BAR_MODE", "mono4"),
                ("SHOWY_QUOTA_ZELLIJ_BAR_WIDTH", "12"),
            ],
            configure: |config| {
                config.terminal_bar_mode = "mono4".into();
                config.zellij_bar_width = 12;
            },
        },
        Case {
            name: "antigravity quad dual2 no color",
            fixture: "codexbar-antigravity-quad.json",
            format: Format::Zellij,
            color: false,
            now_epoch: 4_070_908_800,
            stale: false,
            degraded_cli: false,
            json_stdin: true,
            env: &[
                ("SHOWY_QUOTA_TERMINAL_BAR_MODE", "dual2"),
                ("SHOWY_QUOTA_ZELLIJ_BAR_WIDTH", "12"),
            ],
            configure: |config| {
                config.terminal_bar_mode = "dual2".into();
                config.zellij_bar_width = 12;
            },
        },
        Case {
            name: "stale mixed color",
            fixture: "codexbar-mixed.json",
            format: Format::Zellij,
            color: true,
            now_epoch: 4_070_928_480,
            stale: true,
            degraded_cli: false,
            json_stdin: true,
            env: &[],
            configure: |_| {},
        },
        Case {
            name: "degraded mixed no color",
            fixture: "codexbar-mixed.json",
            format: Format::Zellij,
            color: false,
            now_epoch: 4_070_908_800,
            stale: false,
            degraded_cli: true,
            json_stdin: true,
            env: &[],
            configure: |_| {},
        },
        Case {
            name: "tmux mixed custom width",
            fixture: "codexbar-mixed.json",
            format: Format::Tmux,
            color: true,
            now_epoch: 4_070_908_800,
            stale: false,
            degraded_cli: false,
            json_stdin: false,
            env: &[("SHOWY_QUOTA_TMUX_BAR_WIDTH", "9")],
            configure: |config| {
                config.tmux_bar_width = Some(9);
            },
        },
    ];

    for case in cases {
        assert_cli_case(case);
    }
}

fn assert_cli_case(case: Case) {
    let root = repo_root();
    let fixture = root.join("test/fixtures").join(case.fixture);
    let payload = std::fs::read(&fixture).expect("fixture readable");

    let mut config = RenderConfig::default();
    (case.configure)(&mut config);
    let options = RenderOptions {
        color: case.color,
        stale: case.stale,
        degraded_cli: case.degraded_cli,
        now_epoch: case.now_epoch,
        freshness: None,
        stale_providers: &[],
    };
    let expected = match case.format {
        Format::Zellij => render_zellij(&payload, &config, options),
        Format::Tmux => render_tmux(&payload, &config, options),
    }
    .unwrap_or_else(|_| panic!("in-process render failed for {}", case.name));

    let mut command = Command::new(renderer_bin(&root));
    command
        .env_clear()
        .env("SHOWY_QUOTA_NOW_EPOCH", case.now_epoch.to_string());
    if case.color {
        command.env("SHOWY_QUOTA_FORCE_COLOR", "1");
    } else {
        command
            .env("NO_COLOR", "1")
            .env("SHOWY_QUOTA_FORCE_COLOR", "0");
    }
    for (key, value) in case.env {
        command.env(key, value);
    }

    command
        .arg("--format")
        .arg(case.format.as_arg())
        .arg("--json");
    if case.json_stdin {
        command.arg("-");
    } else {
        command.arg(&fixture);
    }
    if case.stale {
        command.arg("--stale");
    }
    if case.degraded_cli {
        command.arg("--degraded-cli");
    }

    let output = if case.json_stdin {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|err| panic!("spawn renderer for {}: {err}", case.name));
        child
            .stdin
            .as_mut()
            .expect("stdin piped")
            .write_all(&payload)
            .unwrap_or_else(|err| panic!("write renderer stdin for {}: {err}", case.name));
        child
            .wait_with_output()
            .unwrap_or_else(|err| panic!("wait renderer for {}: {err}", case.name))
    } else {
        command
            .output()
            .unwrap_or_else(|err| panic!("run renderer for {}: {err}", case.name))
    };

    assert!(
        output.status.success(),
        "renderer failed for {}: {}",
        case.name,
        String::from_utf8_lossy(&output.stderr)
    );
    let actual = String::from_utf8(output.stdout).expect("renderer stdout utf8");
    assert_eq!(actual, expected, "{}", case.name);
}

fn renderer_bin(root: &Path) -> PathBuf {
    if let Some(path) = option_env!("CARGO_BIN_EXE_showy-quota-render") {
        return PathBuf::from(path);
    }
    if let Ok(path) = std::env::var("CARGO_BIN_EXE_showy-quota-render") {
        return PathBuf::from(path);
    }

    let exe = format!("showy-quota-render{}", std::env::consts::EXE_SUFFIX);
    for profile in ["debug", "release"] {
        let path = root.join("target").join(profile).join(&exe);
        if path.is_file() {
            return path;
        }
    }
    panic!(
        "showy-quota-render binary not found; expected Cargo to provide CARGO_BIN_EXE_showy-quota-render"
    );
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "showy-quota-{label}-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cli_output(command: &mut Command) -> String {
    let output = command.output().expect("renderer runs");
    assert!(
        output.status.success(),
        "renderer failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("renderer stdout utf8")
}

#[test]
fn invalid_arguments_fail_before_reading_input() {
    let bin = renderer_bin(&repo_root());
    for args in [
        &["--emit", "pick", "--provider", ", ,"][..],
        &["--join", " ", "--emit", "prompt"],
        &["--window", "worst"],
        &["--min-remaining", "0"],
        &["--pick-format", "id"],
    ] {
        let output = Command::new(&bin).env_clear().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn invalid_utf8_arguments_report_a_usage_error() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let output = Command::new(renderer_bin(&repo_root()))
        .env_clear()
        .arg("--provider")
        .arg(OsStr::from_bytes(b"\xff"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("UTF-8"));
}

fn assert_frame_acknowledgment(body: &str) {
    let dir = TestDir::new(body);
    let input = dir.0.join("usage.json");
    let frame = dir.0.join("frame.txt");
    let pending = dir.0.join("frame.txt.pending");
    let render = || {
        let mut command = Command::new(renderer_bin(&repo_root()));
        command
            .env_clear()
            .env("SHOWY_QUOTA_NOW_EPOCH", "4070908800")
            .env("SHOWY_QUOTA_SKETCHYBAR_BODY", body)
            .args(["--emit", "sketchybar-frame", "--assume-declared", "--json"])
            .arg(&input)
            .arg("--frame")
            .arg(&frame);
        cli_output(&mut command)
    };
    let ack = || {
        cli_output(
            Command::new(renderer_bin(&repo_root()))
                .env_clear()
                .args(["--emit", "sketchybar-ack", "--frame"])
                .arg(&frame),
        )
    };
    let set = |wire: &str| {
        wire.lines()
            .find(|line| *line == "set" || line.starts_with("set\u{1f}"))
            .expect("set record")
            .to_owned()
    };

    std::fs::write(
        &input,
        br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}}}]"#,
    )
    .unwrap();
    assert!(set(&render()).contains("--set"));
    assert!(
        !frame.exists(),
        "rendering must not acknowledge the first frame"
    );
    let first_frame = std::fs::read(&pending).unwrap();
    assert_eq!(ack(), "");
    assert_eq!(std::fs::read(&frame).unwrap(), first_frame);
    assert!(!pending.exists());
    assert_eq!(set(&render()), "set");

    std::fs::write(
        &input,
        br#"[{"provider":"codex","usage":{"primary":{"usedPercent":90}}}]"#,
    )
    .unwrap();
    let changed = set(&render());
    assert!(changed.contains("--set"));
    let changed_frame = std::fs::read(&pending).unwrap();
    assert_ne!(changed_frame, first_frame);
    assert_eq!(std::fs::read(&frame).unwrap(), first_frame);
    // A failed send, or a crash before sending, never runs ack. The next
    // identical tick must therefore repeat the changed arguments.
    assert_eq!(set(&render()), changed);
    assert_eq!(std::fs::read(&frame).unwrap(), first_frame);
    assert_eq!(ack(), "");
    assert_eq!(std::fs::read(&frame).unwrap(), changed_frame);
    assert_eq!(set(&render()), "set");
}

#[test]
fn rows_frame_resends_until_successful_send_is_acknowledged() {
    assert_frame_acknowledgment("rows");
}

#[test]
fn ring_frame_resends_until_successful_send_is_acknowledged() {
    assert_frame_acknowledgment("ring");
}

#[test]
fn frame_ack_without_pending_preserves_acknowledged_state() {
    let dir = TestDir::new("missing-pending");
    let frame = dir.0.join("frame.txt");
    std::fs::write(&frame, "previous frame\n").unwrap();
    let output = Command::new(renderer_bin(&repo_root()))
        .env_clear()
        .args(["--emit", "sketchybar-ack", "--frame"])
        .arg(&frame)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(&frame).unwrap(), "previous frame\n");
}

#[test]
fn cached_prompt_marks_the_selected_carried_forward_provider_stale() {
    let dir = TestDir::new("stale-prompt");
    let input = dir.0.join("usage.json");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let envelope = serde_json::json!({
        "schema": "showy-quota/cache@2",
        "source": "serve",
        "providers": [
            {"provider": "codex", "usage": {"primary": {"usedPercent": 90}}},
            {"provider": "claude", "usage": {"primary": {"usedPercent": 10}}}
        ],
        "providerMeta": {
            "codex": {"source": "serve", "updatedAt": now - 1000},
            "claude": {"source": "serve", "updatedAt": now}
        }
    });
    std::fs::write(&input, serde_json::to_vec(&envelope).unwrap()).unwrap();
    for (provider, format, expected) in [
        (None, None, "CX 90% ⚠\n"),
        (Some("claude"), None, "CL 10%\n"),
        (None, Some("{provider}{stale}"), "codex ⚠\n"),
        (Some("claude"), Some("{provider}{stale}"), "claude\n"),
    ] {
        let mut command = Command::new(renderer_bin(&repo_root()));
        command
            .env_clear()
            .env("SHOWY_QUOTA_NOW_EPOCH", now.to_string())
            .env("SHOWY_QUOTA_USAGE_FILE", &input)
            .args(["--emit", "prompt", "--from-cache"]);
        if let Some(provider) = provider {
            command.args(["--provider", provider]);
        }
        if let Some(format) = format {
            command.args(["--format", format]);
        }
        assert_eq!(cli_output(&mut command), expected);
    }
}

#[test]
fn a_clock_only_reset_uses_the_repeated_hour_when_clocks_go_back() {
    // US Eastern on 2026-11-01: 01:00-01:59 happens twice, first in EDT, then
    // in EST. The host zone needs its own process, hence the binary.
    let dir = TestDir::new("clock-change");
    let input = dir.0.join("usage.json");
    let minutes = |now: &str, description: &str| {
        let payload = serde_json::json!([{"provider": "codex", "usage": {"primary":
            {"usedPercent": 40, "windowMinutes": 300, "resetDescription": description}}}]);
        std::fs::write(&input, payload.to_string()).unwrap();
        let output = cli_output(
            Command::new(renderer_bin(&repo_root()))
                .env_clear()
                .env("TZ", "EST5EDT,M3.2.0,M11.1.0")
                .env("SHOWY_QUOTA_NOW_EPOCH", now)
                .args(["--emit", "metrics", "--json"])
                .arg(&input),
        );
        let metrics: serde_json::Value = serde_json::from_str(&output).expect("metrics json");
        metrics[0]["windows"]["primary"]["minutesUntilReset"].clone()
    };
    let (edt_0145, est_0120) = ("1793511900", "1793514000");
    // Still ahead in EDT: the first occurrence.
    assert_eq!(minutes(edt_0145, "Resets 1:50 AM"), 5);
    // Past in EDT: the same clock time comes again in EST.
    assert_eq!(minutes(edt_0145, "Resets 1:30 AM"), 45);
    // Second hour: ahead, then past for good and so tomorrow.
    assert_eq!(minutes(est_0120, "Resets 1:30 AM"), 10);
    assert_eq!(minutes(est_0120, "Resets 1:10 AM"), 24 * 60 - 10);
}

#[test]
fn state_from_missing_cache_reports_unavailable() {
    let dir = TestDir::new("state-missing");
    let output = cli_output(
        Command::new(renderer_bin(&repo_root()))
            .env_clear()
            .env("SHOWY_QUOTA_NOW_EPOCH", "4070908800")
            .env("SHOWY_QUOTA_USAGE_FILE", dir.0.join("usage.json"))
            .args(["--emit", "state", "--from-cache"]),
    );
    let state: serde_json::Value = serde_json::from_str(&output).expect("state json");
    assert_eq!(state["schemaVersion"], 1);
    assert_eq!(state["available"], false);
    assert_eq!(state["emptyReason"], "unavailable");
    assert!(state["cacheAgeSeconds"].is_null());
    assert_eq!(state["providerMetrics"], serde_json::json!([]));
    assert_eq!(state["presentation"]["providers"], serde_json::json!([]));
    assert_eq!(state["presentation"]["rings"], serde_json::json!([]));
    assert_eq!(
        state["presentation"]["usageFile"],
        &*dir.0.join("usage.json").to_string_lossy()
    );
}

#[test]
fn state_from_cache_reads_envelope_freshness_and_presentation() {
    let dir = TestDir::new("state-cache");
    let input = dir.0.join("usage.json");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let envelope = serde_json::json!({
        "schema": "showy-quota/cache@2",
        "source": "serve",
        "providers": [
            {"provider": "codex", "usage": {"primary": {"usedPercent": 90, "windowMinutes": 300}}},
            {"provider": "claude", "usage": {"primary": {"usedPercent": 10, "windowMinutes": 300}}}
        ],
        "providerMeta": {
            "codex": {"source": "cli", "updatedAt": now - 1000},
            "claude": {"source": "serve", "updatedAt": now}
        }
    });
    std::fs::write(&input, serde_json::to_vec(&envelope).unwrap()).unwrap();
    let output = cli_output(
        Command::new(renderer_bin(&repo_root()))
            .env_clear()
            .env("SHOWY_QUOTA_NOW_EPOCH", now.to_string())
            .env("SHOWY_QUOTA_USAGE_FILE", &input)
            .env("SHOWY_QUOTA_CONFIG_LOADED", "1")
            .args(["--emit", "state", "--from-cache"]),
    );
    let state: serde_json::Value = serde_json::from_str(&output).expect("state json");
    assert_eq!(state["available"], true);
    assert_eq!(state["stale"], false);
    assert_eq!(state["cache"]["source"], "serve");
    assert_eq!(state["cache"]["degraded"], true, "a CLI slice is visible");
    assert_eq!(state["providerFreshness"]["codex"]["stale"], true);
    assert_eq!(state["providerFreshness"]["claude"]["stale"], false);
    assert_eq!(state["presentation"]["configLoaded"], true);
    let providers = state["presentation"]["providers"]
        .as_array()
        .expect("providers");
    let codex = providers
        .iter()
        .find(|p| p["id"] == "codex")
        .expect("codex");
    let claude = providers
        .iter()
        .find(|p| p["id"] == "claude")
        .expect("claude");
    assert_eq!(codex["state"], "stale");
    assert_eq!(codex["source"], "cli");
    assert_eq!(claude["state"], "fresh");
    assert_eq!(claude["quotaRank"], 1);
    assert_eq!(claude["windows"][0]["label"], "5-hour");
    // The ring strip's units come from the same cache read: the stale
    // slice is stale-marked, the fresh one is not.
    let rings = state["presentation"]["rings"].as_array().expect("rings");
    let ring = |unit: &str| {
        rings
            .iter()
            .find(|ring| ring["unit"] == unit)
            .unwrap_or_else(|| panic!("no ring {unit}"))
    };
    assert_eq!(ring("codex")["staleMark"], true);
    assert_eq!(ring("codex")["ring"]["severity"], "bad");
    assert_eq!(ring("claude")["stale"], false);
    assert_eq!(ring("claude")["ring"]["remainingPercent"], 90);
}

#[test]
fn state_from_cache_applies_the_fetcher_cache_rule() {
    let dir = TestDir::new("state-validity");
    let input = dir.0.join("usage.json");
    for (payload, available, providers) in [
        (
            r#"[{"provider":"gemini","usage":3}]"#,
            false,
            serde_json::json!([]),
        ),
        ("[null]", false, serde_json::json!([])),
        ("[]", true, serde_json::json!([])),
        (
            r#"[null,{"provider":"gemini","usage":3},{"provider":"codex","usage":{"primary":{"usedPercent":40}}}]"#,
            true,
            serde_json::json!(["codex"]),
        ),
    ] {
        std::fs::write(&input, payload).unwrap();
        let output = cli_output(
            Command::new(renderer_bin(&repo_root()))
                .env_clear()
                .env("SHOWY_QUOTA_NOW_EPOCH", "4070908800")
                .env("SHOWY_QUOTA_USAGE_FILE", &input)
                .args(["--emit", "state", "--from-cache"]),
        );
        let state: serde_json::Value = serde_json::from_str(&output).expect("state json");
        assert_eq!(state["available"], available, "{payload}");
        assert_eq!(state["providers"], providers, "{payload}");
        if !available {
            assert_eq!(state["emptyReason"], "unavailable", "{payload}");
        }
    }
}

#[test]
fn state_flags_force_stale_and_degraded_on_a_fresh_cache() {
    let dir = TestDir::new("state-flags");
    let input = dir.0.join("usage.json");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let envelope = serde_json::json!({
        "schema": "showy-quota/cache@2",
        "source": "serve",
        "providers": [{"provider": "codex", "usage": {"primary": {"usedPercent": 40}}}],
        "providerMeta": {"codex": {"source": "serve", "updatedAt": now}}
    });
    std::fs::write(&input, serde_json::to_vec(&envelope).unwrap()).unwrap();
    let run = |flags: &[&str]| -> serde_json::Value {
        let output = cli_output(
            Command::new(renderer_bin(&repo_root()))
                .env_clear()
                .env("SHOWY_QUOTA_NOW_EPOCH", now.to_string())
                .env("SHOWY_QUOTA_USAGE_FILE", &input)
                .args(["--emit", "state", "--from-cache"])
                .args(flags),
        );
        serde_json::from_str(&output).expect("state json")
    };
    let plain = run(&[]);
    assert_eq!(plain["stale"], false);
    assert_eq!(plain["cache"]["degraded"], false);
    assert_eq!(plain["presentation"]["providers"][0]["state"], "fresh");
    assert_eq!(plain["presentation"]["providers"][0]["quotaRank"], 1);

    let forced = run(&["--stale", "--degraded-cli"]);
    assert_eq!(forced["stale"], true);
    assert_eq!(forced["cache"]["degraded"], true);
    assert_eq!(forced["providerFreshness"]["codex"]["stale"], false);
    assert_eq!(forced["presentation"]["providers"][0]["state"], "stale");
    assert!(forced["presentation"]["providers"][0]["quotaRank"].is_null());
}
