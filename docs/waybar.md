# Waybar integration

Waybar is the status bar most Wayland compositors ship with (Sway, Hyprland,
river, and GNOME with a panel replacement). `bin/showy-quota-waybar` is a thin
shell driver around the native `showy-quota-render` binary, exactly like
`bin/showy-quota-tmux-bar`: same `showy-quota-fetch` cache, same provider
filters, same severity thresholds. Only the transport differs.

## Output shape

Waybar reads one JSON object per tick from a `return-type: json` custom module:

```json
{
  "text": "CX 59%  CL 17%",
  "tooltip": "codex primary: 28% used, 72% left, resets 3h\ncodex secondary: 59% used, 41% left, resets 7d\n…",
  "percentage": 59,
  "class": ["good"]
}
```

- **`text`** is `SHOWY_QUOTA_WAYBAR_FORMAT` expanded once per visible provider
  and joined with `SHOWY_QUOTA_WAYBAR_SEPARATOR`. Each expansion describes that
  provider's worst window — the one with the least quota left — which is the
  same window `showy-quota-render --emit prompt` reports. The template
  vocabulary is shared with `--emit template`: `{provider}`, `{sigil}`,
  `{used}`, `{remaining}`, `{countdown}`, `{class}`, `{window}`, `{stale}`.
  Escape literal braces as `{{` and `}}`.
- **`tooltip`** lists each provider's error, positional windows, live extra
  windows, and status, when available. Stale and degraded-CLI notes come last.
  Providers without a usable window appear only in the tooltip.
- **`percentage`** is the worst window's *used* percent across all providers,
  so Waybar's own `states` thresholds (`"warning": 70`, `"critical": 90`) point
  the same direction as the band.
- **`class`** is the severity band — `good`, `warn`, `bad`, or `unknown` when no
  provider has a renderable window — plus `stale` and/or `degraded` when those
  apply. They are separate entries rather than one combined value because they
  are orthogonal: a nearly-exhausted provider whose slice is frozen matches
  both `.bad` and `.stale`.

The bands come from the same thresholds as every other surface
(`SHOWY_QUOTA_GOOD_MIN_REMAINING`, default 40; `SHOWY_QUOTA_WARN_MIN_REMAINING`,
default 15). Waybar uses the worst window across all providers for the
whole module's band and the `stale` class. The tooltip also identifies
stale providers when the worst window is fresh.

Waybar hands both the label and the tooltip to Pango as markup, so the driver
escapes `&`, `<`, `>`, `'`, and `"` in both. It does not pass markup through: a
`<b>` in your format string renders as literal text, not bold. Style the module
from CSS instead.

## Wiring

1. Install the drivers and the renderer:

   ```sh
   make install
   ```

2. Merge [`adapters/waybar/module.jsonc`](../adapters/waybar/module.jsonc) into
   `~/.config/waybar/config.jsonc` and add `"custom/showy-quota"` to one of the
   `modules-left` / `modules-center` / `modules-right` arrays.

3. Append [`adapters/waybar/style.css`](../adapters/waybar/style.css) to
   `~/.config/waybar/style.css`.

4. Reload Waybar (`killall -SIGUSR2 waybar`, or restart it from your
   compositor config).

Replace `REPLACE_ME` in both fragments with your install prefix. Waybar
inherits the PATH of the session that started it, which on Sway and Hyprland
usually does not include `~/.local/bin`, so use an absolute path for `exec` and
`on-click`.

The module's `interval` only decides how often the panel repaints. The driver
serves the shared cache immediately and refreshes behind the bar when the cache
is due: older than `SHOWY_QUOTA_CODEXBAR_SERVE_REFRESH_SECONDS` (default 60,
half of `SHOWY_QUOTA_REFRESH_SECONDS`), or than `SHOWY_QUOTA_REFRESH_SECONDS`
(default 120) when `SHOWY_QUOTA_CODEXBAR_SERVE_URL` is empty. With the defaults
a 30-second interval renders from the cache twice per refresh, and only the
refresh contacts CodexBar. `showy-quota refresh` does not nudge Waybar; with `"signal": 8`
set, `pkill -RTMIN+8 waybar` repaints at once.

## Click action

`on-click` runs `showy-quota-waybar --click`, which resolves the action against
the snapshot the panel is currently showing:

1. If a visible provider publishes a CodexBar incident (`minor`,
   `maintenance`, `major`, or `critical`) with an openable status URL, the click
   opens that URL with `SHOWY_QUOTA_LINUX_OPEN` (default `xdg-open`).
2. Otherwise it runs `SHOWY_QUOTA_LINUX_CLICK`, which is unset by default.

This is the same precedence the SketchyBar icon click uses
([`docs/sketchybar.md`](sketchybar.md)), through the same URL guard: only plain
`http(s)` to a named public host, with no credentials, no IP literal, no
`localhost`. A rejected URL falls back to step 2 rather than opening anything.
`SHOWY_QUOTA_LINUX_CLICK` itself is refused if it contains a shell separator or
redirection (`;`, `|`, `&`, backtick, `$`, `(`, `)`, `<`, `>`), so one knob
cannot smuggle a second command past the panel.

Set it to whatever you want a healthy click to do, for example:

```sh
SHOWY_QUOTA_LINUX_CLICK='xdg-open https://chatgpt.com/codex/settings/usage'
```

## Configuration

| Variable | Effect |
|---|---|
| `SHOWY_QUOTA_WAYBAR_FORMAT` | Text template, expanded once per provider. default=`{sigil} {used}%` |
| `SHOWY_QUOTA_WAYBAR_SEPARATOR` | Separator between providers in `text`. default=two spaces |
| `SHOWY_QUOTA_LINUX_CLICK` | Click action when no provider has an incident. default=unset (nothing runs) |
| `SHOWY_QUOTA_LINUX_OPEN` | Opener used for a provider status URL. default=`xdg-open` |

Everything else — provider allow/deny lists, order, thresholds, refresh
cadence, `codexbar serve` management — is shared with the other surfaces; see
[`docs/configuration.md`](configuration.md).

Theme the module from `~/.config/waybar/style.css`, not from
`SHOWY_QUOTA_PALETTE_*`. The palette knobs color terminal strips, which have to
paint their own cells; a desktop bar owns its colors through CSS, which is why
the band ships as a class instead of a hex.

## Checking it without a panel

```sh
# The object a live module would read.
showy-quota-waybar | jq .

# Any fixture, without touching the cache or CodexBar.
showy-quota-waybar --json test/fixtures/codexbar-low.json | jq -c '{text, percentage, class}'
# {"text":"CL 92%","percentage":92,"class":["bad"]}

# What a click would run, without running it.
showy-quota-render --emit click --from-cache
```

`showy-quota-waybar` never exits non-zero on a missing cache, a missing
renderer, or a failed fetch: Waybar hides a module whose script fails, so every
failure path still prints one valid object with `"class": ["unknown"]`. That
includes an invalid `SHOWY_QUOTA_WAYBAR_FORMAT`, so a bad template shows as the
unknown object rather than an error; run the renderer directly to see why:

```sh
showy-quota-render --emit waybar --from-cache
# showy-quota-render: unknown template placeholder: usedd
```

## Limitations

CodexBar's web-backed providers are macOS-only. On Linux, CodexBar's
CLI/OAuth/API/local providers work; whatever `codexbar usage --format json`
reports is what this module shows. See
[the CodexBar releases](https://github.com/steipete/CodexBar/releases) for the
`linux-x86_64` CLI tarball.
