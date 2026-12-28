# Polybar integration

Polybar is the status bar most X11 tiling setups ship with (i3, bspwm, awesome,
Openbox). `bin/showy-quota-polybar` is a thin shell driver around the native
`showy-quota-render` binary, exactly like `bin/showy-quota-tmux-bar`: same
`showy-quota-fetch` cache, same provider filters, same severity thresholds.
Only the markup differs.

## Output shape

Polybar reads one line per tick from a `custom/script` module:

```text
%{A1:xdg-open 'https\://status.openai.com/':}%{F#25be6a}CX 59%%{F-}  %{F#ee5396}CL 92%%{F-}%{A}
```

- Each provider is `SHOWY_QUOTA_POLYBAR_FORMAT` expanded for that provider's
  worst window — the one with the least quota left, the same window
  `showy-quota-render --emit prompt` reports — wrapped in its own `%{F#rrggbb}`
  so a panel showing several providers shows several bands, the way the
  terminal strip colors each chunk. Providers are joined with
  `SHOWY_QUOTA_POLYBAR_SEPARATOR`.
- The template vocabulary is shared with `--emit template`: `{provider}`,
  `{sigil}`, `{used}`, `{remaining}`, `{countdown}`, `{class}`, `{window}`,
  `{stale}`. Escape literal braces as `{{` and `}}`. Polybar has no escape
  for `%{`, so a CodexBar window title that contains one loses its `%` signs
  before `{window}` expands; your own format and separator pass through as
  written.
- The whole line is wrapped in one `%{A1:…:}` left-click action when there is
  an action to run.
- `AI ?` means no provider produced text. The click action still applies.
- A provider CodexBar could not read has no window to describe, so it is left
  out of the line rather than shown as an empty chunk. `showy-quota-state
  --explain` says why each provider is shown or hidden, and
  `showy-quota-render --emit metrics --from-cache` carries the error message.

Polybar uses the terminal palette but assigns one color per provider
based on its worst window, including live extra windows:

| State | Color |
|---|---|
| `good` / `warn` / `bad` band | `SHOWY_QUOTA_PALETTE_PRIMARY_GOOD` / `_WARN` / `_BAD` |
| Provider slice is stale | `SHOWY_QUOTA_PALETTE_STALE` |

The bands come from the same thresholds as every other surface
(`SHOWY_QUOTA_GOOD_MIN_REMAINING`, default 40; `SHOWY_QUOTA_WARN_MIN_REMAINING`,
default 15). Unlike the terminal strips, long-horizon (weekly/monthly) windows
are not dimmed: a panel line is one row of text, not a two-row half-block
body, so there is no brightness axis to spend.

## Wiring

1. Install the drivers and the renderer:

   ```sh
   make install
   ```

2. Add [`adapters/polybar/module.ini`](../adapters/polybar/module.ini) to
   `~/.config/polybar/config.ini` (paste it, or `include-file` it) and add
   `showy-quota` to one of your bar's `modules-left` / `modules-center` /
   `modules-right` lists.

3. Restart Polybar (`polybar-msg cmd restart`, or however your launch script
   does it).

Replace `REPLACE_ME` in the fragment with your install prefix. Polybar inherits
the PATH of the session that launched it, which on i3 and bspwm usually does
not include `~/.local/bin`, so use an absolute path for `exec`.

The module's `interval` only decides how often the panel repaints. The driver
serves the shared cache immediately and refreshes behind the bar when the cache
is due: older than `SHOWY_QUOTA_CODEXBAR_SERVE_REFRESH_SECONDS` (default 60,
half of `SHOWY_QUOTA_REFRESH_SECONDS`), or than `SHOWY_QUOTA_REFRESH_SECONDS`
(default 120) when `SHOWY_QUOTA_CODEXBAR_SERVE_URL` is empty. With the defaults
a 30-second interval renders from the cache twice per refresh, and only the
refresh contacts CodexBar.

`showy-quota refresh` does not nudge Polybar: a `custom/script` module with an
`interval` has no hook to trigger, and converting it to `custom/ipc` would give
up the interval. The next tick picks the refresh up.

## Click action

The left click is inline in the rendered line as `%{A1:…:}`, not configured as
`click-left`, because only the live snapshot knows what the click should do:

1. If a visible provider publishes a CodexBar incident (`minor`,
   `maintenance`, `major`, or `critical`) with an openable status URL, the click
   opens that URL with `SHOWY_QUOTA_LINUX_OPEN` (default `xdg-open`).
2. Otherwise it runs `SHOWY_QUOTA_LINUX_CLICK`, which is unset by default — and
   with nothing to run, no `%{A1}` wrapper is emitted at all.

This is the same precedence the SketchyBar icon click uses
([`docs/sketchybar.md`](sketchybar.md)), through the same URL guard: only plain
`http(s)` to a named public host, with no credentials, no IP literal, no
`localhost`. A rejected URL falls back to step 2 rather than opening anything.
`SHOWY_QUOTA_LINUX_CLICK` itself is refused if it contains a shell separator or
redirection (`;`, `|`, `&`, backtick, `$`, `(`, `)`, `<`, `>`), so one knob
cannot smuggle a second command past the panel.

Polybar reads `:` as the end of an action command, so the driver escapes it as
`\:` — that is why a URL appears as `https\://…` in the raw line. A command
containing `}` cannot be expressed inline at all (Polybar has no escape for
it), so such an action is dropped rather than emitted half-parsed.

Do not also set `click-left` on the module: it shadows the inline action and
would freeze the click at whatever was true when you wrote the config.

Set `SHOWY_QUOTA_LINUX_CLICK` to whatever you want a healthy click to do, for
example:

```sh
SHOWY_QUOTA_LINUX_CLICK='xdg-open https://chatgpt.com/codex/settings/usage'
```

## Configuration

| Variable | Effect |
|---|---|
| `SHOWY_QUOTA_POLYBAR_FORMAT` | Text template, expanded once per provider. default=`{sigil} {used}%` |
| `SHOWY_QUOTA_POLYBAR_SEPARATOR` | Separator between providers in the line. default=two spaces |
| `SHOWY_QUOTA_LINUX_CLICK` | Click action when no provider has an incident. default=unset (no `%{A1}` wrapper) |
| `SHOWY_QUOTA_LINUX_OPEN` | Opener used for a provider status URL. default=`xdg-open` |

Everything else — provider allow/deny lists, order, thresholds, refresh
cadence, `codexbar serve` management — is shared with the other surfaces; see
[`docs/configuration.md`](configuration.md).

## Checking it without a panel

```sh
# The line a live module would read.
showy-quota-polybar

# Any fixture, without touching the cache or CodexBar.
showy-quota-polybar --json test/fixtures/codexbar-low.json
# %{F#ee5396}CL 92%%{F-}

# What a click would run, without running it.
showy-quota-render --emit click --from-cache
```

`showy-quota-polybar` never exits non-zero on a missing cache, a missing
renderer, or a failed fetch: a status-bar module must not break the bar, so
every failure path still prints one line. That includes an invalid
`SHOWY_QUOTA_POLYBAR_FORMAT`, which shows as `AI ?`; run the renderer directly
to see why:

```sh
showy-quota-render --emit polybar --from-cache
# showy-quota-render: unknown template placeholder: usedd
```

## Limitations

CodexBar's web-backed providers are macOS-only. On Linux, CodexBar's
CLI/OAuth/API/local providers work; whatever `codexbar usage --format json`
reports is what this module shows. See
[the CodexBar releases](https://github.com/steipete/CodexBar/releases) for the
`linux-x86_64` CLI tarball.

Polybar has no equivalent of Waybar's tooltip, so the per-window detail the
Waybar module shows on hover has no home here.
`showy-quota-render --emit vertical --from-cache` prints the same detail in a
terminal, and binding it to a dropdown is left to your own config.
