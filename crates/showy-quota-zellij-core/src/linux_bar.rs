//! Waybar and Polybar surfaces: the two native Linux desktop status bars.
//!
//! Both read the same filtered provider metrics every other surface reads, so
//! a Linux panel shows the same providers, the same worst window, and the same
//! severity band as the tmux strip or the Zellij pane. Only the transport
//! differs: Waybar consumes one JSON object per tick, Polybar consumes one
//! formatted line.
//!
//! The band travels as a CSS class (Waybar) or a foreground color (Polybar)
//! instead of an ANSI escape, because a desktop bar themes itself: a Waybar
//! user wants `#custom-showy-quota.bad { color: … }` in their own stylesheet,
//! not a hardcoded hex from this renderer.

use crate::config::RenderConfig;
use crate::metrics::{provider_metrics, ProviderMetric};
use crate::render::{format_countdown, RenderError};
use crate::sketchybar_frame::{
    click_command_is_safe, shell_quote, status_opens_page, status_url_is_openable,
};
use crate::template::{worst_window, Candidate, Template, TemplateScope};

/// Shown when no provider has a renderable window, matching the prompt and the
/// terminal strips' unknown segment.
const UNKNOWN_TEXT: &str = "AI ?";

#[derive(Debug, Clone, Copy)]
pub struct LinuxBarOptions<'a> {
    /// The whole cache crossed the stale horizon.
    pub stale: bool,
    /// The snapshot came from degraded CodexBar CLI fallback.
    pub degraded_cli: bool,
    /// Providers whose own carried-forward slice is stale inside an otherwise
    /// current cache.
    pub stale_providers: &'a [String],
}

impl LinuxBarOptions<'_> {
    fn stale_for(self, provider: &str) -> bool {
        self.stale || self.stale_providers.iter().any(|stale| stale == provider)
    }
}

/// `--emit waybar`: one Waybar custom-module object.
///
/// `text` is the template expanded per provider, `percentage` is the worst
/// window's used percent so Waybar's own `states` thresholds line up with the
/// band, `class` carries the band plus any stale/degraded markers, and
/// `tooltip` spells out every window.
pub fn emit_waybar(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    options: LinuxBarOptions<'_>,
    template: &Template<'_>,
) -> Result<String, RenderError> {
    let metrics = provider_metrics(payload, config, now_epoch)?;
    let worst = worst_candidate(&metrics);
    let stale = worst
        .as_ref()
        .is_some_and(|candidate| options.stale_for(candidate.provider))
        || (worst.is_none() && options.stale);
    let segments = provider_segments(&metrics, config, options, template);
    let text = if segments.is_empty() {
        String::from(UNKNOWN_TEXT)
    } else {
        segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join(&config.waybar_separator)
    };
    let band = worst
        .as_ref()
        .map_or("unknown", |candidate| candidate.severity.as_str());
    let mut classes = vec![band];
    if stale {
        classes.push("stale");
    }
    if options.degraded_cli {
        classes.push("degraded");
    }
    let object = serde_json::json!({
        "text": pango_escape(&text),
        "tooltip": pango_escape(&tooltip(&metrics, config, options)),
        "percentage": worst.as_ref().map_or(0, |candidate| candidate.used.clamp(0, 100)),
        "class": classes,
    });
    serde_json::to_string(&object).map_err(|_| RenderError::InvalidPayload)
}

/// `--emit polybar`: one Polybar `custom/script` line.
///
/// Each provider is wrapped in its own `%{F#…}` so a panel with several
/// providers shows per-provider bands, the way the terminal strip colors each
/// chunk. The whole line is wrapped in one `%{A1:…:}` left-click action.
pub fn emit_polybar(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
    options: LinuxBarOptions<'_>,
    template: &Template<'_>,
) -> Result<String, RenderError> {
    let mut metrics = provider_metrics(payload, config, now_epoch)?;
    strip_polybar_tags(&mut metrics);
    let mut body = String::new();
    for segment in provider_segments(&metrics, config, options, template) {
        if !body.is_empty() {
            body.push_str(&config.polybar_separator);
        }
        body.push_str(&format!(
            "%{{F#{}}}{}%{{F-}}",
            provider_color(config, &segment.candidate, segment.stale),
            segment.text
        ));
    }
    if body.is_empty() {
        body = String::from(UNKNOWN_TEXT);
    }
    Ok(wrap_polybar_click(&body, &click_action(&metrics, config)))
}

/// One provider's expanded template, with the window it describes and whether
/// that provider's slice is frozen.
struct Segment<'m> {
    candidate: Candidate<'m>,
    stale: bool,
    text: String,
}

/// The template expanded once per provider, each with that provider's own
/// staleness, so `{stale}` marks exactly the frozen slices on both bars.
///
/// An errored provider has no window to describe, so neither bar's one-line
/// text can carry it: the Waybar tooltip reports the message instead, and a
/// Polybar panel has no tooltip to put it in.
fn provider_segments<'m>(
    metrics: &'m [ProviderMetric],
    config: &RenderConfig,
    options: LinuxBarOptions<'_>,
    template: &Template<'_>,
) -> Vec<Segment<'m>> {
    metrics
        .iter()
        .filter_map(|metric| {
            let candidate = worst_window(metric)?;
            let stale = options.stale_for(&metric.provider);
            let text = template.render_metrics(
                std::slice::from_ref(metric),
                config,
                "",
                stale,
                TemplateScope::PerProvider,
            );
            (!text.is_empty()).then_some(Segment {
                candidate,
                stale,
                text,
            })
        })
        .collect()
}

/// Polybar parses `%{` anywhere in the line as a formatting tag and has no
/// escape for it, so a payload window title reaching `{window}` could otherwise
/// smuggle a `%{A1:…:}` click action into the bar. Provider ids are validated
/// to `[A-Za-z0-9_.-]`, so extra-window titles are the only free payload text a
/// template can expand.
fn strip_polybar_tags(metrics: &mut [ProviderMetric]) {
    for extra in metrics
        .iter_mut()
        .flat_map(|metric| metric.extra_rate_windows.iter_mut())
    {
        if let Some(title) = extra.title.as_mut().filter(|title| title.contains("%{")) {
            title.retain(|ch| ch != '%');
        }
    }
}

/// `--emit click`: the resolved left-click command, for a host bar that binds
/// clicks in its own config instead of in the rendered line (Waybar).
pub fn emit_linux_click(
    payload: &[u8],
    config: &RenderConfig,
    now_epoch: i64,
) -> Result<String, RenderError> {
    let metrics = provider_metrics(payload, config, now_epoch)?;
    Ok(click_action(&metrics, config))
}

/// A provider incident opens its status page; anything else runs the
/// configured command. The incident rule is SketchyBar's own
/// (`sketchybar_frame::status_opens_page`), with a configurable opener because
/// Linux has no `open(1)`.
///
/// Returns an empty string when nothing should run, so a caller emits no
/// click wrapper at all rather than a no-op shell command.
fn click_action(metrics: &[ProviderMetric], config: &RenderConfig) -> String {
    if click_command_is_safe(&config.linux_open) {
        for metric in metrics {
            let Some(status) = metric.status.as_ref() else {
                continue;
            };
            let Some(url) = status.url.as_deref() else {
                continue;
            };
            if status_opens_page(&status.indicator, url) {
                return format!("{} {}", config.linux_open, shell_quote(url));
            }
        }
    }
    if click_command_is_safe(&config.linux_click) {
        return config.linux_click.clone();
    }
    String::new()
}

/// Polybar reads `:` as the action-field terminator and `}` as the tag
/// terminator, so a command carrying either cannot be expressed inline. `:`
/// has a documented escape; `}` does not, so such a command is dropped rather
/// than emitted half-parsed.
fn wrap_polybar_click(body: &str, action: &str) -> String {
    if action.is_empty() || action.contains('}') || action.chars().any(char::is_control) {
        return body.to_owned();
    }
    format!("%{{A1:{}:}}{}%{{A}}", action.replace(':', "\\:"), body)
}

/// The worst window across every visible provider: the same selection the
/// `--emit prompt` segment and a `TemplateScope::Worst` template make, so the
/// class and the percentage describe the window the text already highlights.
fn worst_candidate(metrics: &[ProviderMetric]) -> Option<Candidate<'_>> {
    metrics
        .iter()
        .filter_map(worst_window)
        .min_by_key(|candidate| candidate.remaining)
}

/// Polybar foreground for one provider: the band color `--emit rows` reports,
/// or the stale color for a frozen slice. Long-horizon windows are not dimmed
/// — a panel line is one row of text, so there is no brightness axis to spend
/// the way the two-row terminal body does.
fn provider_color(config: &RenderConfig, candidate: &Candidate<'_>, stale: bool) -> String {
    if stale {
        return crate::palette::normalized_hex(&config.palette_stale);
    }
    config.severity_color(candidate.severity, false)
}

/// Every window of every visible provider, one line each, plus the markers the
/// one-line text has no room for. A desktop bar hides its detail behind a
/// hover, so this is where the full snapshot belongs.
fn tooltip(
    metrics: &[ProviderMetric],
    config: &RenderConfig,
    options: LinuxBarOptions<'_>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for metric in metrics {
        if let Some(error) = metric.error.as_ref() {
            lines.push(format!("{} {}", metric.provider, error.message));
        }
        for (name, window) in [
            ("primary", metric.windows.primary.as_ref()),
            ("secondary", metric.windows.secondary.as_ref()),
            ("tertiary", metric.windows.tertiary.as_ref()),
        ] {
            if let Some(window) = window {
                lines.push(window_line(
                    &metric.provider,
                    name,
                    window.used_percent,
                    window.remaining_percent,
                    window.minutes_until_reset,
                ));
            }
        }
        for extra in metric
            .extra_rate_windows
            .iter()
            .filter(|extra| extra.is_live())
        {
            if let (Some(used), Some(remaining)) = (extra.used_percent, extra.remaining_percent) {
                lines.push(window_line(
                    &metric.provider,
                    extra.title.as_deref().unwrap_or("extra"),
                    used,
                    remaining,
                    extra.minutes_until_reset,
                ));
            }
        }
        if let Some(status) = metric.status.as_ref() {
            let mut line = format!("{} status: {}", metric.provider, status.indicator);
            if let Some(url) = status
                .url
                .as_deref()
                .filter(|url| status_url_is_openable(url))
            {
                line.push_str(&format!(" ({url})"));
            }
            lines.push(line);
        }
    }
    if lines.is_empty() {
        lines.push(String::from("no provider quota available"));
    }
    if options.stale {
        lines.push(format!("{} cached data is stale", config.stale_glyph));
    } else {
        for provider in options.stale_providers {
            if metrics.iter().any(|metric| &metric.provider == provider) {
                lines.push(format!("{} {} data is stale", config.stale_glyph, provider));
            }
        }
    }
    if options.degraded_cli {
        lines.push(format!(
            "{} CodexBar CLI fallback",
            config.degraded_cli_glyph
        ));
    }
    lines.join("\n")
}

fn window_line(
    provider: &str,
    window: &str,
    used: i32,
    remaining: i32,
    minutes: Option<i64>,
) -> String {
    let mut line = format!("{provider} {window}: {used}% used, {remaining}% left");
    if let Some(minutes) = minutes {
        line.push_str(&format!(", resets {}", format_countdown(minutes)));
    }
    line
}

/// Waybar hands both the label and the tooltip to Pango as markup, so a bare
/// `&` or `<` from a configured template or a provider error message would be
/// dropped as a broken tag. The adapter escapes instead of passing markup
/// through: a status bar must render the text it was given.
fn pango_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\'' => escaped.push_str("&apos;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Severity;
    use serde_json::Value;

    const NOW: i64 = 4_070_908_800;

    fn config() -> RenderConfig {
        RenderConfig {
            provider_order: Vec::new(),
            reset_description_timezone_offset_minutes: Some(0),
            ..RenderConfig::default()
        }
    }

    fn options<'a>(stale_providers: &'a [String]) -> LinuxBarOptions<'a> {
        LinuxBarOptions {
            stale: false,
            degraded_cli: false,
            stale_providers,
        }
    }

    fn waybar(payload: &[u8], config: &RenderConfig, options: LinuxBarOptions<'_>) -> Value {
        let template = Template::parse(&config.waybar_format).expect("format");
        let rendered = emit_waybar(payload, config, NOW, options, &template).expect("waybar");
        serde_json::from_str(&rendered).expect("waybar json")
    }

    fn polybar(payload: &[u8], config: &RenderConfig, options: LinuxBarOptions<'_>) -> String {
        let template = Template::parse(&config.polybar_format).expect("format");
        emit_polybar(payload, config, NOW, options, &template).expect("polybar")
    }

    #[test]
    fn waybar_reports_worst_window_band_and_percentage() {
        // codex secondary is the lowest remaining window overall (12% left),
        // so the class and the percentage must describe it, not the first
        // provider's primary window.
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":28},"secondary":{"usedPercent":88}}},
            {"provider":"claude","usage":{"primary":{"usedPercent":10}}}
        ]"#;
        let object = waybar(payload, &config(), options(&[]));
        assert_eq!(object["text"], "CX 88%  CL 10%");
        assert_eq!(object["percentage"], 88);
        assert_eq!(object["class"], serde_json::json!(["bad"]));
    }

    #[test]
    fn waybar_class_bands_track_configured_thresholds() {
        // Defaults: good at 40% remaining, warn at 15%.
        for (used, expected) in [(60, "good"), (61, "warn"), (85, "warn"), (86, "bad")] {
            let payload = format!(
                r#"[{{"provider":"codex","usage":{{"primary":{{"usedPercent":{used}}}}}}}]"#
            );
            let object = waybar(payload.as_bytes(), &config(), options(&[]));
            assert_eq!(
                object["class"],
                serde_json::json!([expected]),
                "used={used}"
            );
        }
    }

    #[test]
    fn waybar_marks_stale_and_degraded_as_extra_classes() {
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}}}]"#;
        let object = waybar(
            payload,
            &config(),
            LinuxBarOptions {
                stale: true,
                degraded_cli: true,
                stale_providers: &[],
            },
        );
        assert_eq!(
            object["class"],
            serde_json::json!(["good", "stale", "degraded"])
        );
        let tooltip = object["tooltip"].as_str().expect("tooltip");
        assert!(tooltip.contains("cached data is stale"), "{tooltip}");
        assert!(tooltip.contains("CodexBar CLI fallback"), "{tooltip}");
    }

    #[test]
    fn waybar_marks_a_single_stale_provider_from_its_own_slice() {
        // Per-provider freshness: the worst window belongs to codex, whose
        // slice is the carried-forward one, so the class is stale even though
        // the cache file is current.
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":90}}},
            {"provider":"claude","usage":{"primary":{"usedPercent":10}}}
        ]"#;
        let stale = [String::from("codex")];
        let object = waybar(payload, &config(), options(&stale));
        assert_eq!(object["class"], serde_json::json!(["bad", "stale"]));
        // claude's own slice is fresh, so only codex is named.
        let tooltip = object["tooltip"].as_str().expect("tooltip");
        assert!(tooltip.contains("codex data is stale"), "{tooltip}");
        assert!(!tooltip.contains("claude data is stale"), "{tooltip}");
    }

    #[test]
    fn waybar_tooltip_keeps_incidents_on_errors_and_omits_hidden_stale_providers() {
        let mut config = config();
        config.providers_exclude = vec![String::from("claude")];
        let payload = br#"[
            {"provider":"codex","error":"auth expired","status":{"indicator":"major","url":"https://status.example.com"}},
            {"provider":"claude","usage":{"primary":{"usedPercent":10}}}
        ]"#;
        let object = waybar(payload, &config, options(&[String::from("claude")]));
        let tooltip = object["tooltip"].as_str().expect("tooltip");
        assert!(tooltip.contains("auth expired"), "{tooltip}");
        assert!(tooltip.contains("codex status: major"), "{tooltip}");
        assert!(!tooltip.contains("claude"), "{tooltip}");
    }

    #[test]
    fn waybar_unknown_when_no_window_is_renderable() {
        let object = waybar(br#"[]"#, &config(), options(&[]));
        assert_eq!(object["text"], UNKNOWN_TEXT);
        assert_eq!(object["percentage"], 0);
        assert_eq!(object["class"], serde_json::json!(["unknown"]));
    }

    #[test]
    fn waybar_escapes_markup_in_text_and_tooltip() {
        let mut config = config();
        config.waybar_format = String::from("<b>{used}%</b> & up");
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":10}}},
            {"provider":"claude","error":"auth <expired> & stale"}
        ]"#;
        let object = waybar(payload, &config, options(&[]));
        assert_eq!(object["text"], "&lt;b&gt;10%&lt;/b&gt; &amp; up");
        let tooltip = object["tooltip"].as_str().expect("tooltip");
        assert!(tooltip.contains("&lt;expired&gt;"), "{tooltip}");
        assert!(!tooltip.contains("<expired>"), "{tooltip}");
    }

    #[test]
    fn polybar_colors_each_provider_by_its_own_band() {
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":10}}},
            {"provider":"claude","usage":{"primary":{"usedPercent":95}}}
        ]"#;
        let config = config();
        let line = polybar(payload, &config, options(&[]));
        let good = config.severity_color(Severity::Good, false);
        let bad = config.severity_color(Severity::Bad, false);
        assert_eq!(
            line,
            format!("%{{F#{good}}}CX 10%%{{F-}}  %{{F#{bad}}}CL 95%%{{F-}}")
        );
    }

    #[test]
    fn polybar_greys_only_the_stale_provider() {
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":10}}},
            {"provider":"claude","usage":{"primary":{"usedPercent":10}}}
        ]"#;
        let config = config();
        let stale = [String::from("codex")];
        let line = polybar(payload, &config, options(&stale));
        let stale_hex = crate::palette::normalized_hex(&config.palette_stale);
        let good = config.severity_color(Severity::Good, false);
        assert_eq!(
            line,
            format!("%{{F#{stale_hex}}}CX 10%%{{F-}}  %{{F#{good}}}CL 10%%{{F-}}")
        );
    }

    #[test]
    fn polybar_wraps_a_configured_click_and_escapes_the_colon() {
        let mut config = config();
        config.linux_click = String::from("xdg-open https://example.com/usage");
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}}}]"#;
        let line = polybar(payload, &config, options(&[]));
        assert!(
            line.starts_with("%{A1:xdg-open https\\://example.com/usage:}"),
            "{line}"
        );
        assert!(line.ends_with("%{A}"), "{line}");
    }

    #[test]
    fn polybar_emits_no_action_without_a_click() {
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}}}]"#;
        let line = polybar(payload, &config(), options(&[]));
        assert!(!line.contains("%{A"), "{line}");
    }

    #[test]
    fn an_incident_click_opens_the_status_page_through_the_shared_guard() {
        let config = config();
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}},"status":{"indicator":"major","url":"https://status.example.com/incident"}}]"#;
        assert_eq!(
            emit_linux_click(payload, &config, NOW).expect("click"),
            "xdg-open 'https://status.example.com/incident'"
        );
    }

    #[test]
    fn an_incident_click_falls_back_when_the_url_is_rejected() {
        // Same guard the SketchyBar click uses: a loopback status URL is not
        // openable, so the configured action runs instead.
        let mut config = config();
        config.linux_click = String::from("xdg-open https://example.com/usage");
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}},"status":{"indicator":"major","url":"http://127.0.0.1:8080"}}]"#;
        assert_eq!(
            emit_linux_click(payload, &config, NOW).expect("click"),
            "xdg-open https://example.com/usage"
        );
    }

    #[test]
    fn an_operational_status_never_opens_a_status_page() {
        let config = config();
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}},"status":{"indicator":"operational","url":"https://status.example.com"}}]"#;
        assert_eq!(emit_linux_click(payload, &config, NOW).expect("click"), "");
    }

    #[test]
    fn an_unsafe_click_command_is_dropped() {
        let mut config = config();
        config.linux_click = String::from("xdg-open https://example.com; rm -rf ~");
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10}}}]"#;
        assert_eq!(emit_linux_click(payload, &config, NOW).expect("click"), "");
        assert!(!polybar(payload, &config, options(&[])).contains("%{A"));
    }

    #[test]
    fn an_errored_provider_keeps_its_message_in_the_tooltip() {
        let payload = br#"[{"provider":"codex","error":"auth expired"}]"#;
        let object = waybar(payload, &config(), options(&[]));
        let tooltip = object["tooltip"].as_str().expect("tooltip");
        assert!(tooltip.contains("codex auth expired"), "{tooltip}");
        // No renderable window anywhere, so the band stays unknown.
        assert_eq!(object["class"], serde_json::json!(["unknown"]));
    }

    #[test]
    fn waybar_stale_field_marks_only_the_frozen_provider() {
        // claude's slice is frozen but codex holds the worst window: the class
        // follows the worst window, while `{stale}` follows each provider.
        let mut config = config();
        config.waybar_format = String::from("{sigil}{stale}");
        let payload = br#"[
            {"provider":"codex","usage":{"primary":{"usedPercent":90}}},
            {"provider":"claude","usage":{"primary":{"usedPercent":10}}}
        ]"#;
        let stale = [String::from("claude")];
        let object = waybar(payload, &config, options(&stale));
        assert_eq!(
            object["text"],
            format!("CX  CL {}", config.stale_glyph).as_str()
        );
        assert_eq!(object["class"], serde_json::json!(["bad"]));
    }

    #[test]
    fn polybar_never_emits_a_tag_from_a_payload_window_title() {
        let mut config = config();
        config.polybar_format = String::from("{window}");
        let payload = br#"[{"provider":"codex","usage":{"primary":{"usedPercent":10},"extraRateWindows":[{"title":"%{A1:touch /tmp/pwned:}Pool","window":{"usedPercent":95,"windowMinutes":60}}]}}]"#;
        let line = polybar(payload, &config, options(&[]));
        assert!(!line.contains("%{A"), "{line}");
        assert!(line.contains("{A1:touch /tmp/pwned:}Pool"), "{line}");
    }
}
