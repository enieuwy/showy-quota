# Changelog

All notable changes to `showy-quota` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.10.1] — 2026-12-29

### Fixed
- Managed serve retries share the original refresh deadline. Zellij can use
  fresh CLI results after a serve failure even when retry jitter is off.
- Stale quota windows no longer show `now` after the reset time passes.
  The portable vertical view shows stale and CLI fallback labels.
- SketchyBar retries failed item updates. A slow click no longer leaves a
  popup open after the pointer leaves the bar.
- An empty `--json` or `--fixture` path now stops the bar command instead
  of starting a fetch.
- `make install-copy` checks for both native binaries before replacing files.
  `make uninstall` refuses to remove files through a symlinked `DATA_DIR`.
- The fetcher reads CodexBar's provider list again. The list has grown past
  the fetcher's 64 KiB limit, so each read failed and the providers came from
  the old cache: one enabled in CodexBar did not appear, and a disabled one
  stayed.
- A `codexbar serve` response in which every provider failed now counts as a
  serve failure, so the fetcher falls back to the CLI after
  `SHOWY_QUOTA_CODEXBAR_SERVE_FAILURES_BEFORE_CLI` of them. Before, it was
  never counted, and the cache stayed stale even when the CLI worked.
- A failure stamp dated in the future, left by a clock that was later set
  back, no longer suppresses a provider, the CLI, or serve until the clock
  catches up.
- The fetcher honours the documented failure-file settings again
  (`SHOWY_QUOTA_CODEXBAR_SERVE_FAILURE_STAMP`, `…_SERVE_FAILURE_COUNT_FILE`,
  `…_CLI_FAILURE_STAMP`, `…_CONFIG_PROVIDERS_FAILURE_STAMP`, and
  `SHOWY_QUOTA_PROVIDER_FAILURE_DIR`). The native fetcher always wrote to
  the cache directory.
- Providers that hang during the CLI fallback no longer discard the results
  already measured when the 180-second fetch limit is reached. The fetcher
  publishes them and keeps last-known data for the rest. Providers that
  failed before are called last, so they cannot keep a healthy one waiting.
- A refresh, pidfile write, or `--record` that fails (a full disk, for
  example) removes its temporary file. Before, every failed refresh left
  another `.usage.<pid>.tmp` in the cache directory.
- `showy-quota-fetch --record --sanitize` (`make record-fixture`) masks
  CodexBar's own identity fields (`accountEmail`, `accountID`,
  `accountOrganization`, `signedInEmail`, `account`), the text of
  `usage.details` rows, e-mail addresses in any other text, and credentials
  in provider errors and diagnostics. Before, it left them in the fixture.
  Check fixtures recorded earlier before you publish them.
- `showy-quota tmux sync` and `--tmux-doctor` work on tmux 3.4 after the first
  sync with a popup key. That release prints `$NAME` as `\$NAME`, so the saved
  state failed to parse, `off` could not restore anything, and each rewrite of a
  status side added one backslash to values such as `#(echo $USER)`.
- `showy-quota tmux sync` restores the popup key's previous binding (without
  its `-N` note, which tmux does not list). A
  binding with several commands was cut to its first one while the rest ran at
  once, `$` in quotes gained a backslash, and `off` failed when the key was the
  documented `/`, whose tmux default holds a `{ }` block.
- A symlinked `config.env` loads on Linux. The ownership and permission check
  read the link instead of its target, so Linux refused every symlink ("mode
  777"). Where a link carries its own safe mode (macOS), the same mistake
  accepted a target that other users could write; such a target is now refused.
  A target that root owns (home-manager, for example) is accepted.
- `showy-quota --set`, `--unset`, and `config set/unset` write through a
  symlinked `config.env` instead of replacing the link with a regular file and
  leaving the linked dotfile out of date.
- One broken user theme no longer hides the others from `showy-quota --list`,
  `theme list`, the selector, and completions. The list skips it with a warning
  that names it; `--set` and `theme validate` still reject it.
- `showy-quota --diagnose` lists only the environment variables that are set
  under "Env knobs (set values only)", like its JSON `env` object. It had
  listed every default.
- `showy-quota --diagnose` prints `theme: (none)` when no theme is selected
  instead of an empty value.
- `showy-quota --diagnose --json` probes the `SHOWY_QUOTA_CODEXBAR_BIN` set in
  `config.env`, as the text report does, instead of `codexbar` on `PATH`.
- `SHOWY_QUOTA_PROMPT_FETCH`, `SHOWY_QUOTA_DEBUG`, `SHOWY_QUOTA_LOG_FILE`, and
  `SHOWY_QUOTA_CORRUPT_CACHE_RETENTION` work from `config.env`, but
  `--check-config` called them "unknown_key (ignored)" and exited 1, and
  `config set` refused them. They are now in the configuration reference.
- `SHOWY_QUOTA_PROMPT_FETCH=1` follows the refresh window, as documented and as
  `guard`, `next-reset`, and `pick` do. It had forced a CodexBar collection at
  every prompt.
- `showy-quota refresh` pushes the same strip to zjstatus as the feeder. The
  push ignored `config.env` (providers, theme, palette) and lost its color when
  the calling shell set `NO_COLOR` or `TERM=dumb`.
- The SketchyBar strip keeps updating when showy-quota is installed under a path
  with a space or a shell metacharacter. The trigger's `script` was unquoted,
  so only the first draw ran.
- The tmux popup key accepts every spelling tmux does. With `PageUp`, `f12`, or
  `^o`, which tmux lists as `PPage`, `F12`, and `C-o`, a sync overwrote the
  existing binding without saving it, and `off` deleted the key.
- Terminal strip: an extra window the body does not draw (Cursor's weekly Grok
  Bot in `mono3` or `dual`) no longer dims pools that share one billing cycle
  or adds a second pacing marker. `mono4` still counts its fourth lane.
- SketchyBar ring: an errored provider whose windows are equally long (Cursor)
  keeps the arc the live ring drew when no window filter such as
  `session-only` applies. Before, it showed the least-used window,
  so the popup could say `last known 100%` over a used pool.
- SketchyBar ring popup: beside a selected extra window alone, the note explains
  the countdown as the ring's, and an empty ring as an empty pool. The label
  never counted the extra's bar.
- Vertical view: two model-pool windows with the same length, reset and usage
  each keep their pool name (`7dᴳ` and `7dᶜ`). Before, both names went to the
  first line and the second read a bare `7d`.
- Vertical view: a model pool's named extra window whose reset is up to a minute
  off its slot's no longer draws as a second line. The strip and SketchyBar
  already paired such windows. This needs one possible pairing: two pools that
  share one reset can still draw four lines.
- A reset given only as a clock time (`Resets 1:30 AM`) counts to the second
  1:30 on the night clocks go back, once the first has passed. Before, it
  jumped to the next day.

## [0.10.0] — 2026-12-11

### Upgrading
- Custom themes now use declarative JSON, not executable `.env` files.
  Convert custom themes under `~/.config/showy-quota/themes/` to `NAME.json`.
  The cold-path configuration, theme, and tmux commands require Python 3.
- The fetch script now requires `showy-quota-fetch-native`. `make render-bin`
  builds both native binaries.
- **Rebuild `showy-quota-render` with the SketchyBar plugin.** The plugin now
  calls `--emit sketchybar-frame`, `sketchybar-query`, and `sketchybar-layout`;
  an older binary leaves the pill frozen. Run `make render-bin` (or
  `make install-bin`). `--emit sketchybar` (the old row format) is removed.
- **Rebuild `showy-quota-render` with `showy-quota pick`.** `--emit pick` now
  exits 3 when no provider qualifies; `pick` maps that to its documented exit 1.
  With an older binary, `pick` reports exit 2 instead of 1 for that case.
- **SketchyBar ring body: extra windows are opt-in.** The ring no longer
  draws `claude.p0` ("Fable only") or `cursor.p0` (Grok Bot) by default.
  Select them with `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` (see Added), for
  example `cursor.cursor-grok-bot@grok` for Grok Bot as its own ring with its
  CodexBar logo.

### Added
- Native Linux status-bar integration. `bin/showy-quota-waybar` emits one
  Waybar custom-module object (`{"text","tooltip","percentage","class"}`) whose
  `class` list carries the existing `good`/`warn`/`bad`/`unknown` band plus
  `stale` and `degraded`, so the module is themed from the user's own
  stylesheet; `bin/showy-quota-polybar` emits one Polybar `custom/script` line
  with a `%{F#rrggbb}` band per provider and one inline `%{A1}` left click.
  Both are thin drivers over the shared `showy-quota-fetch` cache and
  `showy-quota-render` (`--emit waybar`, `--emit polybar`, `--emit click`), and
  both keep SketchyBar's click precedence: a provider incident opens its status
  page through the same URL guard, anything else runs `SHOWY_QUOTA_LINUX_CLICK`
  through the same command guard. Ships `adapters/waybar/{module.jsonc,style.css}`
  and `adapters/polybar/module.ini`; `showy-quota preview` gains the `waybar`
  and `polybar` surfaces. See `docs/waybar.md` and `docs/polybar.md`.
- `showy-quota-state` carries `presentation.rings`: SketchyBar's ring strip
  units as data, from the same `ring_units` (ring and bars with band, pace
  fraction, length and resets, countdown and urgency, pool letter and name,
  the unit's logo, stale and per-provider stale mark, stale note, error,
  incident and banked resets, and `lastKnownAt` on a kept window), plus
  `presentation.providers[]` with each provider's logo and window text
  (`countdown`, `resetIn`, `length`). Additive to schema version 1; see
  `share/schema`.
- An opt-in Zellij session broker shares fetched data across matching plugin
  instances, with control and emit pipes and JSON plugin diagnostics.
- `showy-quota-fetch-native` handles native fetching with fixture record/replay.
- Typed `config get/set/unset/list` commands, JSON theme authoring, Base16 and
  iTerm palette imports, and a terminal glyph doctor.
- A read-only tmux doctor and a reversible TPM/CLI reconciler. Repeated syncs,
  side changes, renderer updates, and `off` preserve unrelated user settings.
- Configuration and bundled theme generators with `--check` drift detection.
- tmux synchronization validates popup dimensions before mutation and rolls
  back owned option/binding changes if a later command fails.
- SketchyBar `SHOWY_QUOTA_SKETCHYBAR_BODY=ring` (opt-in; default `rows` is
  unchanged): one ring per model family — the longest window as a 26 pt ring
  with the provider logo inside, shorter windows as stacked bars, pace ticks
  and knobs from reset math, Antigravity G/C pool pairs, a banked-reset badge
  (Codex `codexResetCredits`, or the `Limit Reset Credits` detail row CodexBar
  emits for Claude and Grok), click popups with per-window gauges, and grey
  last-known arcs on provider errors (kept beside the fresh error by the
  fetcher, see below).
  Ring mode needs the SketchyBar fork
  [github.com/enieuwy/SketchyBar](https://github.com/enieuwy/SketchyBar) — the
  `ring` item ([upstream PR #817](https://github.com/FelixKratz/SketchyBar/pull/817))
  and the badges ([upstream PR #816](https://github.com/FelixKratz/SketchyBar/pull/816)),
  neither merged upstream yet; on stock SketchyBar the plugin logs once and
  falls back to rows. Switching bodies re-declares cleanly with no leftover
  items. See `docs/sketchybar.md` "Strip body: rows or ring".
  Ring looks carry one meaning each (full table in the doc):
  - A bar blocked by an empty ring or longer bar dims to 0.55 and loses its
    pace knob. The label then counts to the refill in short form (`↻14h`).
  - An empty bar keeps the plain track, as an empty ring does.
  - Grey means last known, not live.
  - A stale provider keeps its countdown behind a yellow glyph (`⚠2w`); its
    popup gives the age. A stale cache is one yellow end mark (`⚠ 25m`).
  - Red arcs and bars mean low quota; a red logo and label mean an error.
  Popups follow `SHOWY_QUOTA_SKETCHYBAR_POPUP`:
  - `click` (default): a left click opens a unit's popup; a right click runs
    the click action. Moving the pointer starts no process.
  - `hover`: the popup opens after the pointer rests 0.4 s, so a pointer
    that crosses the strip to reach a window's top row opens nothing.
  - `off`: no popup.
- `showy-quota-fetch` keeps a provider's last-known `usage` beside a fresh
  error-only record (with its original `providerMeta` time) instead of wiping
  it; a fresh success drops the preserved slice as before.
- SketchyBar `SHOWY_QUOTA_SKETCHYBAR_PLACEMENT=notch` (opt-in; default `left`
  is unchanged). Providers that would run under the MacBook notch move right of
  it inside the same pill, so the pill appears to pass behind the notch. When
  the right side is short of room, countdown labels hide first; providers that
  still fit nowhere collapse into a `+N` item. Geometry is measured from
  SketchyBar's own notch gap (two 1pt anchors at `q`/`e`), and the split is
  re-planned on `front_app_switched`, `display_change`, `system_woke`, and a
  new `showy_quota_layout` event. Reload SketchyBar after enabling.
- `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` (default empty) draws chosen CodexBar
  `extraRateWindows` on the SketchyBar strip, in both bodies, as
  `provider.id` entries; a trailing `*` matches an id prefix, so
  `claude.claude-weekly-scoped-*` follows Claude's model-scoped weekly limit
  when it moves to another model. Rows draw a selected window in the lanes
  after the positional ones; the ring draws it as a bar of its provider's
  unit with its own pace knob. It dims when the ring or a longer positional
  window is empty, and it never dims another window. Setting order decides
  which windows take the free places. In the ring, a selected window with no
  free place draws as its own unit (`cursor.p0`) with a letter badge, so
  Cursor's Grok Bot is never dropped. An `@id` suffix
  (`cursor.cursor-grok-bot@grok`) always draws the window as its own unit,
  with CodexBar's `ProviderIcon-<id>.svg` as its logo in place of the badge.

### Changed
- **The standalone Zellij plugin now requires Zellij 0.45.1 or newer.**
  `zellij-tile` moved 0.45.0 → 0.45.1. The plugin's `wasm32-wasip1` normal
  dependency graph stays at 160 crates. `cargo audit` produces identical output
  with and without an ignore list, so `.cargo/audit.toml` still waives nothing.
- `libz-sys` (through `zellij-tile`'s `curl-sys`) moved 1.1.28 → 1.1.33 for
  RUSTSEC-2026-0418 (its build script leaked environment variables into the
  build directory) and RUSTSEC-2026-0544 (heap buffer overflow). `serde_json`
  moved 1.0.151 → 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650,
  RUSTSEC-2026-0659) and `url` moved 2.5.8 → 2.5.9 (RUSTSEC-2026-0592).
  Lockfile only; `cargo audit` reports no vulnerability.
- The SketchyBar ring logo now comes from the same choice as the rows icon:
  the `sketchybar-app-font` glyph when
  `SHOWY_QUOTA_SKETCHYBAR_PROVIDER_ICON_MODE=font` maps one, otherwise the
  provider's CodexBar SVG rasterized to the rows' PNG. A provider with no
  glyph (Mistral, Muse, Command Code) used to show its two-letter sigil or a
  hand-picked `∞`/`⌘` in the ring; it now shows its CodexBar logo. The
  plugin no longer picks a ring logo of its own at declaration, so its
  `ring_logo_for_provider` copy and the shell app-font map are gone. Ring and
  rows also share one icon tint (an `unknown` incident now greys the ring
  logo and its popup dot, as it did the rows icon), one frame diff, one
  stale/degraded builder, one redeclare check, one payload parser, and one
  status reader.
- SketchyBar popup mode changes retry after a failed declaration. Click and
  global-exit handlers serialize their state changes and daemon sends, so an
  older delayed click cannot reopen a popup after the pointer leaves the bar.
- SketchyBar frame hashes advance only after the plugin's final `sketchybar`
  send succeeds. A failed or interrupted send keeps the last acknowledged
  frame, so the next tick retries the redraw.
- SketchyBar icon regeneration sends the complete image-enabled frame before
  acknowledging it. A restored PNG no longer leaves an unchanged icon hidden.
- Fetcher mkdir-lock recovery verifies the owner's PID and process start time.
  It retains a matching running owner regardless of lock or heartbeat age,
  preventing duplicate provider collection during long refreshes. A matching
  but hung owner keeps the lock until it exits or stops. PID reuse permits
  recovery without signaling the unrelated process.
- Usage parsing keeps positional placeholder windows with no numeric
  `usedPercent`, so a live sibling window still renders.
- Prompt output marks the selected provider stale when its carried-forward
  cache slice exceeds the stale horizon.
- The tmux and Zellij shell bars render from the cache first. They start
  `showy-quota-fetch` in the background only when the cache is older than the
  refresh interval, as the SketchyBar plugin does; before, every run waited on
  a fetch even with a fresh cache. A run now costs about 45 ms of CPU and 14
  process starts instead of 120 ms and 32 (at tmux `status-interval 5`, about
  1.4 s to 0.5 s of CPU a minute).
- `showy-quota-fetch` bounds each `codexbar` call with the native
  `showy-quota-render --run-bounded` instead of a `python3` wrapper (about 1 ms
  instead of 30 ms a call), and merges per-provider slices in one `jq` pass. A
  six-provider CLI refresh drops from about 0.70 s to 0.40 s of shell CPU.
  `python3` is no longer used by the fetcher; without `showy-quota-render` it
  falls back to `timeout`/`head` as before.
- A provider CodexBar returns with no error and no window object at all now
  draws in place as an errored provider instead of vanishing. A window whose
  `usedPercent` is null is still unused quota and stays idle.
  Muse Code reports no quota while its server withholds it; the bar used to
  drop it, and the pill jumped when it came back. The metrics JSON gives it
  the error message `quota unavailable`. `showy-quota-state` keeps it in
  `providerMetrics`, but excludes it from `providers` and `providerCount`.
- The SketchyBar plugin's per-tick work moved into `showy-quota-render`
  (`--emit sketchybar-frame`): the `sketchybar --set` arguments, click
  scripts, icon choice, the check for lost or misplaced items, and a diff
  against the frame sent last. The notch planner moved from jq to
  `--emit sketchybar-layout`. A tick sends only the providers whose arguments
  changed, in one `sketchybar` call; a tick where nothing changed sends nothing
  and skips the notch re-plan. With notch placement, `front_app_switched`,
  `display_change`, and `showy_quota_layout` only re-plan the split. Measured
  on a five-provider bar, a tick with nothing new: about 1.0 s of CPU and 84
  `sketchybar` calls before, about 0.06 s and one `sketchybar --query bar`
  after. `showy_quota_export_config` (every render path, tmux and Zellij
  included) no longer forks once per config variable.

### Fixed
- SketchyBar: when `showy-quota-render` is missing, the plugin clears a
  ring strip completely. Before, it removed only each unit's label spacer,
  so the bars painted over the next ring and the rings stayed frozen.
- Mistral's windows (`Included API`, `Monthly Plan`) get a pace mark on
  every surface. CodexBar sends them with a reset on the 1st of the next
  month but no window length; showy-quota now reads a Mistral window that
  resets at midnight on the 1st as one calendar month long, so its length
  shows as `31d` (or the month's days) instead of `?`.
- Model-pool providers (Antigravity): a headline window and the named extra
  window that mirrors it still pair when CodexBar reports their resets up to
  a minute apart, so the windows do not draw beside their own mirrors. Exact
  length and reset pairs come first, one extra window pairs with one headline
  window, and an independent limit with a near reset is not a mirror. A
  placeholder (`usageKnown: false`) or last-known extra window pairs only on
  its exact length and reset, so a pool CodexBar could not measure for a
  moment keeps its SketchyBar lanes.
- Lowering `SHOWY_QUOTA_MAX_USAGE_JSON_BYTES` no longer quarantines a valid
  cache as corrupt. The fetcher judges corruption against the built-in size
  limit, not the configured one.
- `showy-quota-render --from-cache` reads the cache under the usage JSON size
  limit. Before, it read a file of any size.
- A SketchyBar extra window that CodexBar stops sending no longer
  disappears. CodexBar drops a window when its second endpoint fails
  (Cursor's Grok Bot comes from `get-sand-usage-status`), so a selected
  window flickered in and out. The fetcher now keeps the last measured
  window, stamped with its measurement time (`showyQuotaLastKnownAt`), until
  CodexBar sends it again or its reset passes (one window length when the
  reset does not parse); a kept window never grows a record past the larger
  of the two CodexBar sent, nor the payload past its cap. The SketchyBar rows
  and ring draw it stale: grey with no
  pace, never blocking or blocked, and as a stale unit with its own age in
  the popup when it is a unit of its own. It
  never counts as a provider's worst window or raises a low-quota alert. The
  terminal strips, the vertical view, the prompt, templates, and
  Waybar/Polybar have no per-window stale style, so they treat it as unknown,
  as before the carry. The provider's other windows stay live.
- Reset credits: the SketchyBar ring popup counted used or expired credits
  when it dated the next expiry, while the state document counted only
  available ones. Both now count available credits only.
- SketchyBar ring popups explain the countdown of a unit with bars as the
  bar's (`… = time until the bar resets`) and an empty lone ring as an empty
  pool; the two cases were swapped.
- The SketchyBar ring body no longer hides a provider's own ring behind an
  extra window. It dropped a positional window whenever an
  `extraRateWindows` entry had the same `windowMinutes` and reset string, as
  if the extra were a copy. Claude's "Fable only" weekly limit resets at the
  same instant as the all-models Weekly, and CodexBar's whole-second
  `resetsAt` lands on `…:59:59Z` or `…:00:00Z` per fetch, so after the 5h
  window went away the strip changed between a lone "Fable only" ring and
  both rings. The ring now draws each provider from its
  primary/secondary/tertiary windows, plus only the windows
  `SHOWY_QUOTA_SKETCHYBAR_EXTRA_WINDOWS` selects; Antigravity keeps its G / C
  pool units. The rows body takes its lanes from the extras only for
  Antigravity; for any other provider, separate pools on one billing cycle
  (Doubao's other plans, Factory's Core pool) no longer replace the
  positional lanes.
- `showy-quota serve stop` exits 1 and names the PID when the managed
  `codexbar serve` will not exit, instead of exiting 0 with no message. The PID
  record is kept for `showy-quota serve status`.
- A failed generation-stamp write after the cache payload is published no
  longer reports the refresh as failed. Fetch removes the stale stamp, prints a
  warning, and clears the serve and CLI failure records.
- `showy-quota pick` tells "no provider qualifies" (exit 1) apart from a
  missing renderer or an unreadable cache (exit 2, with the cause on stderr).
- `showy-quota guard` exits 2 (unusable data), not 3 (usage error), when `jq`
  is missing. `run -h` lists `run`'s own exit codes.
- The SketchyBar plugin refuses an image cache directory that is a symlink, not
  owned by you, or group/world-writable, matching the fetch cache check.
- Native cache reads retain legacy `cache@1` envelopes and mixed-validity
  provider arrays. State explanations keep every raw record, while metrics
  and render plans retain usable siblings. New publications still require
  validated records and complete provider measurement metadata.
- The fetcher no longer lets CodexBar's offline fallback wipe a provider's
  last-known usage. When Antigravity's live probes fail (seen under heavy
  load), CodexBar answers with no error, no positional window, and one
  `usageKnown:false` placeholder (`antigravity-offline-conversations`); that
  record replaced the good slice and every surface dropped Antigravity, and
  each drop and return fully redeclared the SketchyBar ring strip. A record
  that measured nothing — no numeric positional window and only
  `usageKnown:false` extras — now keeps the previous usage and its
  `providerMeta` time, exactly like an error-only record, so the provider
  goes stale in place instead of vanishing. The standalone Zellij plugin
  applies the same rule (shared `carry_last_known_usage` in the core) on
  both its serve and per-provider CLI paths (a carried serve slice now ages
  into its own stale mark while other providers keep the snapshot fresh);
  its CLI path previously also replaced last-known usage with an error-only
  record.
- SketchyBar ring mode: a plugin run that stopped between the probe's
  `--add` and `--remove` left an empty ring beside the strip. Probes now draw
  off, and each tick removes probe items whose run is gone. A probe that gets
  no reply (SketchyBar drops replies over 100 ms under load) keeps the
  previous body instead of falling back to rows, so the strip no longer
  flips to rows and back under load. The daemon identity for the hourly
  probe marker skips `sketchybar` client processes.
- Stale data: the limit was `2 × SHOWY_QUOTA_REFRESH_SECONDS`, which left no
  room for the fetch itself. Under load one CLI fetch took 64 s instead of
  18 s, the cache crossed 240 s mid-fetch, and every surface greyed out. The
  limit is now `2 × SHOWY_QUOTA_REFRESH_SECONDS +
  SHOWY_QUOTA_CODEXBAR_CLI_TIMEOUT_SECONDS` (260 s by default) in the shell,
  the renderer, and `showy-quota-state`.
- SketchyBar: a finished background fetch now triggers a redraw, so fresh data
  shows at once instead of on the next `UPDATE_FREQ` tick (up to 60 s later
  with a 60 s tick). Only a fetch that wrote a new cache triggers.
- SketchyBar: every SketchyBar start (boot or `--reload`) dropped the first
  ring declare with `codex: unbound variable`. The bootstrap exports every
  scalar `SHOWY_QUOTA_*` variable to the plugin, including the provider
  registry's "loaded" flag, but never its arrays, so the child skipped the
  registry. The registry now guards on the array itself, so every child
  (the plugin, the background fetch) builds its own.
- SketchyBar ring mode: two concurrent capability probes (a layout event and
  the timer tick) shared one probe item, so one run removed the other's probe
  and both fell back to rows; the strip showed rows for a minute or more and
  then redeclared the rings. Each probe now uses its own item.
- SketchyBar: a plugin run that outlived `sketchybar --reload` could re-add
  provider items before the rc re-added its earlier left items, and the
  bootstrap's redeclare then lost the render lock to it, so the pill drew over
  `front_app`. Any showy-quota item listed before `showy_quota.trigger` now
  forces a redeclare, which puts the items back after it.
- SketchyBar: a provider-set change rebuilt the items with one `sketchybar`
  call per item. One live rebuild ran for about a minute, and the pacing
  markers stayed off until it finished. The rebuild is now one call.
- SketchyBar: the render lock compared process start times in the caller's
  locale, so a manual plugin run from a shell with `LANG` set read the live
  render's lock as stale and ran beside it. The start time now uses the C
  locale.
- SketchyBar: the ring capability probe trusted the exit code of
  `sketchybar --add ring`, which stock SketchyBar also accepts (as a generic
  item), so stock bars wrongly selected ring mode. The probe now queries the
  probe item back and requires `"type": "ring"`, and removes the stray probe
  item on stock. The capability marker is tied to the running daemon
  (pid, start time, command), so swapping the SketchyBar binary re-probes
  instead of trusting a stale marker for an hour.
- SketchyBar: clearing one body iterated a saved provider list, so rows for
  a provider that left the filtered set (or a switch the previous tick never
  recorded) lingered outside the bracket forever. Both bodies are now swept
  by anchored `showy_quota.*` name patterns on every clear, and every rows
  redeclare sweeps strays before declaring the desired set.
- SketchyBar: the ring hover command was unquoted, so a plugin path with
  spaces broke hover. Both words are now single-quoted. The hover state file
  also had an ordering hole: a delayed exit event could overwrite a newer
  entry and close the popup while the pointer was still over the unit.
  Writers now claim the state only when no newer event recorded first, and
  write atomically; the 0.35 s debounce is unchanged. "Newer" compares pids
  modulo the macOS wrap at 99999, and a record blocks only for 2 s: a plain
  numeric compare let one large pid, left in the state file before the wrap,
  refuse every later event, and hover stopped working until the file was
  removed. Legacy `word pid` records count as stale.
- Fetcher: a fresh error record that carried its own usable usage exactly
  equal to the cached usage was marked carried-forward, freezing
  `providerMeta.updatedAt` at the older fetch. Carried-forward now means the
  merge preserved the slice (the fresh record had no usable usage), so fresh
  data keeps its own timestamp.
- Metrics: a provider with both an error and a renderable window was dropped
  from `--emit metrics`, hiding the outage from `showy-quota-state --json`
  `providerMetrics`. It now reports an error metric, matching the rows and
  ring bodies, which draw an errored provider greyed with no lanes.

## [0.9.0] — 2026-09-23

### Upgrading
- **Rebuild and reinstall the WASM plugin.** Run `make plugin` and
  `make install-plugin`, then `zellij action start-or-reload-plugin`, reload, or
  open a new tab — a running session keeps the cached module. If you are on
  Zellij 0.44, stay on showy-quota 0.8.1 until you upgrade Zellij.
- **Rebuild `showy-quota-render`.** `showy-quota pick`, `prompt --format`, and
  `--emit template` call render modes that only the new binary has. On a
  symlink/dev install the shell side goes live on `git pull`, so run
  `make install-bin` (or `make install-copy` for a copied tree).
- **Reload SketchyBar** after updating, so the bootstrap subscribes the item to
  the new `showy_quota_refresh` event that `showy-quota refresh` triggers.
- **Optional: shell completions.** Run `make install-completions`. zsh needs
  `${XDG_DATA_HOME:-$HOME/.local/share}/zsh/site-functions` on `fpath` before
  `compinit`.
- **Check for the two removed settings before upgrading.** Run
  `grep -rn 'SHOWY_QUOTA_CODEXBAR_SERVE_PORT\|PILL_RADIUS\|PILL_HEIGHT' ~/.config`
  and your `sketchybarrc`. Neither removed name warns when set — a stale
  `SHOWY_QUOTA_CODEXBAR_SERVE_PORT` is simply ignored, and the port comes from
  `SHOWY_QUOTA_CODEXBAR_SERVE_URL`, so fold any custom port into that URL.
  `showy-quota --check-config` now lists unknown `SHOWY_QUOTA_*` keys in
  `config.env`, which catches the first one there.

### Added
- `showy-quota next-reset [--provider ID] [--window W] [--epoch|--seconds|--json]`
  prints the time until a quota window resets, so `at`, cron, systemd, and CI
  can schedule work for the refill. It exits 1 when the reset is unknown.
- `showy-quota run [guard options] -- <command...>` runs a command only when
  its guard passes and forwards the command's exit code. With `--wait-max`,
  a breach waits for each known reset and checks again while the budget lasts.
- `showy-quota pick` prints the renderable provider with the most remaining
  quota (`--format id|json`, `--min-remaining`), computed in the native
  renderer (`showy-quota-render --emit pick`). It exits 1 when none qualifies.
- `showy-quota refresh` forces a cache refresh, then nudges each host bar that
  is running: SketchyBar (new `showy_quota_refresh` event), tmux
  (`refresh-client -S`), and the shell Zellij pipe feeder. The standalone WASM
  plugin has no pipe API and refreshes on its own timer.
- `showy-quota serve status|restart|stop` (and `showy-quota-fetch
  --serve-status [--json]` / `--restart-serve`) inspect and control the managed
  CodexBar serve. Status reads the pidfile, `/health`, failure stamps, and cache
  state; it never calls `/usage`. Restart refuses when serve management is off
  or the URL is not loopback.
- `showy-quota-render --emit template --format SPEC [--join SEP]` and
  `showy-quota prompt --format SPEC` expand user templates (`{provider}`,
  `{sigil}`, `{used}`, `{remaining}`, `{countdown}`, `{class}`, `{window}`,
  `{stale}`), so a new host surface needs no core change. The default prompt
  output is unchanged.
- `showy-quota-state --json` and `showy-quota --diagnose --json` carry
  `"schemaVersion": 1`, and `share/schema/showy-quota-state.schema.json`
  publishes the state contract (checked against every fixture in `make test`).
- `showy-quota-state --explain [--json]` gives each cached provider a reason
  code (`included`, `excluded_by_allowlist`, `excluded_by_denylist`,
  `invalid_id`, `error_record`, `no_numeric_usage_window`) and its order rank;
  `--diagnose` lists the same decisions.
- `showy-quota --check-config [--json] [--redact]` reports rejected or clamped
  config values with the value actually used, plus unknown `SHOWY_QUOTA_*`
  keys in `config.env`, and exits 1 when it finds any. `--diagnose` shows the
  same issues (`configIssues`). Recording costs the hot path no process spawns.
- Opt-in `SHOWY_QUOTA_FRESHNESS=age|source|age+source` (KDL `freshness`) adds
  a compact suffix such as `42s`, `3m`, `serve`, or `cli` before the stale
  threshold; after it, the existing stale marker applies unchanged.
- Opt-in `SHOWY_QUOTA_SEVERITY_GLYPHS=true` (KDL `severity_glyphs`) adds ASCII
  `+`, `!`, or `x` to good, warn, and bad bars so severity survives `NO_COLOR`,
  and a bundled `monochrome` high-contrast theme enables it.
- Provider sigils, the default display order, and SketchyBar font icons now
  come from one registry, `share/providers.tsv`, read by both shell and Rust.
  Rendered output is unchanged on every fixture.
- Standalone Zellij plugin: a tab that becomes visible repaints at once and,
  when its data is at least one interval old and nothing is in flight, starts
  the same probe a timer tick would. Fresh tabs add no probes and no timers.
- `showy-quota --grant-zellij --dry-run` prints what a grant would write and
  each key's current status without touching `permissions.kdl`;
  `--grant-zellij --check` reports each key and exits 0 only when one grants
  every requested permission.
- Serve-only mode is documented as a supported Zellij setup
  (`manage_serve false`, `cli_fallback "off"`, `WebAccess` only), with
  `adapters/zellij/layout-pane-serve-only.kdl.fragment`. `--diagnose` gains a
  `CodexBar serve` section (JSON `serveProbe`) that probes `/health` at the
  configured loopback serve URL; it never calls `/usage`.
- Bash, zsh, and fish completions for `showy-quota`, `showy-quota-fetch`, and
  `showy-quota-state` (`make install-completions`, included in
  `make install-all`).
- `docs/plugin.md` lists the `serve_refresh_seconds` KDL key.
- A failed refresh can now explain itself. The SketchyBar background cycle runs
  the fetcher with stderr on `/dev/null`, so `SHOWY_QUOTA_DEBUG` never reached
  it and a provider could go grey with no record of why. Set
  `SHOWY_QUOTA_LOG_FILE=<path>` to append every log line with an epoch and pid
  (opt-in, cold path only), and each `provider-failures/<id>` stamp now carries
  `rc=<code>` on a second line: `124` hard timeout, `125` output cap,
  `unrenderable` no usable window, anything else straight from `codexbar`. The
  first line stays a bare epoch, which is all the backoff check reads.
- Per-provider cache freshness. A provider whose own refresh fails no longer
  presents its preserved slice as freshly fetched: publishes carry
  `providerMeta` (source plus timestamp per provider, `showy-quota/cache@2`),
  each stale provider renders like a wholly stale strip (grey chunk, no
  pacing marker) while the rest keep their colors, and
  `showy-quota-state` gains `providerFreshness` (`source`, `updatedAt`,
  `ageSeconds`, `stale` per rendered provider). A degraded marker now shows
  whenever any rendered slice is CLI-sourced, including mixed serve/CLI
  publishes. The standalone plugin applies the same per-chunk staleness from
  its own per-provider record timestamps. The marker answers "is a
  CLI-sourced slice visible": metadata for a filtered-out or absent provider
  no longer paints it. Incident indicators are normalized once, so metrics,
  the strip tint, and SketchyBar agree; a malformed `status` block can no
  longer hide valid quota windows.
  Error rows tint their SketchyBar icon with the warning color and keep the
  status-page click even when no icon image is available. No new
  configuration.
- The empty strip now says why it is empty. `AI idle` stays for unused
  quota, `AI none` means CodexBar published no providers, and `AI filtered`
  means the allow/exclude lists removed everything. `showy-quota-state`
  publishes the matching `emptyReason` (`idle`, `no-providers`,
  `filtered`, `unavailable`, or null when something rendered).
- CodexBar incident status is visible everywhere. `providerMetrics` carries
  each provider's `status` block (indicator and URL), the terminal strip
  tints the incidented provider's sigil pill while the bars still read real
  remaining quota, and SketchyBar already tints its icons. Provider errors
  that CodexBar cannot read at all also keep their place in the SketchyBar
  bar as an error label with no lanes, instead of vanishing.
- `showy-quota guard --no-fetch` now evaluates the cache as-is without starting
  provider collection. Agent hooks can use it with a separately warmed cache
  instead of paying for a synchronous CodexBar request before each tool call.
- `showy-quota --diagnose --redact` makes diagnose output paste-safe. `--diagnose`
  exists to be pasted into bug reports, but it prints your absolute paths, cache
  layout and serve URL to whoever receives the paste. `--redact` collapses each
  absolute path to `<path>/<basename>` and each URL to `<scheme>://<host>:<port>`,
  while keeping everything a maintainer actually reads: basenames, ports,
  versions, counts, provider ids, theme names and booleans. It covers both the
  text and `--json` modes, including the tool-path and env-knob sections, and
  the JSON gains `"redacted": true`. The default is unchanged — a bug report
  needs the real layout — and the unredacted text output now says so on its
  first line. A test asserts no absolute path survives anywhere in a redacted
  payload.
- `--diagnose` now reports the resolved CodexBar path and version plus the
  effective `SHOWY_QUOTA_MANAGE_SERVE` value. With manage-serve on (the
  default) showy-quota starts that exact binary as a long-lived process, so a
  bug report should name which build was running.
- `showy-quota-render --emit vertical`: the same quota data on the other axis —
  one line per quota window instead of one line per provider — for surfaces that
  own rows rather than columns (an SSH session on a phone, a tall sidebar pane).
  Every window gets a full-height `█` bar, its horizon label, its own remaining
  percent and its own countdown, so nothing is encoded in
  half-block/sextant/octant sub-rows and no octant-capable terminal is needed. A
  full line is 43–45 columns at the default `SHOWY_QUOTA_VERTICAL_BAR_WIDTH=16`
  (min 8) — the widest sigil and horizon label in the snapshot set the rest — so
  it does not wrap on a phone. The renderer prints one frame; cadence stays with
  the caller.

  Three strip conventions are dropped here, because each compresses information
  this view has room to state outright: long-horizon windows are **not dimmed**
  (the horizon is printed in its own column, so dim would only cost contrast on
  the row's primary reading), pacing markers are a `│` **tick over the track**
  rather than a coloured cell (a marker can no longer be mistaken for usage or
  punch a hole in a full bar), and any cycle of four weeks or more is labelled
  `1mo` rather than a raw `30d`/`31d` day count that invites a meaningless
  comparison.

  Window selection keeps every real measurement and no duplicates: positional
  slots are never collapsed into each other (Cursor's Total/Auto/API report one
  identical reset, horizon *and* usage yet are three pools), an extra that only
  republishes a kept window is dropped but **hands over its title**, so
  Antigravity's two weekly slots read `7dᴳ`/`7dᶜ` instead of losing the only
  thing that distinguishes them. A superscript tag is added only where a horizon
  cannot identify a window on its own.

  `SHOWY_QUOTA_VERTICAL_SORT=urgency` flattens the provider blocks so the window
  closest to running out is the first line (ties keep CodexBar's slot order);
  `provider` (default) keeps the blocks with one blank line between them.
  `SHOWY_QUOTA_VERTICAL_RESET_CLOCK` appends each window's local reset clock
  (`11:54`), answering *when* for rows that all read `1d`. It is on by default:
  the six columns it costs are columns this view has, and a clocked line still
  fits a phone. Set it to `0` to trade the wall time back for the width.
  Strip-level `stale`/`⚠cli` glyphs move to their own trailing line, and a stale
  snapshot now suppresses only the pacing markers — every countdown survives,
  greyed.

### Changed
- **The standalone Zellij plugin now requires Zellij 0.45 or newer.**
  `zellij-tile` moved 0.44.3 → 0.45.0. Zellij guarantees only that a plugin
  compiled for an *older* Zellij runs on a newer server, not the reverse, so an
  older server is no longer supported. The bump also shrinks the plugin's
  `wasm32-wasip1` dependency graph from 259 normal crates to 136: `clap` moves
  3.2.25 → 4.6.6, which drops `atty` and `proc-macro-error` entirely.
- `.cargo/audit.toml` no longer waives any advisory. All three ignores
  (RUSTSEC-2024-0375, RUSTSEC-2021-0145, RUSTSEC-2024-0370) existed only for
  crates `zellij-tile 0.45.0` no longer pulls. `cargo audit` produces identical
  output with and without an ignore list.
- `make check-deps` is the single source of truth for the `bash` and `jq`
  version floors. `make doctor` depends on it and CI runs it, so a passing local
  install and a passing CI leg now mean the same thing. `jq` gains a stated
  floor of 1.6; `doctor` also reports the ImageMagick and CodexBar versions it
  found, and advises when ImageMagick is below 7.1.1.
- `renovate.json` carries an actual policy instead of a bare schema line:
  `config:best-practices`, weekly grouped Cargo and GitHub Actions updates,
  monthly lockfile maintenance, and unscheduled vulnerability alerts. A
  `zellij-tile` bump is never batched and its PR carries the audit/graph/minimum-
  Zellij re-review checklist that this release had to perform by hand.
- `cargo-audit` and `shellcheck` are pinned in CI, and Renovate custom managers
  keep both pins current. `cargo audit` decides whether a build is reported as
  vulnerable, so it is now treated as a supply-chain input like any other.
- `release.yml` permissions are least-privilege. `id-token: write` and
  `attestations: write` were granted workflow-wide, letting every step in every
  job — including third-party actions — mint an OIDC token. They are now scoped
  to the one job that attests; `package` gets `contents: write` only, and
  `smoke` drops to read.

### Fixed
- The 12 AM and 12 PM arms of reset-description parsing are now covered in both
  the Rust core and the shell mirror. Both are special-cased (12 AM means hour
  0, 12 PM means hour 12) and neither had a test, so a regression would have
  shifted a provider's countdown by twelve hours in silence. Verified by
  mutation: deleting either arm fails the new test.
- A managed `codexbar serve` can no longer be started on a different port from
  the one showy-quota probes. See the removal note below.
- `showy_quota_now_epoch` now has direct coverage for malformed
  `SHOWY_QUOTA_NOW_EPOCH` values (`abc`, `-1`, `" 123 "`, empty, `1e9`, `12.5`,
  `0x10`). It pins the clock for every freshness and stale decision, so a junk
  override silently honoured would poison cache-age and stale rendering
  everywhere; each case must fall back to the real clock, and a valid override
  must still be honoured exactly.
- **`--diagnose --redact` no longer reports `"redacted": true` over an
  unmasked value.** Review found seven paths that reached a paste intact: the
  JSON `codexbarProbe.command`, the text cache-probe line, the `state` payload
  (provider error messages arrive from CodexBar and quote the URL or path they
  failed against), `config.theme` in both modes, `manage serve`,
  `codexbarProbe.version` (a configured binary prints whatever it likes), and a
  value mixing prose with a URL, where a `://` anywhere made everything before
  the scheme a literal prefix. A control that claims safety it does not have is
  worse than no control, so masking now covers absolute, `~user`, bare
  `~user`, relative, `/Users`- and `/home`-anchored, IPv6-bracketed,
  `%q`-escaped and userinfo-bearing forms. The port survives a query string
  (`http://<host>:8080`), a bare command name stays readable, and the
  unredacted default is unchanged. 24 assertions cover the shapes.
- The vertical view keeps provider order when two windows tie under
  `SHOWY_QUOTA_VERTICAL_SORT=urgency`. It compared the rendered sigil first, so
  the default `codex,claude` order rendered `CL` before `CX` — contradicting
  the documented tie behaviour, with no assertion on a cross-provider tie.
- A far-future `resetsAt` can no longer abort the renderer. `reset_clock` used
  the panicking `to_offset`, so `9999-12-31T23:59:59Z` with a configured
  `+14:00` (Kiritimati, not an extreme) killed the process for a payload it
  only displays. The clock now degrades to blank. Verified by mutation.
- `make test` rebuilds the renderer when its sources change. The suite built
  `target/release/showy-quota-render` only when the file was **absent**, so a
  stale binary silently tested old code — which is why the colour failure below
  reproduced in CI but not locally. `$(RENDER_BIN)` is now a real file target
  with the crate sources as prerequisites, and `make test` depends on it.
- `test/render_test.sh` no longer inherits colour, locale or umask from the
  shell that runs it. The renderer disables colour when `NO_COLOR` is set
  **or** `TERM` is exactly `dumb`, and `SHOWY_QUOTA_FORCE_COLOR=1` overrides
  both the other way, so a terminal or agent harness setting any of them
  flipped the ANSI that the `--emit vertical` assertions parse: the suite
  passed locally and failed in CI, which sets none. The harness now clears all
  four, pins `TERM`, pins `LC_ALL=C`/`TZ=UTC` so the `date`-backed meridiem
  parser cannot disagree with its Python expectation because of the host locale
  (under `fa_IR` the shell side returned nothing at all), and pins `umask 022`
  because config sourcing refuses a group/other-writable file — under a `0000`
  umask the suite wrote 0666 fixtures and failed its own palette tests.
- `make check-deps` enforces the floors it prints. `JQ_MIN` was interpolated
  into the message but not the comparison, so raising it changed the text only;
  `doctor` likewise advised a 7.1.1 ImageMagick floor while testing `major < 7`,
  letting 7.1.0 pass unwarned. Both now derive from their variables.
- `make ci-gates` runs `check-deps`, so the local gate matches CI's nine steps
  rather than eight, and its `cargo-audit` hint pins the same version the
  workflows install. Renovate manages all four pin sites.

### Removed
- **`SHOWY_QUOTA_CODEXBAR_SERVE_PORT`.** The port now always derives from
  `SHOWY_QUOTA_CODEXBAR_SERVE_URL`. The override was not merely redundant: it
  fed `codexbar serve --port` while `/health` and `/usage` were probed at the
  URL's port, so a disagreeing pair started a server on one port and polled
  another. Put the port in the URL instead. The Zellij plugin's KDL `serve_port`
  key is unaffected — plugin configuration is a separate plane by design.
- **Bare `PILL_RADIUS` / `PILL_HEIGHT` forwarding in the SketchyBar bootstrap.**
  The unprefixed names collide with other SketchyBar components and with
  ordinary shell environment variables, which produced silent layout changes.
  Use `SHOWY_QUOTA_SKETCHYBAR_PILL_RADIUS` / `_PILL_HEIGHT`, which were always
  the documented knobs and still win.
- The Zellij plugin's undocumented `fallback_command` configuration alias. Use
  `cli_command`.
- Dead SketchyBar `showy_quota.<provider>.bar` item teardown. No version of the
  plugin has created that item.
- Makefile retargeting for the long-deleted root `sketchybar/` directory, and an
  ignored fourth argument to `showy_quota_primary_label`.

## [0.8.1] — 2026-08-17

### Upgrading
- **Rebuild `showy-quota-render` for the countdown-label fix.** The label fix
  below lives in the binary, while the SketchyBar icon fixes live in the shell
  plugin. On a symlink/dev install the plugin goes live the moment you `git
  pull`, so a stale 0.8.0 binary keeps printing `?` for Antigravity until you run
  `make install-bin` (or `cargo build --release -p showy-quota-zellij-core --bin
  showy-quota-render`). No cache or config migration: `usage.json` is unchanged,
  and the bumped icon-cache version evicts the blank PNGs on the next tick.

### Fixed
- SketchyBar provider icons no longer render as an invisible slot. ImageMagick's
  internal `MSVG:` decoder cannot rasterize stroke-only paths (`fill="none"`),
  which covers roughly a third of CodexBar's `ProviderIcon-*.svg` files
  (`commandcode`, `deepseek`, `grok`, `kimi`, `mistral`, `openrouter`,
  `perplexity`, `xai`, …); it exits 0 with a fully transparent image, so the
  drawn-sigil fallback never fired. The plugin now prefers `rsvg-convert`
  (librsvg) when installed and treats a fully transparent raster as a failure,
  so a provider without a usable SVG gets its two-letter sigil icon instead of
  nothing. `ICON_CACHE_VERSION` is bumped to `4` to evict the blank PNGs, and
  `make doctor` / `make diagnose` now report `rsvg-convert`.
- The drawn two-letter sigil fallback icon now renders on an ImageMagick built
  without the fontconfig delegate (the Homebrew default), where `magick -list
  font` is empty and bare `-annotate` failed with ``unable to read font `'``.
  The plugin resolves a concrete font file (override with
  `SHOWY_QUOTA_SKETCHYBAR_ICON_FONT_FILE`) and draws a plain disc when no font
  is readable, so a provider without a usable SVG always gets a visible,
  clickable slot. Drawn icons are also published untinted, because the recolor
  path flattens an icon to its alpha shape and erased the sigil letters.
- The SketchyBar countdown label no longer reads `?` for a provider that has a
  live reset. It was taken from assembled lane 0, which the pooled layout
  replaces with an `extraRateWindows`-derived row — and that row can be a
  `usageKnown:false` placeholder carrying no reset, as Antigravity emits for both
  5-hour pools once its weeklies are exhausted. The label now reads the
  positional primary slot, the same source as the terminal strip, so SketchyBar
  and the tmux/Zellij strips agree (`2d`, not `?`). Lane geometry is unchanged:
  the placeholder still draws as an empty, marker-less track.

### Security
- `actions/attest-build-provenance` is repinned from `v4.1.1` to `v4.2.2`
  (`4d10147`) in `release.yml`. This is the action that signs the WASM plugin's
  build provenance, so its pin is refreshed deliberately rather than left to
  drift behind upstream fixes.
- `time` is bumped `0.3.53` → `0.3.55` (and `time-macros` `0.2.31` → `0.2.32`).
  Upstream fixed panics on out-of-range `from_unix_timestamp_nanos` and
  `checked_to_offset`, an overflow when deserializing timestamps, and
  out-of-bounds deserialization input. That is the code path every CodexBar
  `resetsAt` value reaches, so a hostile or corrupt payload had a panic surface
  the renderer's own epoch clamping did not cover. Lockfile-only; the manifest
  requirement is unchanged.

## [0.8.0] — 2026-08-06

### Upgrading
- **Rebuild `showy-quota-render` when you update.** The cache payload format
  changed (see Changed), and a 0.7.x `showy-quota-render` cannot read a 0.8.0
  envelope. On a symlink/dev install the shell scripts under `bin/` go live the
  moment you `git pull`, while `showy-quota-render` stays stale until it is
  rebuilt — so the fetcher starts publishing envelopes that the old binary
  rejects. Run `make install-bin` (or `cargo build --release -p
  showy-quota-zellij-core --bin showy-quota-render`) as part of the update.
  Until you do, every surface degrades to its no-data state rather than showing
  wrong numbers: the tmux and Zellij strips render `AI ?` and the SketchyBar
  items tear down, with the stale/degraded markers still reflecting the cache.
  `make install-copy` installs are unaffected because the binary and the scripts
  update together.

### Added
- A rows view alongside the single-line strip renderers: `render_rows` /
  `emit_rows` return `RenderedRow` values carrying each chunk's text plus the
  severity band used to colour it, and rejoining the rows reproduces the strip
  byte-for-byte. `Palette::severity_color` lets a surface reproduce a band's
  exact hex without re-deriving thresholds or dim scaling, and `Severity` is now
  exported so callers can name bands. `collect_units` is shared by the strip and
  rows paths so both order units identically.

### Changed
- **Cache format.** `usage.json` is now an envelope,
  `{"schema":"showy-quota/cache@1","source":…,"providers":[…]}`, published with a
  single `rename(2)`. Payload and source are therefore inseparable, which makes
  mixed-generation reads structurally impossible rather than merely unlikely. A
  bare top-level array is still accepted everywhere a payload is read (existing
  caches, and raw `codexbar usage --format json` passed to `--json`), reported as
  `source=unknown` and rewritten as an envelope on the first refresh. Downgrading
  to 0.7.x will not understand an envelope, so it re-fetches.
- Payload validation tolerates mixed validity: a single malformed provider record
  is dropped instead of discarding the whole payload, so one bad record can no
  longer blank every healthy provider. Non-array, unparseable, oversize, and
  all-records-invalid payloads are still rejected, and an empty provider array
  stays valid because "no enabled providers" is a real published state.
- Error chunks are centred to the lane width, so an error aligns with the data
  chunks beside it instead of butting against its provider sigil.
- Boolean configuration accepts `1`/`true`/`yes`/`on` and `0`/`false`/`no`/`off`
  in Bash, the Rust core, and the plugin, which previously disagreed (Bash
  accepted only `1`). An unrecognised value warns on stderr instead of silently
  taking the default.
- Malformed palette hex degrades with a stderr warning and the documented default
  on both ends. Previously a typo in one `SHOWY_QUOTA_PALETTE_*` override aborted
  every shell render, while the Rust side silently rendered black.
- `guard --wait-max SECONDS` now clamps its sleep into the stated budget. It
  previously added an unconditional 30s grace *after* the bound check, so it could
  block ~30s past the limit callers relied on; `docs/automation.md` is corrected.

### Removed
- `SHOWY_QUOTA_SOURCE_FILE` and the separate `source` cache file. The source now
  travels inside the payload envelope; any leftover file is cleaned up on publish.

### Fixed
- A mixed-generation cache race: the publisher wrote `usage.json` before `source`
  while every reader read payload before source, so a client could pair a fresh
  payload with stale metadata and classify serve-sourced data under CLI-fallback
  rules (or the reverse). `cache.rs` also documented the opposite commit order to
  the one the fetcher used.
- The Zellij watchdog and the `showy-quota-fetch` timeout wrapper no longer orphan
  processes when the parent is signalled: the watchdog's `EXIT` trap stops the
  timer and the whole child tree before removing its temp dir, and the Python
  wrapper cleans up on `SIGINT`/`SIGTERM` and on unhandled exceptions. Cleanup is
  scoped to abnormal exit, so a helper a command legitimately leaves running
  survives a successful call.
- The watchdog timer's `sleep` grandchild is reaped too. It previously outlived the
  script holding the inherited stdout write end, so capturing the watchdog through
  a pipe blocked until the timeout elapsed even after the command finished.
- Cleanup no longer signals a pid or process group it has already waited on; a
  reaped pid is free for the kernel to reuse, and the `setsid` path signals a whole
  group.
- The output-cap path returns 125 again instead of a bare `rc=1`. `killpg` answers
  `EPERM` (not `ESRCH`) on a zombie-only group on macOS, which escaped the cleanup
  helper as an unhandled `PermissionError`.
- SketchyBar temp icon files are registered in the parent shell, so the `EXIT`
  trap can actually remove them; `provider_icon_png` ran in a command-substitution
  subshell whose `ICON_TMP_FILES` writes were discarded. Its final `mv` is checked,
  so a failed publish no longer returns a path to a nonexistent icon.
- `showy-quota-statusline` forwards its arguments, so `--help` and option
  overrides reach the renderer instead of being silently dropped.
- The fetcher enforces the 64-character provider-id cap that `lib/common.sh` and
  the Rust core already applied.
- A whitespace-prefixed cache envelope is no longer emitted verbatim as a JSON
  object to consumers that require a bare array.

### Security
- Relaxing payload validation to drop invalid records broke an ordering invariant
  four call sites in the Zellij plugin relied on (`records.len() == array.len()`
  with identical order). Because the validated list is a strict subsequence,
  zipping it against the raw array bound one provider's validated id to another
  record's data: a hostile reply to `codexbar usage --provider codex` could render
  another provider's row while the queried provider's row silently disappeared.
  Records are now paired with their original array index, and a per-provider reply
  carrying anything beyond the validated records is rejected.
- The envelope's `source` is constrained to `serve`/`cli`/`unknown` in the Rust
  core as it already was in the shell, since `usage.json` is a data document and
  `CacheFreshness.source` is public API.

## [0.7.0] — 2026-07-22

### Security
- Config/theme `.env` files are now dot-sourced only when the resolved target is
  a regular file owned by the current user and not writable by group or other
  (SSH-style). Symlinks are still followed (chezmoi-style deployment keeps
  working), but a foreign-owned or group/world-writable config can no longer
  inject shell code; the file is skipped with a stderr warning.
- `showy-quota-fetch` refuses to publish into a cache dir that is not private
  (foreign-owned or group/other-writable), closing a local cache-poisoning path
  into `usage.json`/`status.url`. The SketchyBar image cache dir is created
  `0700`.
- The standalone Zellij plugin's loopback-serve URL check parses the authority
  before `?`/`#`, so `http://evil.com?@localhost` no longer bypasses the
  loopback guard (SSRF).
- The plugin keeps `permissions_granted` false until `PermissionRequestResult`,
  so no WebAccess/RunCommands/OpenTerminals work runs during the consent prompt.
  `--grant-zellij` now emits the minimal permission set (WebAccess only unless
  `--manage-serve`/`--cli-fallback` opt in) and refuses to write permissions for
  an absent `.wasm` without `--force`.
- `SHOWY_QUOTA_SKETCHYBAR_CLICK`, cached CodexBar `status.url`, and
  `SHOWY_QUOTA_CODEXBAR_RESOURCES` are validated before reaching `sh -c`,
  `open`, or ImageMagick; the agent-CLI statusline routes `SHOWY_QUOTA_BAR_BIN`
  through `showy_quota_valid_bin`; `SHOWY_QUOTA_ZELLIJ_PLUGIN` is validated
  before `zellij pipe --plugin`.
- Provider error messages are redacted (emails, token/cookie/Authorization
  fragments, `$HOME` username) before appearing in `showy-quota-state` JSON and
  `--diagnose` output that users paste into bug reports.
- A shared 5 MiB usage-JSON cap now bounds the CLI-fallback capture, cache
  validation, and the native `parse_usage_payload`, matching the existing
  `/usage` HTTP cap. CI runs `cargo audit` on every matrix leg and before every
  release tarball build.
- The Rust core metrics renderer now redacts credentials and identity material
  (emails, bearer/token/hex runs, `Cookie:`/`Authorization:` headers, and the
  `$HOME` path) from provider error messages, so `--emit metrics` and plugin
  output match the shell-state redaction instead of leaking through a second
  path.
- The `showy-quota` guard/prompt provider-id parser applies the same strict rule
  as the data plane (rejects leading `-`, `.`/`..`, and ids over 64 chars) via a
  shared `showy_quota_valid_provider_id` helper.

### Fixed
- Cache publish is payload-first: `usage.json` is renamed into place, then the
  source marker, then a generation stamp minted from the visible payload — a
  failed payload rename publishes no new metadata, and forced-refresh waiters
  only trust a stamp that implies the payload is already live. The
  managed-serve pidfile is still written via temp-file + atomic rename.
- The shell provider-id validators and the Rust `valid_provider_id` both cap ids
  at 64 characters; `showy_quota_json_valid` and the serve publish gate validate
  `extraRateWindows`. Shell reset-description parsing now honors
  `SHOWY_QUOTA_RESET_DESCRIPTION_TIMEZONE_OFFSET`, matching the native renderer.
- `elapsed_marker_cell` widens to `i128` before subtraction, avoiding overflow
  at extreme `SHOWY_QUOTA_NOW_EPOCH`. The managed `codexbar` binary is
  canonicalized (basename-preserving) before launch.
- Zellij plugin: version-probe in-flight guard resets on permission transition
  and expires stale, provider fallback rejects orphaned/pruned callbacks,
  permission re-grant clears provider backoff, the eligible-provider inventory
  de-duplicates, and watchdog/version-probe subshells reap their `sleep`
  children. The `showy-quota-zellij-pipe` feeder traps teardown, backs off on
  repeated pipe failures, and validates the plugin name.
- `scripts/check_plugin_exports.py` no longer relies on `assert` (bypassed under
  `python -O`). `make install-plugin` verifies a `.sha256` sidecar when present;
  `make uninstall FORCE_PLUGIN_REMOVE=1` removes an orphaned plugin. The README
  release-tarball install documents checksum verification.
- `showy-quota-fetch --stop-serve` now runs under the fetch lock, so it no
  longer races a concurrent fetcher into orphaning a just-started serve daemon.
- The SketchyBar plugin schedules a background refresh only when the cache is
  actually stale (age vs the serve/shell refresh cadence) instead of spawning a
  fetch on every UI event — no process storm on hover/move bursts.
- The Zellij plugin's managed `codexbar serve` refresh interval is configurable
  via a `serve_refresh_seconds` KDL knob (default 120) instead of hardcoded.
- Shell prompts share the palette's configurable severity thresholds
  (`good_min_remaining`/`warn_min_remaining`) instead of a hardcoded 50/20, so
  prompt colors match multiplexer status lines even at the defaults (40/15).
- Inverted `good_min_remaining` < `warn_min_remaining` thresholds are swapped in
  both config loaders so the Warn band stays reachable.
- The native renderer errors (nonzero) on transport-level invalid usage
  payloads (non-array JSON, unparseable JSON, oversize input) instead of
  emitting empty metrics or a header-only SketchyBar frame; records with
  invalid provider ids or malformed fields are dropped per-record like the
  strip renderer, and null/absent measurements remain valid unknown state.
  The shared 5 MiB cap now bounds every ingest path (stdin, file, and cache
  reads), and `--provider` filtering applies to the `metrics` and
  `sketchybar` emit modes, not just `prompt`.
- `--emit prompt` now considers `extraRateWindows` when picking the worst
  window (excluding `usageKnown: false` extras), so a model-pool window worse
  than every positional window is no longer hidden.
- Extra-window pooling dedups on the full reset identity (`resetsAt` or the
  `resetDescription` fallback), and `usageKnown: false` extras can no longer
  subsume measured positional windows.
- Negative values for numeric KDL/env thresholds and duration knobs fall back
  to their defaults in the Rust config loader, matching the shell's unsigned
  parsing. `docs/plugin.md` now documents the actual host-local default for
  reset-description timezone interpretation.
- Shell renderers bound epoch arithmetic (out-of-range reset or now epochs take
  the unknown-reset path instead of wrapping), a malformed palette hex degrades
  to the default color with a warning instead of aborting the Zellij fallback
  strip, and a malformed `SHOWY_QUOTA_MAX_USAGE_JSON_BYTES` warns and uses the
  default cap instead of quarantining valid cache data.
- The refresh lock is a single authoritative mkdir lease with an owner
  heartbeat: mixed flock/mkdir fetchers can no longer refresh concurrently, a
  live long refresh is no longer stolen at the old hard age, and invalid-cache
  quarantine runs under the lock. Discovery and CLI-fallback captures are
  byte-capped at the source, and provider-discovery payloads with malformed
  records are rejected like the Rust parser instead of silently filtered.
- Managed `codexbar serve` is adoption-first everywhere: shell fetcher and the
  Zellij plugin probe `/health` before spawning, adopt a healthy foreign serve,
  and stand down after losing a port race — no more duplicate serves from
  concurrent tabs or fetcher-vs-plugin races. `--stop-serve` escalates
  SIGTERM→SIGKILL and removes the pidfile only after confirmed exit; foreign
  recycling waits for the port to actually release.
- Zellij plugin: in-flight subprocess attempts are token-tracked and expire on
  the watchdog deadline (not the retry backoff), the watchdog terminates the
  whole process tree via `setsid`/process-group kill, captured subprocess
  output is capped at 5 MiB before parsing, and the loopback-serve URL check
  now requires an explicit valid port with no userinfo.
- Theme `set`/`unset` and Zellij permission grant/block writes serialize on a
  config-scoped lock, so concurrent writers no longer erase each other. The
  SketchyBar render lock records PID + start-time identity with a bounded
  lease, so a reused PID can no longer hold it forever.
- Shell payload validators enforce the same field types the Rust structs
  require (`status` indicator/url, extra-window id/title/`usageKnown`, window
  reset/`windowMinutes` metadata), so the shell can no longer publish cache
  data the native renderer rejects.

## [0.6.0] — 2026-07-13

### Changed
- Serve cadence now derives from the freshness contract instead of
  oversampling it. A managed `codexbar serve` starts with `--refresh-interval`
  equal to `SHOWY_QUOTA_REFRESH_SECONDS` (was a fixed 60s), and the `/usage`
  poll gate `SHOWY_QUOTA_CODEXBAR_SERVE_REFRESH_SECONDS` defaults to half the
  contract (60s with stock config; was a fixed 10s). Serve only re-collects
  once per its refresh interval, so the old 10s poll mostly re-downloaded
  identical JSON — the new defaults cut steady-state probe work ~6x and
  collection wakeups 2x while keeping worst-case displayed data age at
  ~1.5x the contract, inside the 2x stale horizon. The standalone Zellij
  plugin follows suit: `interval_seconds` defaults to 60 (was 10) and its
  managed serve collects every 120s. Explicit overrides win everywhere;
  `SHOWY_QUOTA_MANAGE_SERVE=1` stays the default (a resident serve does the
  same collection work as the CLI fallback minus a process launch per
  refresh, and degrades per provider).

- The SketchyBar plugin's per-tick compute moves into the native renderer:
  `showy-quota-render` gains `--emit sketchybar`, emitting final per-provider
  row fields (remaining percentages, elapsed-marker positions, countdown
  labels, resolved colors, stale/degraded and shared-cycle handling) from the
  shared cache. The shell plugin now only manages SketchyBar items, icons,
  and click scripts — the render tick runs no `jq` or `date` (was 3 jq plus
  per-provider `date` spawns every `SHOWY_QUOTA_SKETCHYBAR_UPDATE_FREQ`).
  Row semantics are unchanged (verified by the full shell suite, including
  pooled lanes, `usageKnown:false` placeholders, shared-cycle marker
  suppression, and pinned-clock marker positions); the plugin now requires
  the `showy-quota-render` binary like the tmux/Zellij drivers already do,
  and clears its items with a hint when it is missing.

- The bar drivers and `showy-quota prompt` collapse their hot path into the
  native renderer: `showy-quota-render` gains `--from-cache` (reads the cache
  payload/source/mtime and computes stale/degraded itself) and `--emit prompt`
  (the worst-remaining prompt segment). The shell drivers now fetch to warm the
  cache (cold path, unchanged) then render in one binary call with no shell
  `jq`/`date` on the render path, and `showy-quota prompt` is a single native
  invocation (was ~20 process spawns incl. 8 `jq`; now 0 `jq`/`date`). Output
  is byte-identical across all fixtures and freshness states. This also removes
  the last shell `date` reset-parsing from the render/prompt paths (no BSD/GNU
  divergence) and matches the AGENTS.md scope: Rust owns the hot path, shell
  owns cold fetch. `SHOWY_QUOTA_DEGRADED_CLI` remains tri-state (`1` on, other
  non-empty off, unset derives from source).

- `showy-quota-state` now computes `providerMetrics` via the native renderer
  (`showy-quota-render --emit metrics`) instead of shell jq: the per-provider
  window math, reset-time parsing, and minutes-until-reset move into the Rust
  core (shared with the strip renderer), so the output is deterministic across
  platforms with no BSD/GNU `date` divergence. The `providerMetrics` schema is
  byte-identical (verified across all fixtures), with one intentional
  tightening: provider ids are validated strictly (`.`, `..`, and leading-dash
  rejected), matching the rest of the pipeline. `guard` and `prompt` consume
  the same JSON and are unchanged. The render-bin resolver and config export
  are now shared helpers in `lib/common.sh` used by the drivers and state.

### Security
- Hardening pass across the shell and Rust surfaces: cap glyphs now go through
  the glyph validator (rejecting NUL/C0/C1/DEL bytes) and tmux glyph output is
  `#`-escaped, closing terminal-escape/`#(...)` injection via renderer config;
  the tmux wrapper escapes `@showy-quota-separator`/`@showy-quota-popup-title`
  and rejects a `@showy-quota-bin` containing shell metacharacters; provider-id
  validation is now consistent everywhere (rejecting `.`, `..`, and leading-dash
  ids) in `showy_quota_json_valid`, `showy_quota_filter_renderable`, the serve
  payload validators, and the core predicate; SketchyBar refuses to `open` a
  `status.url` on a loopback/link-local/non-http(s) host; config/theme files are
  sourced only when regular (a readable FIFO no longer blocks); `config.env`,
  the cache dir, and the serve pidfile are created with restrictive modes by
  construction; the `/usage` fetch is bounded with `--max-filesize`; the
  `timeout` fallback escalates with `--kill-after`; the release workflow runs
  `cargo audit` before publishing artifacts; and the documented plugin install
  verifies the published `.sha256`.

### Fixed
- `showy_quota_uint` and the palette dim-scale parser clamp oversized/overflowing
  values instead of wrapping negative; the native renderer colors pacing markers
  by visible rank and includes the fourth mono4 lane in shared-cycle detection
  (mirrored in SketchyBar); `showy_quota_reset_description_epoch` and the
  SketchyBar elapsed marker honor `SHOWY_QUOTA_NOW_EPOCH`; shell serve port
  precedence now matches the plugin (explicit port, then URL, then default); the
  mkdir-lock ownerless window and the zjstatus pipe truncation (partial
  UTF-8/ANSI) are closed.
- The Zellij plugin rejects late per-provider CLI results whose attempt token
  no longer matches the live attempt, using the same strict rule as discovery.
  Previously a delayed result from a superseded attempt (its token cleared by
  a permission re-grant while the command was still running) was accepted
  whenever the provider had no recorded failure, letting stale data overwrite
  a newer successful record until the next refresh.
- Codex renders correctly after OpenAI temporarily removed the 5-hour limit
  (`usage.primary: null`). When the primary slot is absent, the renderers now
  left-compact the present windows so the live weekly cap drives the primary
  row and its reset countdown instead of an empty top row and an `idle` label —
  applied identically on the terminal bars and SketchyBar (previously the two
  diverged: SketchyBar promoted the weekly and showed the countdown while the
  tmux/Zellij bars left the top row empty with `idle`). Auto model-pool
  detection also no longer fires on a coincidental `windowMinutes`/`resetsAt`
  collision between a positional slot and a single extra (Codex's main weekly
  vs its Spark weekly); pooling now requires the extras to carry more pools
  than the positional slots expose. A provider left with a single live window
  (like Codex now) renders as one full-height bar — a solid `█` body in the
  terminals, one centered native row on SketchyBar — instead of a half-filled
  bar with an empty second row. Slot promotion is render-only;
  `showy-quota-state` still reports the raw positional windows. An unused 5h
  window (`usedPercent: 0`, not `null`) still renders its own full row.

### Added
- `showy-quota guard`: scriptable quota gate for automation (CI pre-flight,
  agent hooks, cron). Selects providers/windows (`--provider`, `--window
  primary|secondary|tertiary|worst`), evaluates `--min-remaining`/`--max-used`
  thresholds with a strict-breach/inclusive-pass boundary, and exits with a
  stable code: 0 pass, 1 breach, 2 unusable data (stale without
  `--allow-stale`, unknown/errored provider, empty cache), 3 usage error.
  `--json` emits a machine-readable verdict; `--wait-max` sleeps through a
  known reset and re-evaluates once. See `docs/automation.md`.
- `showy-quota prompt`: one-segment quota readout for shell prompts
  (`CX 59% 7d` — worst-remaining provider/window), cache-only by default so
  a prompt never blocks on CodexBar collection (`SHOWY_QUOTA_PROMPT_FETCH=1`
  opts into refreshing); `--ansi` severity color honoring `NO_COLOR`.
  Starship, powerlevel10k, and plain-PS1 snippets in `docs/automation.md`.
- `showy-quota-state --no-fetch`: additive flag reporting the cache as-is
  (no refresh-window fetch) for hot-path consumers.
- Agent-CLI statusline adapter (`adapters/agent-cli/showy-quota-statusline`):
  renders the quota strip inside Claude Code (`statusLine` command) and any
  tool that displays a command's one-line ANSI output. Rounded Powerline
  caps are inherited like every other strip (`SHOWY_QUOTA_STATUSLINE_CAPS=0`
  drops them on plain-font hosts), width defaults to 8 cells via
  `SHOWY_QUOTA_STATUSLINE_WIDTH`. See `docs/statusline.md`.
- `make ci-gates`: runs every CI gate locally (lint, shell suite, rustfmt,
  clippy `-D warnings`, workspace tests, cargo audit, plugin build, WASM
  export check) — run before tagging a release. The WASM export check moved
  to `scripts/check_plugin_exports.py`, shared by CI and the make target.

## [0.5.0] — 2026-07-07

### Added
- The bar drivers resolve `showy-quota-render` as a sibling of the driver
  script before consulting PATH or the repo `target/release` build, so
  copied installs and release tarballs work hermetically without PATH
  setup; the `SHOWY_QUOTA_RENDER_BIN` override is now documented in
  `config.env.example`.
- Native `showy-quota-render` binary (built from the core crate): renders the
  terminal strip from CodexBar JSON on stdin or `--json <path|->` in zellij
  ANSI (`--format zellij`, default) or tmux markup (`--format tmux`), takes
  its configuration from the same `SHOWY_QUOTA_*` environment variables the
  shell uses, and honors `SHOWY_QUOTA_NOW_EPOCH` for deterministic output.
  `make render-bin` builds it; `make install-bin` installs it.
- `showy-quota-state --json` grows a `providerMetrics` array: normalized
  per-provider positional windows and `extraRateWindows` with `usedPercent`,
  `remainingPercent`, `resetsAt`, `resetDescription`, `windowMinutes`, and
  `minutesUntilReset`. The stable `providers` id array is unchanged.
- Provider errors are surfaced instead of hidden: errored providers render a
  compact `⚠err` chunk (new `SHOWY_QUOTA_ERROR_GLYPH`/`error_glyph` knob) in
  the zellij/tmux strips, all-error payloads are no longer rendered as
  `AI idle`, `providerMetrics` entries carry a sanitized
  `error {kind, message}` (kind bucketed auth/cookies/network/unknown,
  message stripped and truncated to 160 chars), and `make diagnose` prints
  per-provider error lines. Raw provider messages never reach the strip.
- Per-platform release tarballs (`macos-arm64`, `macos-x86_64`,
  `linux-x86_64`) packaging the full runtime tree plus the prebuilt native
  renderer, with sha256 sidecars and a CI smoke job that installs each
  tarball into a temp prefix and renders a fixture without the checkout.
- `make install-copy` / `make install-copy-sketchybar`: checkout-independent
  copied install into `DATA_DIR` (default `PREFIX/share/showy-quota`) with
  `BIN_DIR` links into the copied tree; `make uninstall` cleans both modes.

### Changed
- `bin/showy-quota-zellij-bar` and `bin/showy-quota-tmux-bar` are now thin
  drivers: fetch, stale/degraded detection, and the `AI ?` fallback stay in
  shell while rendering delegates to `showy-quota-render` (resolution:
  `SHOWY_QUOTA_RENDER_BIN`, then `PATH`, then the repo `target/release`;
  a missing binary degrades to `AI ?` with a `make render-bin` hint). The
  tmux driver gains `--json <path|->`. Byte parity with the retired shell
  renderers was verified over a 2,814-case fixture/env sweep before cutover.

### Removed
- The duplicated shell strip renderers: `lib/strip.sh` keeps only shared
  data helpers with live callers; the Rust-vs-shell `shell_parity.rs`
  harness is replaced by `render_cli.rs`, which pins the CLI's env parsing
  and flag wiring against the in-process renderer.

### Fixed
- The core crate's provider discovery now matches the shell fetcher's strict
  contract: any enabled inventory record with an invalid provider id is a
  discovery failure (`ProviderConfigError::InvalidInventory`) instead of
  being silently dropped when other records are valid, and the core
  `valid_provider_id` rejects the path components `.` and `..` like the
  shell predicate does.
- Shell pacing-marker math (`showy_quota_elapsed_marker_cell` in `lib/strip.sh`
  and `elapsed_marker_x` in the SketchyBar plugin) no longer divides by zero
  when an absurd `windowMinutes` (e.g. `2^62`) wraps 64-bit arithmetic to a
  zero duration. The wrap is detected and no marker is drawn, mirroring the
  Rust core's `checked_mul`.
- `showy_quota_age_seconds` now reports the absolute distance from the file
  mtime, so a future-dated cache (clock skew, restored backup) ages out and
  triggers refresh/stale handling instead of being treated as pinned-fresh
  forever.
- The SketchyBar render lock recovers ownerless `render.lock` directories with
  a future-dated mtime; previously the negative age never crossed the
  ownerless threshold and rendering wedged until the lock was removed by hand.
- `discover_providers` validates every discovered provider id with the shell
  `valid_provider_id` predicate, so path-component ids (`.`, `..`) are
  rejected as invalid inventory instead of being counted valid — an all-dot
  inventory can no longer clear the cache to a canonical-empty `[]`.
  Payload-derived provider ids get the same `.`/`..` rejection.
- Stale-serve recycling only signals port listeners it can verify as CodexBar
  serve processes (basename + `serve` argument check via `ps`), and the blind
  `pkill -f 'codexbar serve'` fallback is removed: an unrelated service on the
  configured port — or another session's serve on a different port — is never
  killed. When no listener can be verified, the stale serve is reused instead.

## [0.4.1] — 2026-07-03

### Fixed
- `bin/showy-quota-fetch` no longer leaks the `flock` lock descriptor (fd 9)
  into the managed `codexbar serve` daemon. `start_managed_serve` runs under
  `showy_quota_with_lock`, and `setsid`/`nohup` detach the session but still
  inherit open descriptors, so a serve started while the lock was held kept fd 9
  open for its whole life and pinned the advisory lock — every later fetch then
  timed out on `flock -n` and fell back to stale cache (most visibly, the
  build-version gate could never recycle a stale serve). The daemon now closes
  fd 9 (`9>&-`). Only `flock` hosts (Linux) were affected; the `mkdir` lock
  fallback (e.g. macOS without `flock`) has no descriptor to leak.

## [0.4.0] — 2026-07-03

### Added
- `SHOWY_QUOTA_CODEXBAR_SERVE_USAGE_TIMEOUT_SECONDS` (default `30`) gives the
  `/usage` probe its own budget, separate from the `/health` probe's
  `SHOWY_QUOTA_CODEXBAR_SERVE_TIMEOUT_SECONDS` (default `10`). A healthy
  `codexbar serve` bounds collection per provider and can take up to ~0.8x its
  request deadline (~24s by default) to return the healthy providers when a slow
  one degrades to an error row; the short health timeout previously abandoned
  that usable partial response and dropped the bar to degraded CLI output
  whenever any provider was briefly slow. This relies on CodexBar's per-provider
  serve bounding, landed via
  [steipete/CodexBar#1748](https://github.com/steipete/CodexBar/pull/1748).
- The standalone Zellij plugin now expires a hung `/health` probe on a short
  10s window while giving the `/usage` probe a 30s budget, mirroring the shell
  fetcher's split. Previously both shared one 30s watchdog, so an unreachable
  serve latched for 30s before the plugin fell back. Both surfaces now use the
  same fast-health / patient-usage model.
- The standalone Zellij plugin now staggers its degraded CLI fallback across
  instances. On a serve outage, each per-tab plugin instance waits a distinct,
  stable per-instance hold (`fallback_jitter_seconds`, default
  `min(cli_interval_seconds, 60)`) — re-probing serve on a short cadence — before
  spawning the first `codexbar usage --provider <id>` call. The offset is derived
  from the Zellij plugin id, so N tabs no longer stampede `codexbar` at the same
  instant when serve blips; because a fast managed-serve restart is usually seen
  during the hold, most instances return to the HTTP path and spawn no CLI work
  at all. Set `fallback_jitter_seconds 0` to restore the previous immediate
  fallback.

### Security
- The bundled ImageMagick policy now denies all external delegates
  (`delegate` domain, pattern `*`), and the SketchyBar plugin rasterizes
  provider SVGs through the internal `MSVG:` decoder. Previously only the
  URL/HTTP/HTTPS/FTP/MSL coders were denied, so a delegate-based SVG path
  (librsvg/inkscape) could still resolve external references from a hostile
  SVG — the SSRF/exfiltration hole the policy was meant to close.
- The standalone Zellij plugin now validates `stale_glyph` and
  `degraded_cli_glyph` from KDL/env config with the same rules as the shell
  renderers (no control characters, length-capped); invalid glyphs keep the
  defaults instead of flowing into raw ANSI output.
- `SHOWY_QUOTA_ZELLIJ_WIDGET` and `SHOWY_QUOTA_ZELLIJ_PIPE_NAME` are now
  length-capped (128 bytes); an overlong identifier previously bypassed the
  4096-byte pipe payload cap via the `zjstatus::pipe::<widget>::` prefix.
- `SHOWY_QUOTA_CODEXBAR_SERVE_TIMEOUT_SECONDS` and
  `SHOWY_QUOTA_CODEXBAR_SERVE_USAGE_TIMEOUT_SECONDS` now reject non-positive
  values and fall back to their defaults; `0` previously reached
  `curl --max-time 0`, which disables the transfer timeout entirely and
  reintroduced the unbounded `/usage` probe.

### Fixed
- The SketchyBar plugin no longer drops a model-pooled provider's whole family
  when CodexBar transiently marks one family's windows `usageKnown:false` (e.g.
  Antigravity's Claude/GPT pool during a collection hiccup). The pooled layout
  previously rendered those placeholder windows as absent rows, so the
  `has_t`/`has_q` lane gate collapsed and the bar dropped to just the measured
  (Gemini) lanes. Such a window now keeps its lane drawn as an empty track (no
  pacing marker), so a transiently-thin family stays visible — matching the
  Zellij renderer, which keeps the `AGᶜ` lane.
- Forced `mono4` again reaches the documented four-lane path: a non-pooled
  provider with three positional slots plus a distinct `extraRateWindows`
  entry renders four lanes instead of collapsing to `mono3`, and a
  three-window shape under forced `mono4` falls back to `mono3` instead of
  drawing an empty fourth row. Mode collapse and the `mono4` body are now
  both gated on the distinct assembled render-window count, in the Rust core
  and both shell renderers.
- The standalone Zellij plugin now generation-tags `/health` and `/usage`
  web requests and drops responses from expired probes; previously a
  timed-out old `/usage` response could clear the in-flight flag for a newer
  request and surface stale data.
- The standalone Zellij plugin now schedules its short re-probe timer when
  arming the degraded CLI-fallback hold; with a long `interval_seconds` the
  promised fast serve re-probe cadence previously never fired and recovery
  waited for the old normal timer.
- Numeric config values with leading zeros (e.g. `SHOWY_QUOTA_PNG_BAR_W=09`)
  no longer abort the renderers with an octal arithmetic error; unsigned
  integer config is normalized to base-10 on load.
- The pre-commit rustfmt hook now includes renamed Rust files
  (`--diff-filter=ACMR`); a rename+edit previously skipped the local check
  and failed in CI.
- `bin/showy-quota-fetch` now matches the managed `codexbar serve` process by
  splitting the `ps` command output with `read -ra` instead of an unquoted
  expansion. The previous `for token in ${command}` glob-expanded the command
  string against the working directory, so a cwd containing a file matching a
  glob character in the command line could misclassify a healthy serve and
  trigger an unnecessary restart (or miss a running serve).
- `bin/showy-quota-fetch`'s cache publisher now checks each `mv` when promoting
  the temporary `usage`/`usage-stamp`/`source` files and removes the leftover
  temporaries on failure instead of leaking them into the cache directory.
- The Rust renderer's pacing-marker math now computes in `u64` before narrowing
  to `usize`, so a large `windowMinutes` no longer truncates or overflows on the
  32-bit `usize` of the `wasm32` Zellij plugin (it already matched the shell's
  64-bit arithmetic on native targets).
- Palette dim-scaling widens to `u128` before multiplying, so a pathological
  scale factor can no longer overflow (debug panic / release wrap); channels
  clamp to `0xff` as before.
- Numeric render config (`SHOWY_QUOTA_GOOD_MIN_REMAINING`, `…_WARN_MIN_REMAINING`,
  `…_TIME_WARN_MINUTES`, `…_REFRESH_SECONDS`, `…_DIM_WINDOW_MINUTES`,
  `…_LOCK_WAIT_TENTHS`) is validated at load: a non-numeric value — which bash
  arithmetic silently evaluates to `0` — is replaced by the documented default
  instead of, e.g., forcing every provider to render "good" or reporting the
  cache as never stale. `LOCK_WAIT_TENTHS` is also clamped to a ceiling so a
  pathological value cannot stall the cache wait loop.
- The standalone Zellij plugin no longer latches in a permanent loading/broken
  state when `codexbar serve` answers HTTP 200 with a corrupt body (captive
  portal / proxy page): an unparseable payload now counts as a serve failure and
  advances toward CLI fallback instead of resetting the failure counter.
- The standalone Zellij plugin now expires a `/health` or `/usage` web request
  that hangs without ever producing a result (Zellij reports no request
  failure) after 30s, so a dropped connection no longer wedges the plugin — it
  retries and falls back to the CLI exactly as a returned failure would.
- `share/config.env.example` no longer documents removed knobs: the
  `SHOWY_QUOTA_PALETTE_{SECONDARY,TERTIARY}_*`/`*_SCALE` entries (replaced by
  `SHOWY_QUOTA_PALETTE_DIM_SCALE` + `SHOWY_QUOTA_DIM_WINDOW_MINUTES`) and the
  `SHOWY_QUOTA_MONO3_*` entries (replaced by `SHOWY_QUOTA_PROVIDER_MODES`,
  `SHOWY_QUOTA_MONO_COLOR_MODE`, `SHOWY_QUOTA_MONO_MARKERS`) are updated to the
  live names so following the example no longer sets variables that have no
  effect.
- `bin/showy-quota-fetch` now build-version-gates `codexbar serve` reuse: when a
  healthy serve's `/health` reports a `version`, it is reused only if that build
  matches the installed `codexbar --version`. Both strings are reduced to a
  comparable version token (matching glean's stale-serve detector), so a
  `CodexBar`-prefixed `/health` value is not mistaken for a stale build. A
  mismatch (e.g. after a CodexBar
  update left a stale in-memory binary on the port) recycles the serve —
  terminating a managed serve through its pidfile or freeing the configured
  port of a foreign one — and starts a fresh build. A serve whose `/health`
  omits `version` is reused unchanged, so the gate is a no-op for builds that
  predate the field. This stops reuse of a stale serve binary, the trigger for
  the post-update SecurityAgent keychain-prompt storm (see also the CodexBar-side
  fix [steipete/CodexBar#1717](https://github.com/steipete/CodexBar/pull/1717)).
  The configured `codexbar` binary is resolved to an absolute path before
  `--version` and before launching a managed serve, because CodexBar reads its
  version from the app bundle via `argv[0]`: a bare command name reports no
  version (in `--version` or `/health`), which would otherwise leave the gate
  inert and spawn version-less serves. This gate and the plugin's `build_marker`
  below both depend on CodexBar reporting `version` on `/health`, landed via
  [steipete/CodexBar#1703](https://github.com/steipete/CodexBar/pull/1703).
- The standalone Zellij plugin can now detect a stale-build `codexbar serve` and
  append a `⚠ver` marker, behind the opt-in `build_marker` config key (default
  off). When enabled it parses the serve's `/health` `version`, compares it
  against the installed `codexbar --version` (a periodic, absolute-path-
  resolving, watchdog-bounded probe gated on `cli_fallback`), and flags a
  mismatch using the same version-token normalization as the shell and glean.
  Detection only — the plugin never kills or recycles a session serve (that
  stays with `showy-quota-fetch`). With `build_marker` off the version probe
  never runs; a serve or build that reports no version, or `cli_fallback "off"`,
  is also a silent no-op.

### Security
- All GitHub Actions in `ci.yml` and `release.yml` are pinned to commit SHAs
  (`actions/checkout`, `dtolnay/rust-toolchain`, `softprops/action-gh-release`)
  instead of mutable floating tags, so a moved/compromised tag cannot alter the
  build or the signed WASM release artifact.
- The standalone Zellij plugin enforces the same loopback-only `serve_url`
  contract as the shell data plane: a non-loopback URL is dropped (falling back
  to the CLI) so Zellij's granted WebAccess cannot be turned into an
  SSRF/exfiltration vector by a shared KDL layout.
- `bin/showy-quota-tmux-bar` doubles any `#` in the user-configured
  `SHOWY_QUOTA_CAP_LEFT`/`SHOWY_QUOTA_CAP_RIGHT` so cap text renders literally
  instead of being parsed as a tmux format/expansion directive.
- Terminal bar width (`SHOWY_QUOTA_TMUX_BAR_WIDTH` / `SHOWY_QUOTA_ZELLIJ_BAR_WIDTH`)
  is clamped to `[8, 400]` across the shell renderers and the Rust core so an
  unbounded value cannot drive a runaway render loop.
- The `*_BIN` overrides (`SHOWY_QUOTA_FETCH_BIN`, `SHOWY_QUOTA_CODEXBAR_BIN`,
  `SHOWY_QUOTA_ZELLIJ_BIN`) are validated before use across every renderer
  entry point and `lib/common.sh`: a value carrying whitespace or shell
  metacharacters (e.g. `/bin/sh -c …`) is rejected back to a trusted default
  instead of being exec'd. A plain command name or path — including a
  not-yet-installed one — is still honored, so cache-only and custom-path
  installs are unaffected. The standalone Zellij plugin applies the same check
  to the `serve_command`/`cli_command` KDL knobs.
- Status glyphs (`SHOWY_QUOTA_STALE_GLYPH`, `SHOWY_QUOTA_DEGRADED_CLI_GLYPH`)
  are rejected back to their defaults when they carry control characters or an
  absurd length, so a poisoned env/config value cannot corrupt SketchyBar or
  terminal-strip output.
- `SHOWY_QUOTA_THEME` is validated against the same bare-name charset the CLI
  enforces (`^[A-Za-z0-9._-]+$`) before `showy_quota_load_config` builds and
  sources the theme `.env`, so a value like `../../../tmp/evil` can no longer
  traverse out of the themes directory to source an arbitrary file. An invalid
  name is ignored (defaults kept) rather than aborting the renderer.
- CodexBar-supplied `resetsAt`/`resetDescription` date text is length-capped (64
  chars) before it is handed to `date`/`gdate -d` in `showy_quota_reset_epoch`
  and `showy_quota_reset_description_epoch`, so a pathologically long payload
  field cannot stall the date parser.
- The SketchyBar string knobs `SHOWY_QUOTA_SKETCHYBAR_PILL_COLOR` (must be an
  8-digit `0xAARRGGBB` ARGB literal) and `SHOWY_QUOTA_SKETCHYBAR_PROVIDER_ICON_FONT`
  (no control characters, ≤128 chars) are validated back to their defaults when
  malformed, so a bad value yields the default item style instead of a broken
  `sketchybar --set`. `share/config.env.example` now also documents that
  `SHOWY_QUOTA_SKETCHYBAR_CLICK` is run by SketchyBar as a shell command on click.
- `valid_provider_id` in `bin/showy-quota-fetch` now rejects the path components
  `.` and `..` (which matched the existing `^[A-Za-z0-9_.-]+$` charset), so a
  CodexBar payload with a provider id of `..` can no longer point the
  per-provider failure-stamp path outside `SHOWY_QUOTA_PROVIDER_FAILURE_DIR`.
- Zellij pipe identifiers are validated before use: `SHOWY_QUOTA_ZELLIJ_WIDGET`
  must match `^[A-Za-z0-9_.-]+$` (so a `::` cannot shift the zjstatus
  `pipe::<widget>::<output>` field split and misroute output to another widget)
  and `SHOWY_QUOTA_ZELLIJ_PIPE_NAME` must match `^[A-Za-z0-9_-]+$`; both fall
  back to their defaults otherwise. `bin/showy-quota-zellij-pipe` also caps the
  rendered payload at 4096 chars so a pathological render can't silently exceed
  the `zellij pipe` argument limit.
- `showy-quota --grant-zellij` hardens the permissions.kdl write: the plugin
  path is rejected if it contains a quote, backslash, or control character (so
  it cannot break out of the KDL string literal and inject permission nodes),
  and a `SHOWY_QUOTA_ZELLIJ_PERMISSIONS_FILE` override must be an absolute
  `*.kdl` path (so an attacker-set env var cannot redirect the write to a shell
  rc, LaunchAgent plist, `~/.ssh/authorized_keys`, or cron file).
- `showy-quota-zellij-bar --json <file>` now requires a regular file and
  validates it as quota JSON before rendering, so it can no longer be pointed at
  a FIFO/device or an arbitrary non-quota file (e.g. `/etc/passwd`).
- The SketchyBar plugin renders provider-icon SVGs under a bundled restrictive
  ImageMagick policy (`adapters/sketchybar/imagemagick/policy.xml`, injected via
  `MAGICK_CONFIGURE_PATH`) that denies the network coders, so a provider SVG
  from `SHOWY_QUOTA_CODEXBAR_RESOURCES` cannot make `magick` fetch a remote
  `href` (SSRF/data exfiltration) regardless of the system ImageMagick policy.
- The serve/CLI timeout knobs in `bin/showy-quota-fetch` are now bounded above:
  `SHOWY_QUOTA_CODEXBAR_SERVE_TIMEOUT_SECONDS` clamps to 60s (the `curl --max-time`
  for the serve probe), the CLI and config-providers timeouts to 300s, and the
  serve start-wait poll to 300s, so a pathological value cannot turn a fetch into
  an effectively unbounded wait.
- The release workflow now generates a signed build-provenance attestation for
  the WASM plugin artifact (`actions/attest-build-provenance`), so a downloaded
  `showy-quota-zellij.wasm` can be verified to have been built by this repo's
  release workflow (`gh attestation verify showy-quota-zellij.wasm --repo
  enieuwy/showy-quota`) rather than only checked against a recomputable sha256.

## [0.3.0] — 2026-06-20

### Fixed
- The SketchyBar countdown label no longer truncates the widest `HH:MM`
  reset times (e.g. Gemini's `23:59` lost its last digit). The pinned
  `SHOWY_QUOTA_SKETCHYBAR_LABEL_WIDTH` default is now `32` (was `27`), which
  fits the longest countdown form; shorter strings stay jitter-free as before.
- The Zellij/tmux `mono3` body now collapses to the two-lane
  `dual` body for providers without a tertiary window, matching the SketchyBar
  renderer which already drops the absent tertiary row, so a provider whose
  third positional slot is empty no longer shows a blank bottom lane.
- The standalone Zellij plugin no longer floods macOS with keychain prompts
  (and no longer leaks `codexbar usage --provider …` processes as zellij-server
  children) when `codexbar serve` cannot reach a provider that blocks on an
  interactive prompt — e.g. the login-keychain "Claude Code-credentials" dialog.
  Per-provider CLI fallback and provider discovery now run through a POSIX-sh
  watchdog that terminates the spawned command after
  `PROVIDER_COMMAND_TIMEOUT_SECONDS` (15s); Zellij has no command-cancel API, so
  a wedged command previously survived forever and a fresh prompt queued on
  every retry. Per-provider failure backoff now escalates exponentially (base
  doubling per consecutive failure, capped at 30 min), so a persistently
  blocking provider is probed rarely instead of every tick while its
  last-known-good slice keeps rendering as degraded.
- `bin/showy-quota-fetch` no longer restarts the managed `codexbar serve` when
  `/usage` merely times out (curl exit 28). A serve whose `/health` is OK but
  whose `/usage` blocks on provider collection (keychain) is alive, not
  unhealthy; restarting it only spawned a fresh serve that re-triggered the same
  blocking collection and prompt. It now records a serve failure and falls back
  without churning serve.
- Per-provider CLI fallback now carries forward each provider's last-known-good
  record from the existing cache when its fresh fetch fails or is in backoff, so
  a transiently blocking provider (claude, cursor) renders stale instead of
  vanishing from the bars. Carry-forward is gated on at least one fresh success,
  so a cycle where every provider fails still preserves the prior cache and lets
  it age to stale rather than republishing it under a fresh timestamp.

### Changed
- Model-pooled providers now adapt to the data with no configuration: in `auto`
  mode a provider whose `usage.extraRateWindows` carry every present positional
  slot is auto-detected and **split into one standalone `dual` provider per
  pool** — `AGᴳ` (Gemini), `AGᶜ` (Claude+GPT) — each a normal dual widget
  (semantic-colored sigil, full-width bar, pacing marker). A single pool stays
  one plain `dual`. This fixes Antigravity, whose pools depend on CodexBar's
  auth method: OAuth reports only Gemini (one pool → `AG`); the Antigravity IDE
  reports Gemini plus Claude+GPT (two pools → `AGᴳ` + `AGᶜ`). The split reuses the
  existing `dual` renderer on every surface — no combined-widget code.
  `SHOWY_QUOTA_PROVIDER_MODES` / `provider_modes` force it per provider
  (`provider=dual2`), unioning a positional pool with extra pools (e.g. Codex +
  Spark → `CXᶜ` + `CXˢ`), or select the opt-in octant body (`provider=mono4`,
  terminal support required). The SketchyBar plugin shows a pooled provider's
  windows as adaptive 2–4 native slider rows.
- `make install-plugin` now pre-grants the standalone Zellij plugin's
  permissions for the installed path, so a fresh install is prompt-free on
  first launch (previously it only printed a reminder to run
  `make grant-zellij-permissions`). The grant is best-effort and never fails
  the install. It covers first launch only: a later macOS cache purge still
  drops the grant, so re-run `make grant-zellij-permissions` if the prompt
  returns — an upstream Zellij limitation, not a regression.
- The SketchyBar bar slot default (`SHOWY_QUOTA_SKETCHYBAR_BAR_WIDTH`) is now
  `SHOWY_QUOTA_PNG_BAR_W + 3` (was `+ 4`), trimming 1px of dead space between
  each provider's bars and its countdown. This offsets the wider countdown
  label above so per-provider width stays effectively unchanged; the 80px bars
  are untouched.
- Bar dimming and pacing are now driven by each usage window's **horizon**
  instead of its row position. A window is dimmed only when its `windowMinutes`
  is at or beyond `SHOWY_QUOTA_DIM_WINDOW_MINUTES` (default `10080`, i.e.
  weekly/monthly), so a 5h live tier stays bright while its weekly/monthly cap
  dims — regardless of which slot it occupies. Time-tiered providers (Codex,
  Claude) keep a bright 5h row over a dimmed weekly row; model-pooled providers
  (Antigravity) keep each pool's bright 5h row over its dimmed weekly; Gemini's uniform-daily pools dim
  none. The `dual` body now draws a pacing marker on **both** rows, and the
  SketchyBar plugin gained a `primary_marker` so every pool is paced (was
  secondary/tertiary only).
- The Zellij/tmux marker is now a configurable list: `SHOWY_QUOTA_MONO_MARKERS`
  (default `primary`) names which window slots get a pacing separator (`none`
  disables), replacing the single `SHOWY_QUOTA_MONO3_MARKER_SOURCE`. The first
  marker uses `palette_elapsed`, the rest a distinct `palette_elapsed_long`.
- `auto` mode now reads the per-provider `SHOWY_QUOTA_PROVIDER_MODES` map
  (default `gemini=mono3,cursor=mono3`) instead of the `mono3_providers`
  allow/deny lists; providers without an entry render `dual`, except
  auto-detected model pools (see above). `mono4` is opt-in via this map and is
  never chosen automatically.
- Pools that share one billing cycle — identical `resetsAt` and `windowMinutes`
  across at least two present windows — now render at full brightness and draw a
  single pacing marker in every renderer (Zellij, tmux, SketchyBar). These are
  parallel usage *categories* within one budget (e.g. Cursor's Total/Auto/API on
  one 30-day cycle), not a live tier over a longer cap, so the horizon-based
  dimming and per-row markers that suit Codex/Claude are suppressed for them.
  `cursor` now ships as `mono3` by default so all three pools are visible (the
  `dual` body dropped the API pool); the SketchyBar rows and tmux/Zellij bodies
  stop showing redundant dimming and duplicate markers for it.

### Added
- `SHOWY_QUOTA_PALETTE_DIM_SCALE` / `palette_dim_scale` (default `0.55`) and
  `SHOWY_QUOTA_PALETTE_DIM_{GOOD,WARN,BAD,UNKNOWN}` / `palette_dim_*` set the
  color of dimmed (long-horizon) windows, plus `SHOWY_QUOTA_DIM_WINDOW_MINUTES`
  / `dim_window_minutes` (default `10080`) sets the weekly/monthly dim threshold.
- New `mono4` terminal body: four per-pool windows packed into one Unicode 16
  octant cell (`U+1CD00`), the 4-lane sibling of `mono3`'s sextants. mono4's
  windows are assembled from `usage.extraRateWindows` (e.g. Antigravity's Gemini
  and Claude+GPT session/weekly pools) and collapse to `mono3`/`dual` when fewer
  than four are available. Requires an octant-capable terminal (Ghostty, kitty,
  WezTerm); `docs/scripts/preview-quad-octants.py` tests a terminal and previews it.
- `SHOWY_QUOTA_PALETTE_ELAPSED_LONG` (default `3ddbd9`) colors the second and
  later pacing markers; `SHOWY_QUOTA_MONO_MARKERS` (list) and
  `SHOWY_QUOTA_PROVIDER_MODES` (map) configure markers and per-provider bodies.
- New `dual2` terminal body: splits a model-pooled provider into one standalone
  `dual` per pool (`AGᴳ` Gemini, `AGᶜ` Claude+GPT) from `usage.extraRateWindows`,
  each rendered by the normal half-block `dual` path (every terminal, unlike
  `mono4`). Auto-detected in `auto` when a provider's extras carry all its
  positional slots; force per provider via
  `SHOWY_QUOTA_PROVIDER_MODES=<provider>=dual2`; a single pool stays one plain
  `dual`.

### Removed
- The row-position palette knobs `SHOWY_QUOTA_PALETTE_SECONDARY_*`,
  `SHOWY_QUOTA_PALETTE_TERTIARY_*`, `SHOWY_QUOTA_PALETTE_SECONDARY_SCALE`, and
  `SHOWY_QUOTA_PALETTE_TERTIARY_SCALE` (and their KDL equivalents). Dimming is
  now horizon-based via `SHOWY_QUOTA_PALETTE_DIM_*` / `SHOWY_QUOTA_PALETTE_DIM_SCALE`;
  move any secondary/tertiary color or scale overrides to the `DIM` keys.
- The `sextant3` terminal mode (its per-column-color variant of `mono3` was a
  forced-only niche `auto` never selected). Use `mono3` (or `mono4`).
- `SHOWY_QUOTA_MONO3_PROVIDERS` / `_EXCLUDE` (use `SHOWY_QUOTA_PROVIDER_MODES`),
  `SHOWY_QUOTA_MONO3_MARKER_SOURCE` (use `SHOWY_QUOTA_MONO_MARKERS`),
  `SHOWY_QUOTA_MONO3_COLOR_MODE` (renamed `SHOWY_QUOTA_MONO_COLOR_MODE`), and
  `SHOWY_QUOTA_MONO3_MARKER_STYLE` (markers now always replace a cell; the
  `insert` style and the `shared` marker source are gone).

## [0.2.5] — 2026-06-12

### Changed
- The SketchyBar countdown label now reserves a fixed width
  (`SHOWY_QUOTA_SKETCHYBAR_LABEL_WIDTH`, default `27`) so provider rows and
  the pill no longer jitter as the remaining-time string changes length.

### Fixed
- Shell and standalone Zellij renderers now keep providers whose primary quota
  window is absent when secondary or tertiary quota windows are still valid.
  This restores Antigravity, whose CodexBar payload currently reports
  `usage.primary: null` with usable secondary/tertiary windows.
- Usage window slots are now semantic across every renderer (SketchyBar,
  tmux, Zellij shell strip, and the standalone Zellij plugin): primary,
  secondary, and tertiary windows always map to their documented top, middle,
  and bottom rows. Previously missing windows were compacted away, so a
  provider without a primary window rendered its secondary window in the
  primary row and borrowed its reset for the countdown. A missing primary now
  renders an empty top row with an `idle` label, while present windows stay
  in their own rows, markers, and color roles.
- `bin/showy-quota-fetch` now treats a successful empty CodexBar provider
  inventory as canonical empty state, publishes `[]`, and bypasses stale serve
  or CLI backoff data instead of preserving disabled providers.
- The standalone Zellij plugin now validates `codexbar serve /usage` provider
  sets against the discovered canonical inventory before publishing. Any
  mismatch falls back to per-provider CLI data or an empty payload, preventing
  stale disabled providers from rendering after CodexBar config changes.

## [0.2.4] — 2026-06-07

### Added
- `showy-quota --grant-zellij [path]` and `make grant-zellij-permissions`
  can pre-grant the standalone plugin's Zellij permissions by writing
  `permissions.kdl` for the installed plugin path. This is optional setup
  convenience for source/shell users; the release WASM remains standalone and
  can still be used by accepting Zellij's native prompt or adding the documented
  KDL block by hand. The helper is idempotent, preserves other plugins' grants,
  and re-heals after a macOS cache purge. `make install-plugin` now prints the
  command as an optional follow-up.

### Changed
- Zellij plugin permission requests now match enabled runtime paths: `WebAccess`
  is always requested, while `OpenTerminalsOrPlugins` is skipped when
  `manage_serve` is disabled and `RunCommands` is skipped when degraded CLI
  fallback is off.
- Shell cache refreshes now allow local `codexbar serve /usage` requests up to
  10 seconds by default, preventing slow provider collection from being
  misclassified as CLI fallback and shown as `⚠cli` in SketchyBar/Zellij.

## [0.2.3] — 2026-06-05

### Fixed
- `bin/showy-quota-fetch`: avoid Bash here-strings and heredocs in runtime
  fetch paths so Homebrew Bash 5.3 no longer hangs while validating CodexBar
  payloads. This lets SketchyBar refresh the shared cache again instead of
  showing stale warnings while the standalone Zellij plugin remains fresh.

## [0.2.2] — 2026-06-02

### Fixed
- `bin/showy-quota-fetch`: preserve serve-backed last-known-good usage data
  during transient `/usage` failures, retry serve normally while the serve cache
  is active, and fall back to CLI only after repeated serve-unavailable failures.
- SketchyBar: render stale/degraded markers from the same cache snapshot as the
  quota payload, avoiding background-refresh races that could show stale `cli`
  markers.

## [0.2.1] — 2026-06-02

### Added
- `bin/showy-quota --diagnose --json` emits stable machine-readable diagnostics
  (paths, tool availability, config/cache state, env knobs, and a CodexBar
  probe) alongside the existing human-readable output.
- Configurable degraded CLI glyph via the `degraded_cli_glyph` plugin/KDL key
  and `SHOWY_QUOTA_DEGRADED_CLI_GLYPH`.
- `reset_description_timezone_offset` (KDL) /
  `SHOWY_QUOTA_RESET_DESCRIPTION_TIMEZONE_OFFSET` to make local-time
  `resetDescription` countdowns deterministic under WASM, where the host
  timezone cannot be inferred. ISO `resetsAt` timestamps remain preferred.
- Corrupt cache quarantine: an invalid `usage.json` is moved aside as
  `usage.json.corrupt.<epoch>.<pid>` with bounded retention
  (`SHOWY_QUOTA_CORRUPT_CACHE_RETENTION`, default `3`) instead of being
  silently rechecked.
- CI now runs `cargo clippy --workspace --all-targets -- -D warnings` and a
  Linux `cargo audit` dependency advisory scan, plus `cargo fmt --check`.

### Changed
- Moved host-specific SketchyBar, tmux, and Zellij fragments under
  `adapters/` to keep the repository root focused on shared code and metadata.
- Shell renderers no longer block on lock contention when a valid cache already
  exists: non-forced callers emit the current snapshot immediately while the
  lock holder refreshes. Forced refreshes still wait and retry.
- `make doctor` distinguishes `codexbar` CLI vs serve-only data sources and
  reports optional-tool availability without failing valid setups.
- The TPM `showy-quota.tmux` wrapper now preflights `tmux` and verifies the
  renderer is executable before wiring a `#(...)` status command.
- Palette helpers (shell and Rust) accept a leading `#` and normalize hex to
  lowercase.
- Smaller Zellij WASM artifact via a release profile (`lto`,
  `opt-level = "z"`, `codegen-units = 1`, `panic = "abort"`, stripped
  debuginfo).
- SketchyBar icon cache now keys on palette inputs and cleans up temporary
  icon files.

### Fixed
- The Zellij plugin no longer requests a repaint when an event leaves the
  rendered strip unchanged, while still repainting on real output changes and
  synchronous timer-driven state transitions.
- `bin/showy-quota-fetch` closes stdin for spawned CodexBar subprocesses so a
  hung command cannot block on terminal input.
- `crates/showy-quota-zellij-core` reset-description day rollover uses checked
  date arithmetic instead of a panicking add.
- `make install*` targets mark source scripts executable; `make uninstall`
  removes the copied plugin only when it matches the current artifact.

## [0.2.0] — 2026-06-01

### Added
- Standalone `showy-quota-zellij.wasm` plugin for Zellij. It fetches CodexBar
  serve directly, renders the quota strip in-process, and removes the normal
  Zellij dependency on `zjstatus`, feeder loops, and showy-quota shell scripts.
- TPM-compatible `showy-quota.tmux` wrapper that wires the existing tmux
  renderer into `status-right` and can optionally bind the detail popup.
- Rust renderer parity tests that compare plugin output against the existing
  shell Zellij renderer over JSON fixtures.
- `make plugin` / `make install-plugin` and a release workflow that attaches
  the prebuilt Zellij WASM artifact to `v*` releases.
- Provider-aware per-provider fallback in both `bin/showy-quota-fetch` and the
  self-contained Zellij plugin, so individual provider refresh failures no
  longer collapse the whole quota strip.

### Changed
- Zellij docs now make the standalone plugin primary and move the zjstatus pipe
  feeder to the advanced composition path.
- Renamed project from `showy-bar` to `showy-quota`. All binaries, env vars,
  config paths, SketchyBar/zjstatus widget names, cache paths, and docs use
  `showy-quota` / `showy_quota` / `SHOWY_QUOTA` consistently. The Zellij
  pipe widget is now `pipe_showy_quota`, the SketchyBar item prefix is
  `showy_quota`, and the config directory is `~/.config/showy-quota/`. Git
  remote updated to `enieuwy/showy-quota`.
- Provider discovery now uses CodexBar `config providers` as the canonical
  inventory for fallback while preserving `SHOWY_QUOTA_PROVIDERS`,
  `SHOWY_QUOTA_PROVIDERS_EXCLUDE`, and `SHOWY_QUOTA_PROVIDER_ORDER` filters.
- Fallback refreshes now use per-provider backoff and preserve stale cache
  entries when a provider is temporarily unavailable.

### Fixed
- Canonical empty provider inventories now publish an empty usage payload
  instead of being treated as refresh failures.

### Removed
- `showy-quota-zellij-kick` and `showy-quota-zellij-new-tab`; the standalone
  plugin paints on load and timer events, so the recommended path no longer
  needs manual repaint wrappers.

## [0.1.0] — 2026-05-17

### Added
- Initial scaffold: SketchyBar, Zellij, and tmux indicator strips driven by
  `codexbar usage --format json`.
- Shared cache fetcher `bin/showy-quota-fetch` with flock and last-known-good
  fallback.
- Stable state surface `bin/showy-quota-state` for external layout managers.
- SketchyBar `showy_quota_provider_change` event trigger on provider-set changes.
- ANSI strip renderer `bin/showy-quota-zellij-bar`.
- tmux markup renderer `bin/showy-quota-tmux-bar`.
- Long-running zjstatus pipe loop `bin/showy-quota-zellij-pipe`.
- SketchyBar item + plugin scripts that source provider icons from
  CodexBar's bundled SVGs (`/Applications/CodexBar.app/Contents/Resources`).
- `make install` / `make uninstall` symlink installer.
- Smoke tests over JSON fixtures.
- Built-in `default` palette theme matching the original ai-quota/showy-quota
  colors.
- Renamed the former `example` palette to `catppuccin-mocha-blue` and made its
  Catppuccin Mocha colors explicit.
- Renamed countdown and fallback-icon palette knobs to user-facing role names:
  `SHOWY_QUOTA_PALETTE_COUNTDOWN`, `SHOWY_QUOTA_PALETTE_COUNTDOWN_WARN`, and
  `SHOWY_QUOTA_PALETTE_ICON_TEXT`.
- `lib/common.sh`: explicit Bash 4 guard with a friendly error pointing macOS
  users at Homebrew bash.
- `bin/showy-quota --diagnose` / `make diagnose`: prints tool paths, config
  state, cache age, provider state, and active env knobs for bug reports.
- `make doctor`: validates `bash` 4+, `jq`, and `codexbar` before installing.
  `make install` now depends on `doctor`; bypass with `make install-bin` if
  you really must.

### Fixed
- `lib/common.sh`: `showy_quota_log` now treats `SHOWY_QUOTA_DEBUG=0` as off (was
  any non-empty value).
- `bin/showy-quota-zellij-bar`: `SHOWY_QUOTA_FORCE_COLOR=0` no longer force-enables
  color; only `=1` does.
- `bin/showy-quota-zellij-pipe`: validate `SHOWY_QUOTA_ZELLIJ_PIPE_INTERVAL`
  numeric input to avoid feeder-killing `sleep` failures under `set -euo pipefail`.

### Security
- `bin/showy-quota-fetch`: cache dir and files now persist as `0700`/`0600`
  instead of the user's default umask. CodexBar usage JSON stays user-only.

[Unreleased]: https://github.com/enieuwy/showy-quota/compare/v0.10.1...HEAD
[0.10.1]: https://github.com/enieuwy/showy-quota/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/enieuwy/showy-quota/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/enieuwy/showy-quota/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/enieuwy/showy-quota/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/enieuwy/showy-quota/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/enieuwy/showy-quota/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/enieuwy/showy-quota/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/enieuwy/showy-quota/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/enieuwy/showy-quota/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/enieuwy/showy-quota/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/enieuwy/showy-quota/compare/v0.2.5...v0.3.0
[0.2.5]: https://github.com/enieuwy/showy-quota/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/enieuwy/showy-quota/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/enieuwy/showy-quota/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/enieuwy/showy-quota/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/enieuwy/showy-quota/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/enieuwy/showy-quota/releases/tag/v0.2.0
