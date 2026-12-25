# Architecture

`showy-quota` has two integration families:

1. **Shell integrations for host bars.** tmux and the advanced zjstatus path use the existing shell data plane plus a shared native terminal-strip renderer; SketchyBar keeps its native shell row/icon renderer; Waybar and Polybar reuse the same data plane with their own transports (one JSON object per tick, one formatted line per tick).
2. **Standalone Zellij plugin.** Zellij's recommended path is a Rust/WASM plugin that fetches CodexBar serve directly and renders the same ANSI-styled terminal strip in-process.

```text
Recommended Zellij path:

codexbar serve /health + /usage
        ▲
        │ start if absent (Zellij background command pane)
        │
showy-quota-zellij.wasm
  ├─ WebAccess request to localhost /health and /usage
  ├─ OpenTerminalsOrPlugins startup of `codexbar serve`
  ├─ RunCommands provider discovery via `codexbar config providers --format json`
  ├─ RunCommands per-provider degraded fallback to `codexbar usage --provider <id> --format json --pretty`
  ├─ in-memory last-known-good data, kept per provider so one failure does not blow away the others
  └─ ANSI-styled terminal strip rendered directly in a one-line Zellij pane

Shell integrations:

codexbar serve /health + /usage  or  codexbar usage --format json
        ▲
        │ start if absent (managed pidfile)
        │
bin/showy-quota-fetch  ← shared cache envelope + flock + atomic publish
        ├──► bin/showy-quota-state                 (stable provider/layout state JSON)
        ├──► adapters/sketchybar/plugins/showy_quota.sh    (native SketchyBar rows + icons)
        ├──► bin/showy-quota-tmux-bar             (thin driver → native tmux #[…] renderer)
        ├──► bin/showy-quota-zellij-bar           (thin driver → native ANSI renderer for advanced zjstatus)
        ├──► bin/showy-quota-waybar               (thin driver → native Waybar JSON renderer)
        └──► bin/showy-quota-polybar              (thin driver → native Polybar %{…} renderer)
```

## Desktop bar surfaces

Waybar and Polybar own one line of a desktop panel and theme themselves, so
they take the renderer's structured band rather than its ANSI cells. Both read
the same filtered provider metrics (`metrics::provider_metrics`), pick each
provider's worst window with the same `template::worst_window` the prompt and
the plain-text templates use, and expand the same template vocabulary. The
difference is only how the band leaves the renderer:

- **Waybar** (`--emit waybar`) emits `{"text","tooltip","percentage","class"}`.
  `class` is a list: the `good`/`warn`/`bad`/`unknown` band, plus `stale` and
  `degraded` when they apply, because freshness is orthogonal to severity. The
  user's own stylesheet owns the colors, so `SHOWY_QUOTA_PALETTE_*` is not
  consulted. Waybar renders the label and tooltip as Pango markup, so both are
  escaped.
- **Polybar** (`--emit polybar`) emits one line with a `%{F#rrggbb}` per
  provider taken from the shared palette, and wraps the line in one `%{A1}`
  left-click action.

Clicks on both resolve through `linux_bar::click_action`, which shares
SketchyBar's `status_opens_page` rule — a provider incident opens its status
page only through the `status_url_is_openable` guard, anything else runs
`SHOWY_QUOTA_LINUX_CLICK` through the same `click_command_is_safe` guard — with
a configurable opener because Linux has no `open(1)`. Waybar binds `on-click`
to `showy-quota-waybar --click`, which re-resolves the action against the
current snapshot (`--emit click`) instead of freezing it in the panel config.

## Shell cache contract

The shell data plane is still the reliability boundary for tmux, SketchyBar, and advanced zjstatus composition.

- File: `${SHOWY_QUOTA_CACHE_DIR}/usage.json` (default: `${XDG_CACHE_HOME:-$HOME/.cache}/showy-quota/usage.json`) — a cache envelope object `{"schema":"showy-quota/cache@2","source":"serve"|"cli"|"unknown","providerMeta":{...},"providers":[...]}`, where `providers` carries the CodexBar usage array. `providerMeta` maps each published provider id to `{"source":..., "updatedAt": <epoch>}`: the fetch that actually measured that slice, not the publish that republished it (see "Per-provider freshness" below). Readers also accept legacy bare arrays and `cache@1` envelopes. Bare arrays use `source = "unknown"`; envelopes without provider metadata use the file's freshness. The next successful refresh upgrades either legacy format to `cache@2`.
- Stamp file: `${SHOWY_QUOTA_CACHE_DIR}/usage.json.updated-at`
- Payload and source commit via a **single atomic `rename(2)`**: the fetcher builds the whole envelope (payload + source) in one temp file and publishes it with one `mv`, so a reader can never observe a NEW payload paired with STALE (or missing) source metadata — there is no second file whose independent commit order could reopen that race. The generation stamp still commits last, since `cache_payload_marker` is derived from the published payload's on-disk identity (inode/mtime/size) and can only be minted once that identity is stable. CLI source is visibly degraded as `⚠cli`.
- `flock` path: `${SHOWY_QUOTA_CACHE_DIR}/usage.lock`
- owner-scoped `mkdir` fallback path: `${SHOWY_QUOTA_CACHE_DIR}/usage.lock.d`
  `owner.pid` contains the PID and its process start time (`ps lstart`, with
  locale `C` and timezone `UTC`). A matching running owner keeps the lock
  regardless of its age. A matching but hung owner retains it until the
  process exits or stops. A confirmed start-time mismatch permits recovery
  without signaling the unrelated process. Dead, stopped, zombie, and
  sufficiently old ambiguous owners still permit recovery. PID-only records
  lack a verified identity and follow the ambiguous-owner wait horizon.
- Validation: cache readers accept an empty provider array or an array with at least one usable record. They keep malformed siblings in the raw array so `state --explain` can report every provider's decision; display emitters ignore those siblings. Native provider acquisition and publication remain strict: every published record has a valid, unique provider id and typed usage fields, and every `cache@2` record has complete measurement metadata.
  Native refreshes seed only valid, unique cached records into the coordinator;
  malformed siblings remain available on the read/explain path but never enter
  a synthesized publication.
- Corrupt cache quarantine: if the existing usage cache fails validation before
  a fetcher-owned refresh path runs, it is moved to
  `usage.json.corrupt.<epoch>.<pid>` and old quarantine files are pruned
  (`SHOWY_QUOTA_CORRUPT_CACHE_RETENTION`, default `3`).

The fetcher prints the cache's bare provider array to stdout — never the envelope wrapper — regardless of whether it just refreshed or served stale bytes; this is unchanged for every caller. Callers must not differentiate; if they want freshness data they read `--age`, and if they want the source marker they read `cache.source` from `showy-quota-state` or call `showy_quota_cache_source`. During non-forced lock contention, a caller with an existing valid cache may emit that snapshot immediately while the lock holder refreshes. Forced refresh callers wait for the holder and retry recovery first, but still fall back to an existing valid cache if no refreshed cache is published; this preserves the fetcher's last-known-good output contract.

Freshness is a shared render concern. A shell cache is stale when `showy_quota_age_seconds "${SHOWY_QUOTA_USAGE_FILE}"` is greater than `SHOWY_QUOTA_REFRESH_SECONDS * 2 + SHOWY_QUOTA_CODEXBAR_CLI_TIMEOUT_SECONDS`: a healthy cycle lands at one refresh interval plus one surface tick plus one fetch, and a CLI fetch under load can take most of its timeout. Shell bar drivers pass stale/degraded flags to the native renderer so tmux and advanced zjstatus show one trailing stale indicator, grey frozen data, and hide elapsed markers; `showy-quota-state` reports the boolean and threshold.

### Per-provider freshness

Per-provider CLI fallback can preserve one provider's slice while every other
provider refreshes: without per-slice metadata, the carried-forward record
inherits the publish's mtime and presents stale data as freshly fetched.
Every publish therefore records `providerMeta` — `source` and `updatedAt` per
provider id, with `updatedAt` set to the current time for freshly measured
slices and to the *previous envelope's* values for carried-forward slices.
The Rust cache reader (`CacheFreshness`) and `showy-quota-state`'s
`providerFreshness` map both derive each provider's age from that timestamp,
and each stale provider renders exactly like a wholly stale strip (grey
chunk, no pacing marker) while its fresh neighbors keep their colors. A
`serve` source with a `cli`-sourced slice still shows the degraded marker.
Providers without metadata inherit the file's freshness rather than
inventing their own.

`SHOWY_QUOTA_NOW_EPOCH` pins the timestamps of new cache measurements. Native
coordinator timers still advance with monotonic elapsed time, so managed startup
and CLI fallback deadlines do not stop when the cache clock is pinned.

Refreshes prefer `${SHOWY_QUOTA_CODEXBAR_SERVE_URL%/}/usage` with `curl`.
The default base URL is `http://127.0.0.1:8080`. The `/health` probe uses
`SHOWY_QUOTA_CODEXBAR_SERVE_TIMEOUT_SECONDS` (default `10`) for fast liveness
detection. The `/usage` probe uses the larger
`SHOWY_QUOTA_CODEXBAR_SERVE_USAGE_TIMEOUT_SECONDS` (default `30`). A healthy
`codexbar serve` bounds collection per provider. It can use up to ~0.8x its
request deadline (~24s by default) to return healthy providers when a slow
provider degrades to an error row. The short health timeout would abandon that
usable partial response and fall back to visibly degraded CLI data whenever a
provider is briefly slow.

Before CLI fallback, `showy-quota-fetch` probes `/health` and, with
`SHOWY_QUOTA_MANAGE_SERVE=1` (default), starts `codexbar serve` in the
background with a pidfile. It uses the port from
`SHOWY_QUOTA_CODEXBAR_SERVE_URL` (default `8080`). Set `SHOWY_QUOTA_MANAGE_SERVE=0` to disable managed startup, or set
`SHOWY_QUOTA_CODEXBAR_SERVE_URL=` to skip HTTP entirely. While an existing
cache stays fresh under `SHOWY_QUOTA_REFRESH_SECONDS`, the fetcher may still
refresh from `codexbar serve` every
`SHOWY_QUOTA_CODEXBAR_SERVE_REFRESH_SECONDS`, so bars repaint after the
server's response cache changes. Failed HTTP probes keep serving the existing
cache; they do not invoke CLI fallback until the normal refresh interval ends.

Refresh cadence comes from one knob. `SHOWY_QUOTA_REFRESH_SECONDS` (default
`120`) defines the freshness contract. A managed `codexbar serve` starts with
`--refresh-interval` equal to it, so serve never collects more often than the
contract promises. The `/usage` poll re-reads at half that cadence
(`SHOWY_QUOTA_CODEXBAR_SERVE_REFRESH_SECONDS`, default `60`). Worst-case
displayed data age is ~1.5x the contract, inside the 2x stale horizon. Quota
windows move on hour scales, so oversampling only drains battery.
`SHOWY_QUOTA_MANAGE_SERVE=1` stays the default: a resident serve performs the
same collection work as CLI fallback without a full CodexBar process launch
per refresh. It also degrades per provider instead of failing the whole
snapshot. Both cadence knobs accept explicit overrides.

When a healthy `codexbar serve` reports a build `version` on `/health`,
`showy-quota-fetch` reuses it only if that build matches the installed
`codexbar --version`. Both values are reduced to a comparable version token:
the first `v?`-digit field, with `v` stripped. This matches glean's stale-serve
detector. A `CodexBar`-prefixed `/health` value therefore does not look stale.
A transient bare `CodexBar` yields no token, so the fetcher reuses the serve
and never recycles it.

On a real mismatch, such as an update that leaves a stale in-memory binary
serving the port, the fetcher recycles the serve and starts a fresh build. It
terminates a managed serve through its pidfile. For a foreign serve, it frees
the configured port only after it verifies each `lsof` listener PID as a
CodexBar serve, using the command basename plus a `serve` argument. It never
signals unverified listeners and has no name-based `pkill` fallback. If it
cannot safely free the port, it reuses the stale serve. It also reuses a serve
whose `/health` omits `version`, so builds that predate the field bypass the
gate. Recycling requires `SHOWY_QUOTA_MANAGE_SERVE=1`, runs under the existing
fetch lock, and falls back to reuse when no recycle mechanism is available.

The fetcher resolves the configured `codexbar` binary to an absolute path
before `--version` and before launching a managed serve. CodexBar reads its
version from the app bundle via `argv[0]`. A bare command name reports no
version in `--version` or serve `/health`. The version gate would then be
inert, and showy-quota's recycled serves would omit `/health.version`.

### Managed serve controls

`showy-quota serve status [--json]` inspects the shell fetcher's pidfile, configured local URL and port, `/health` response and version, failure count and backoff, and cache source and age. It never starts a process, changes the cache directory, removes a stale pidfile, or requests `/usage`. Status exits 0 only when the recorded managed process passes the pid, start-time, binary, and port checks and `/health` responds; it exits 1 otherwise. The JSON object groups fields under `managed`, `serve`, `failure`, and `cache`, with a top-level `healthy` boolean. A reachable foreign serve does not count as a healthy **managed** serve.

`showy-quota serve restart` requires `SHOWY_QUOTA_MANAGE_SERVE=1` and a loopback URL. It takes the shared refresh lock, stops only a verified managed process, starts the configured CodexBar binary with the URL's port and refresh interval, and waits for `/health`. It refuses to claim a restart when a foreign responder still owns the port. `showy-quota serve stop` removes a stale pidfile or stops only the identity-checked managed process under the same lock. Neither command fetches `/usage`; the normal cold refresh still owns quota collection. The standalone Zellij plugin manages its own process and does not use these shell controls.

The tmux and Zellij detail panes source showy-quota config when present, then run `${SHOWY_QUOTA_CODEXBAR_BIN:-codexbar} usage` directly because they display CodexBar's text UI, not the compact cache-backed renderer output.

## Standalone Zellij plugin contract

The plugin does not read the host cache and does not shell out to showy-quota scripts. Its default path is:

```text
web_request("/health") → start `codexbar serve` if needed → web_request("/usage") → parse → filter/order → render ANSI strip
```

It always requests `WebAccess`, then requests `OpenTerminalsOrPlugins` only when `manage_serve` is enabled and `RunCommands` only when degraded CLI fallback is enabled. If serve cannot be reached, the managed serve command uses the port from `serve_url` unless `serve_port` is set explicitly. CLI fallback is provider-aware: the plugin first runs `codexbar config providers --format json --pretty` once per discovery window, then issues one `codexbar usage --provider <id> --format json --pretty [--status]` per enabled provider. Successful per-provider records are merged into the in-memory payload incrementally, and one provider's failure or hang only stamps that provider's backoff — every other provider continues to render its last-known-good slice marked with `⚠cli`. Serve health probing continues so the plugin can switch back automatically.

The plugin keeps last-known-good JSON in memory for the pane/session. If refreshes fail after a success, it continues rendering the previous data and marks it stale at `2 × interval_seconds`. A provider record that measured nothing — no numeric positional window, and either an `error` or only `usageKnown:false` extra windows (CodexBar's offline fallback) — keeps the provider's previous usage and measurement time on both the serve and CLI paths, the same rule the shell fetcher applies to the shared cache. That preserves the user-visible last-known-good behavior without requiring `FullHdAccess` or a disk cache.

The same two paths also keep an **extra window** that a fresh record no longer sends, when that record still measured usage: CodexBar drops a window whose second endpoint failed (Cursor's Grok Bot). The kept window gets `showyQuotaLastKnownAt`, the epoch second it was last measured; a later carry keeps that first stamp. It is dropped when CodexBar sends the id again, or once its `resetsAt` passes (without a parseable `resetsAt`, one `windowMinutes` after the stamp; with neither, it is not kept). `usageKnown:false` placeholders are never kept. Nothing is carried when the record would grow past the larger of the two records CodexBar sent (plus the new stamps), and both paths drop kept windows, from the published payload and the stored baseline alike, when they would push the whole payload past its cap. The provider's own measurement time does not change, so only that window reads stale. The SketchyBar rows and ring grey it and drop its pace; it never blocks or is blocked, never becomes the provider's `worstWindow`, and never raises a client's low-quota alert; `presentation.providers[].windows[]`, `presentation.rings[].bars[]` and `providerMetrics[].extraRateWindows[]` carry it as `lastKnownAt`. The terminal strips, the vertical view, the prompt, templates and Waybar/Polybar have no per-window stale style, so they treat it as unknown, exactly as before it was kept. The native fetcher publishes the shared cache through this coordinator, so the shell surfaces see the same windows.

Hot-path compute is centralized in the native `showy-quota-render` binary. The tmux and advanced zjstatus shell bars render `--from-cache` first and start `showy-quota-fetch` in the background once the cache is older than the refresh interval (only a missing or unusable cache waits for a fetch); the standalone Zellij plugin uses the same Rust rendering core in-process; the prompt segment comes from `--emit prompt`; and the SketchyBar plugin gets its whole tick from `--emit sketchybar-frame`: the final `sketchybar --set` arguments (rows, markers, labels, colors, icons, click scripts, stale/shared-cycle handling), diffed against the last frame sent, plus the decision to redeclare items. The notch split comes from `--emit sketchybar-layout`. SketchyBar's shell keeps only host integration: item declaration/teardown, icon rasterization, and the `sketchybar` calls.

## Terminal rendering modes

`SHOWY_QUOTA_TERMINAL_BAR_MODE` (shell) / `terminal_bar_mode` (plugin KDL) sets the Zellij/tmux bar body: `auto` (default), `dual`, `dual2`, `mono3`, or `mono4`. In `auto`, each provider's body comes from the `SHOWY_QUOTA_PROVIDER_MODES` / `provider_modes` map (default `gemini=mono3,cursor=mono3`); providers without an entry render `dual`, except model pools — a provider whose `extraRateWindows` carry all its positional slots auto-detects as model-pooled and splits into one standalone `dual` per pool (`AGᴳ`, `AGᶜ`); a single pool stays one plain `dual`. `mono4` is opt-in only; an explicit `provider=dual2`/`mono4` forces the pool view and never happens automatically for `mono4`.

`mono3` packs primary/secondary/tertiary into one U+1FB00 sextant row; `mono4` packs up to four windows into one U+1CD00 octant row. Both use a single provider-level foreground color (`SHOWY_QUOTA_MONO_COLOR_MODE` / `mono_color_mode`: `lowest` (default) or `primary`), dimmed only when every present window is a long-horizon cap. Pacing markers are the `SHOWY_QUOTA_MONO_MARKERS` / `mono_markers` list of window slots (`primary`, `secondary`, `tertiary`, `quaternary`; default `primary`; `none` disables); the first marker uses `palette_elapsed`, the rest `palette_elapsed_long`. More than two markers crowd an 8–12 cell bar. Stale snapshots hide markers.

`mono4`'s windows are assembled generically from `usage.primary/secondary/tertiary` plus `usage.extraRateWindows` (distinct windows, slots first, deduped) — e.g. Antigravity's Gemini and Claude+GPT session/weekly pools. It requires an octant-capable terminal:

| body | glyphs | renders in |
|---|---|---|
| `dual` | half-blocks (U+2580) | every terminal |
| `mono3` | sextants (U+1FB00) | most, incl. Alacritty, iTerm2 |
| `mono4` | octants (U+1CD00, Unicode 16) | Ghostty, kitty, WezTerm, libvte only |
| `dual2` | half-blocks (U+2580) | every terminal |

Run `python3 docs/scripts/preview-quad-octants.py` to test a terminal and preview `mono4` before enabling it; octants render as tofu where unsupported.

`dual2` splits a model-pooled provider into one standalone `dual` per pool (`AGᴳ` Gemini, `AGᶜ` Claude+GPT), each rendered by the normal `dual` path (half-blocks, every terminal). It pairs `usage.extraRateWindows` by family (session+weekly), unions any positional pool not carried by the extras, and a single pool stays one plain `dual`. Auto-detection treats a provider as model-pooled only when its extras carry *more* pools than the positional slots expose, so a coincidental `windowMinutes`/`resetsAt` collision between a positional slot and one extra (e.g. Codex's main weekly and its Spark weekly) is not mistaken for pooling. Force per provider via `PROVIDER_MODES=<provider>=dual2`.

Window slots are semantic in every mode. A provider is renderable when any
primary/secondary/tertiary window reports a numeric `usedPercent`. Each live
window renders in its own row, marker, and color role. A gap keeps later
windows in place: a missing secondary never pulls the tertiary up. The
exception is the **primary** slot. When it is absent, present windows
left-compact into the leading slots so the live window drives the primary row
and countdown.

This is how Codex renders after OpenAI temporarily removed the 5h limit
(`usage.primary: null`). The weekly cap promotes into the primary row with
its real reset countdown instead of an empty top row and an `idle` label.
A provider with exactly **one** live window renders as a single full-height
bar: a solid `█` body in the terminals, or one centered native SketchyBar row.
It has no empty second row or stranded lane. A promoted window with no reset
that is still full reads `idle`, and a provider with no present window at all
is `idle`.

Promotion changes only the render view. `showy-quota-state` still reports the
raw positional windows untouched.

Color and pacing follow each window's **horizon**, not its row position. A window is dimmed — its severity color scaled by `SHOWY_QUOTA_PALETTE_DIM_SCALE` / `palette_dim_scale` (default `0.55`), or an explicit `SHOWY_QUOTA_PALETTE_DIM_*` override — when its `windowMinutes` is at or beyond `SHOWY_QUOTA_DIM_WINDOW_MINUTES` / `dim_window_minutes` (default `10080`, i.e. weekly or monthly). Shorter live tiers (5h, daily) stay at full brightness, and windows without a known `windowMinutes` are treated as bright. So a time-tiered provider (Codex/Claude: 5h + weekly) shows a bright 5h row over a dimmed weekly row; Antigravity's split Gemini and Claude+GPT pools each show a bright 5h row over a dimmed weekly row; uniform daily pools (Gemini) dim none. The `dual` body draws a pacing marker on each row; the mono bodies draw only the configured marker slots.

Pools that share one billing cycle — identical `resetsAt` and `windowMinutes` across at least two present slots — are an exception. They are parallel usage *categories* within a single budget (e.g. Cursor's Total/Auto/API on one 30-day cycle), not a live tier over a longer cap, so they render at full brightness regardless of horizon and draw a single pacing marker (the others would land on the identical column). This is why `cursor` ships as `mono3` by default.

The stacked modes collapse to the densest body the data supports: `mono4` needs four assembled windows (else it falls back to `mono3`, then `dual`); `mono3` needs a tertiary slot (else `dual`). Model-pooled Antigravity carries session+weekly windows per pool, so `auto` splits it into `AGᴳ` + `AGᶜ`; if a stacked body is forced, missing lanes still collapse the body rather than leaving empty rows, matching SketchyBar dropping an absent row.

### Plain-text templates

`showy-quota-render --emit template --format '{sigil} {remaining}% {countdown}' --from-cache` expands the format once per visible provider. Each expansion uses that provider's window with the **lowest remaining percentage**, including known extra-rate windows. Equal values keep the first window in primary, secondary, tertiary, then extra order. `--join SEP` joins expansions; the default separator is one space. An empty set prints an empty line. `showy-quota prompt --format '{provider}: {used}%'` selects the **single worst window across all providers** instead. Without `--format`, the prompt keeps its existing output (`{sigil} {used}% {countdown}{stale}`).

| Field | Text |
|---|---|
| `{provider}` / `{sigil}` | Provider ID / display sigil |
| `{used}` / `{remaining}` | Integer percentages without `%` |
| `{countdown}` | Reset countdown; empty when unknown |
| `{class}` | Configured severity: `good`, `warn`, or `bad` |
| `{window}` | `primary`, `secondary`, `tertiary`, or an extra-rate window title (`extra` if unnamed) |
| `{stale}` | A space and the configured stale glyph when the cache is stale; empty otherwise |

Use `{{` and `}}` to print literal braces. Unknown or unclosed fields fail with exit code 2 and name the field. Each expansion removes trailing ASCII spaces, so the default prompt does not leave a space when the reset time is unknown. Template output has no ANSI codes. The existing prompt `--ansi` option still controls color for a custom prompt format.

### Vertical view

`showy-quota-render --emit vertical` renders the same data on the other axis: one line per quota window instead of one line per provider. It exists for surfaces that own rows rather than columns — an SSH session on a phone, a tall sidebar pane — where the strip's whole reason for packing windows into one line disappears.

Every mosaic trade-off inverts with it. A window gets a full-height `█` bar, its horizon label, its own remaining percent and its own countdown, so nothing is encoded in half-block/sextant/octant sub-rows and no octant-capable terminal is required. Bodies (`dual`/`mono3`/`mono4`/`dual2`) and `SHOWY_QUOTA_TERMINAL_BAR_MODE` therefore do not apply. `SHOWY_QUOTA_VERTICAL_BAR_WIDTH` (default `16`, min 8) sets the body width; a default line is 43–45 columns — the widest sigil and horizon label in the snapshot set the rest, since a model-pooled provider's family tag (`AGᴳ`) costs every row a column — so it does not wrap on a phone.

A line is `⟨chip⟩ ⟨horizon⟩ ▕⟨bar⟩▏ ⟨percent⟩ ⟨countdown⟩ ⟨clock⟩`. The sigil chip is a coloured pill on the first line of each provider block only; continuation lines hold its width but stay on the page background, because a tinted letterless stub reads as the leading cells of the bar. The label sits *outside* the plate for the same reason — sharing the track's background hides where measurement begins. The percentage never inherits a dimmed band: it is the row's primary reading.

Three strip conventions are deliberately dropped, because each exists to compress information this view has room to state outright:

- **No dimming.** Dim says "weekly/monthly cap" in a body with no room to write it. Here the horizon is printed in its own column, so dim would restate a literal label at the cost of contrast on the glyphs that matter.
- **Pacing markers are ticks, not cells.** The marker is `│` drawn *over* the track (the cell keeps its fill state as background), so it can never be mistaken for usage or punch a hole in a full bar. One marker per line means one `palette_elapsed`; `palette_elapsed_long` and `mono_markers` do not apply.
- **Months, not calendar days.** A 30d and a 31d cycle are both monthly, so a roughly four-week horizon is labelled `1mo` rather than a raw day count that invites a meaningless comparison. Longer horizons round to whole months (`2mo`, `3mo`).

Windows are the strip's own inputs — positional slots plus `extraRateWindows` with known usage — with three selection rules. Positional slots are never deduplicated against each other, because Cursor's Total/Auto/API report one identical reset, horizon *and* usage yet are three distinct pools. Extras are dropped when they only republish a kept window (same horizon, reset and usage; for a model-pool provider the reset may be up to a minute off, by the strip's own one-to-one mirror rule), which is how a pool CodexBar publishes both ways draws once; usage is part of that identity because distinct pools legitimately share a reset (Claude's weekly cap and its `Fable only` pool). A dropped extra still hands its **title** to the slot it republished, so Antigravity's two weekly slots render `7dᴳ`/`7dᶜ` instead of losing the only information that distinguishes them.

Labels are earned, not decorative: a window whose horizon is unique renders bare (`5h`, `7d`, `1mo`). A named window sharing a horizon takes the strip's existing superscript family tag (`7dᶠ`), and a nameless slot falls back to its slot ordinal (`1mo¹`, `1mo²`, `1mo³`) — but only when another nameless slot shares that horizon, so a lone slot beside a named window stays bare.

`SHOWY_QUOTA_VERTICAL_SORT` chooses the order. `provider` (default) keeps CodexBar's provider blocks with one blank line between them, which is what makes the grouping parse at a glance. `urgency` flattens the blocks so the window closest to running out is the first line, sorted by remaining then time-to-reset with ties falling back to CodexBar's own slot order; every line then carries its own chip and no separators are drawn.

`SHOWY_QUOTA_VERTICAL_RESET_CLOCK` appends each window's local reset time (`11:54`), answering *when* for rows that all read `1d`. It is **on** by default: the six columns it costs are columns this view has, and a clocked line still fits an SSH session on a phone. Set it to `0` to trade the wall time back for the width. The clock uses `SHOWY_QUOTA_RESET_DESCRIPTION_TIMEZONE_OFFSET` when set, otherwise the host's local offset, so it agrees with the countdown beside it.

Shared-cycle brightness and severity bands follow the strip. A stale snapshot suppresses pacing markers exactly as the strip does, but keeps every countdown — the countdown is the reading, not the pacing, and its stale colour already says the snapshot is old. Strip-level `stale`/`degraded_cli` glyphs move to their own trailing line, since a vertical view has no shared line to trail them on.

Cadence is the caller's: the renderer prints one frame. A live panel is a loop that warms the cache (`showy-quota-fetch`, which stays inside `SHOWY_QUOTA_REFRESH_SECONDS`) and redraws in place.

### Bar configuration reference

| Env (shell) / KDL key | Default | Meaning |
|---|---|---|
| `SHOWY_QUOTA_TERMINAL_BAR_MODE` / `terminal_bar_mode` | `auto` | `auto`, `dual`, `dual2`, `mono3`, `mono4` |
| `SHOWY_QUOTA_PROVIDER_MODES` / `provider_modes` | `gemini=mono3,cursor=mono3` | per-provider body in `auto`; model pools (extras carry all slots) split into standalone `dual` widgets per pool; `provider=mode,…` overrides |
| `SHOWY_QUOTA_MONO_COLOR_MODE` / `mono_color_mode` | `lowest` | mono3/mono4 chunk color: `lowest` or `primary` |
| `SHOWY_QUOTA_MONO_MARKERS` / `mono_markers` | `primary` | comma list of paced slots; `none` disables |
| `SHOWY_QUOTA_PALETTE_ELAPSED` / `palette_elapsed` | `be95ff` | first pacing marker color |
| `SHOWY_QUOTA_PALETTE_ELAPSED_LONG` / `palette_elapsed_long` | `3ddbd9` | second+ pacing marker color |
| `SHOWY_QUOTA_DIM_WINDOW_MINUTES` / `dim_window_minutes` | `10080` | windowMinutes at/above which a window dims (weekly) |
| `SHOWY_QUOTA_PALETTE_DIM_SCALE` / `palette_dim_scale` | `0.55` | brightness scale for dimmed (long-horizon) windows |
| `SHOWY_QUOTA_ZELLIJ_BAR_WIDTH` / `bar_width` | `12` | bar cell width (min 8) |
| `SHOWY_QUOTA_VERTICAL_BAR_WIDTH` / `vertical_bar_width` | `16` | `--emit vertical` bar cell width (min 8) |
| `SHOWY_QUOTA_VERTICAL_SORT` / `vertical_sort` | `provider` | `--emit vertical` order: `provider` blocks or `urgency` |
| `SHOWY_QUOTA_VERTICAL_RESET_CLOCK` / `vertical_reset_clock` | `1` | append each window's local reset clock (6 columns) |

## Failure semantics

| Condition | Shell integrations | Standalone Zellij plugin |
|---|---|---|
| `codexbar serve` unavailable | Fetcher starts serve, then falls back to provider-aware CLI (`⚠cli`) if startup/probe fails | Plugin starts serve via background command pane, then falls back to provider-discovery + per-provider `codexbar usage --provider <id>` calls (`⚠cli`) if needed |
| CodexBar CLI returns non-JSON | Provider call recorded as failed; cache otherwise untouched | Per-provider result rejected; the provider's previous in-memory slice (if any) remains |
| CodexBar JSON fails validation | Same — preserve last good cache | Same — preserve last in-memory value |
| No prior valid data | Renderers print `AI ?` or `AI idle` depending on path | Pane shows unavailable/invalid message or `AI idle` |
| Data older than stale threshold | One trailing `⚠`, grey frozen quota data, no elapsed markers | Same visual stale behavior from in-memory age |
| Zellij permission denied | Not applicable to shell/zjstatus feeder | Pane shows `showy-quota: permission denied` |

### Diagnosing a failed refresh

The SketchyBar plugin refreshes with `( fetch ) &` and stderr on `/dev/null`, so
`SHOWY_QUOTA_DEBUG=1` cannot be observed in a background cycle. Two records
survive it instead:

- `SHOWY_QUOTA_LOG_FILE=<path>` appends every `showy_quota_log` line, each
  prefixed with an epoch and the pid. It is opt-in, writes only on the cold
  fetch path, and never gates on `SHOWY_QUOTA_DEBUG`.
- `<cache>/provider-failures/<id>` holds the epoch on line 1 (the only line the
  backoff check reads) and `rc=<code>` on line 2. `rc=124` is the hard timeout,
  `rc=125` the output cap (both enforced by `showy-quota-render --run-bounded`,
  which runs each `codexbar` call in its own session), `rc=unrenderable` a payload with no usable window,
  and any other code comes straight from `codexbar`.

A provider whose collection needs host privileges — the browser-cookie
providers — can fail only in the background cycle, because the responsible
process there is the bar, not your shell. A macOS upgrade resets those grants.

## Why bash and Rust, not Python/Go

The old `ai-quota` predecessor was Python with a daemon, sidecar, and `--client-defaults` indirection. That stack made sense when it also had to talk to providers. CodexBar removed that need for host bars: bash + `jq` remains the lowest-friction glue for the cold fetch path and host integration, while every hot render/compute path (terminal strips, prompt segment, providerMetrics, SketchyBar rows) is small and deterministic enough to centralize in Rust.

Zellij is different at the integration boundary. A high-value Zellij integration must be a standalone WASM plugin so users can install one artifact and avoid `zjstatus`, feeder loops, and shell-script setup. Zellij officially supports Rust plugins, so the standalone pane uses Rust in-process; tmux, advanced zjstatus, and SketchyBar keep shell drivers but delegate all row/strip compute to `showy-quota-render`. The shell cache remains the host-bar reliability boundary.

Go is not used because the Zellij plugin API is Rust-first. TinyGo/community bindings would add WASI/API risk, and a Go CLI plus Rust plugin would split compiled logic across two languages.

## Provider id mapping

CodexBar's JSON `provider` field is the canonical id and matches the filename of its bundled SVG (`ProviderIcon-<id>.svg`). The SketchyBar plugin uses these one-to-one — no remapping table.

`share/providers.tsv` holds the stable two-letter sigils, default display ranks, and optional SketchyBar app-font icon names. Shell reads the sigils and ranks once with bash builtins; Rust embeds the whole registry in the core and alone decides SketchyBar logos (rows icon and ring centre). Add or change a provider's display identity there, not in each renderer. Unknown CodexBar providers retain the first-two-letters sigil fallback. CodexBar still owns discovery, live status, and SVG icons.

Provider render order is deterministic. `SHOWY_QUOTA_PROVIDERS` / plugin `providers`, when set, is both an allow-list and render order. Otherwise `SHOWY_QUOTA_PROVIDER_ORDER` / plugin `provider_order` ranks providers without filtering them; missing providers are skipped, and unlisted providers render after ranked providers sorted by id. The default rank comes from `share/providers.tsv` and remains `codex,claude,copilot,opencode,gemini`.

## Adding a new SketchyBar provider

CodexBar discovers providers; this repo discovers them via the cache content. Enable the provider in CodexBar and wait for the next refresh cycle. Zellij/tmux terminal strips render new providers automatically. SketchyBar declares/removes provider items on the next plugin tick after the filtered provider set changes; no reload is required after the initial install.

## External layout managers

`bin/showy-quota-state` is the public bridge for configs that need CodexBar's filtered provider/layout state without duplicating CodexBar or renderer internals. It honors `SHOWY_QUOTA_PROVIDERS` / `SHOWY_QUOTA_PROVIDERS_EXCLUDE`, preserves renderer order, and emits:

The state JSON declares `schemaVersion: 1`. The draft 2020-12 contract is at `share/schema/showy-quota-state.schema.json`. Consumers should check the version before reading fields. Version 1 keeps existing field names and nesting. New optional fields may appear without a version change; removing fields, renaming them, or changing their types needs a new version. `showy-quota --diagnose --json` carries its own top-level `schemaVersion: 1` and embeds the state as `state` without changing it. Moving `sketchybar` into an `adapters` namespace is future breaking work, not part of version 1.

| Field | Meaning |
|---|---|
| `schemaVersion` | Integer state contract version; currently `1`. |
| `available` | Whether a valid cache was read. |
| `stale` | Whether cache age exceeds `SHOWY_QUOTA_REFRESH_SECONDS * 2 + SHOWY_QUOTA_CODEXBAR_CLI_TIMEOUT_SECONDS`. |
| `cache.source`, `cache.degraded` | Cache source marker (`serve`, `cli`, or `unknown`) and whether CLI fallback is visible. |
| `cacheAgeSeconds` | Seconds since usage cache mtime, or `null` when absent. |
| `staleAfterSeconds` | Numeric stale threshold. |
| `providers[]` | Filtered provider id strings in render order (for example, `"codex"`). This is the stable flat list external layout managers use for item reconciliation. |
| `providerMetrics[]` | Filtered provider metrics in render order, plus valid errored providers after the same allow/exclude/order filters. Renderable entries are `{ "provider": "codex", "windows": { "primary": W\|null, "secondary": W\|null, "tertiary": W\|null }, "extraRateWindows": [E...], "error": null }`; errored entries use the same window keys set to `null`, `extraRateWindows: []`, and `error: { "kind": K, "message": M }`. A provider counts as renderable with a numeric `usedPercent` on a positional window; extra rate windows alone do not count, matching the strip's `AI idle`. |
| `providerMetrics[].windows.*` | Positional window slots; missing or non-numeric `usedPercent` slots are `null` and never shifted up. `W` contains `usedPercent`, `remainingPercent`, `resetsAt`, `resetDescription`, `windowMinutes`, and `minutesUntilReset`. |
| `providerMetrics[].extraRateWindows[]` | Extra rate windows from CodexBar. `E` adds `title` and `usageKnown` to the same usage fields as `W`; unknown usage keeps usage fields `null`. |
| `providerMetrics[].error` | `null` for renderable providers. For non-renderable provider errors, `kind` is bucketed by case-insensitive message substrings (`auth`, `login`, `session`, or `token` → `auth`; `cookie` → `cookies`; `timeout`, `connect`, `network`, or `refused` → `network`; otherwise `unknown`) and `message` is sanitized for state JSON/diagnose output. |
| `providerFreshness` | Map from rendered provider id to `{source, updatedAt, ageSeconds, stale}`, derived from the envelope's `providerMeta` plus the file mtime. Everything the per-provider freshness section describes, keyed by what the strip actually drew. |
| `emptyReason` | Why the surface is empty, when it is: `unavailable` (no cache), `no-providers` (CodexBar published an empty inventory), `filtered` (allow/exclude lists removed every provider), `idle` (providers exist and are unused), or `null` (something rendered). The strip prints the matching label (`AI idle`, `AI none`, `AI filtered`). |
| `sketchybar.compactRecommended` | `providerCount >= SHOWY_QUOTA_SKETCHYBAR_COMPACT_PROVIDER_COUNT`. |

`showy-quota-state --explain` lists one decision for every raw cache record. Add `--json` for a JSON array of `{provider, reason, sourceIndex, position, rankSource, orderRank, renderPlan}`. `provider` can be `null` or another invalid raw value. `sourceIndex` is the zero-based cache slot. `position` is the zero-based filtered order, or `null` when excluded. `rankSource` names `allowlist`, `provider_order`, or `cache`; `orderRank` is the zero-based rank in that source, or `null` for an unlisted provider. `renderPlan` is the provider's bar plan (requested and effective mode, collapse reason, families, and windows), or `null` when it has none. Reasons are `included`, `excluded_by_allowlist`, `excluded_by_denylist`, `excluded_by_windows` (`SHOWY_QUOTA_WINDOWS` or `SHOWY_QUOTA_WINDOW_MODE` leaves no window to draw), `invalid_id`, `error_record`, and `no_numeric_usage_window`. Invalid ids and error records take priority over filters; deny-list wins over allow-list. The text form prints provider, reason, position, rank source, order rank, requested mode, effective mode, collapse reason, and family labels as tab-separated values. This path inspects the cache; it does not fetch provider usage or add fields to the default state JSON.

The diagnose text includes a cached provider-decision section. The diagnose JSON includes the same decisions in `providerDecisions`; it keeps the embedded state unchanged. The fixture test uses Python `jsonschema` with draft 2020-12 when the module exists, or a `jq` structural check otherwise. CI installs Bash and `jq`, but does not install `jsonschema`.

`providerMetrics` is computed by the native renderer (`showy-quota-render --emit metrics`, the same binary the bar drivers use), which `showy-quota-state` invokes with the raw CodexBar payload on stdin; the shell no longer parses reset times or window math, so the metrics are deterministic across platforms (no BSD/GNU `date` divergence). Provider ids in `providerMetrics` are validated with the same strict predicate as the rest of the pipeline — `.`, `..`, and leading-dash ids are rejected, not merely regex-matched. The flat `providers[]` list, `available`, `stale`, cache, and `sketchybar` fields remain shell-owned.

Consumers should treat `available=false` as "leave the current layout alone"; it means no last-known-good cache exists yet.

### Presentation contract

The state JSON also carries `presentation`, an optional schema-1 object for
clients that draw quota but must not recompute it. Such a client reads only
this object; it does not parse `config.env` or the raw cache.

| Field | Meaning |
|---|---|
| `presentation.now` | Epoch seconds that every relative value below uses. |
| `presentation.usageFile`, `configFile`, `configLoaded` | Resolved cache and config paths (`configFile` is always a string, also under `SHOWY_QUOTA_NO_CONFIG`) and whether the config loaded. |
| `presentation.staleAfterSeconds`, `refreshTimeoutSeconds` | The stale limit and the Refresh timeout. |
| `presentation.goodMinRemaining`, `warnMinRemaining`, `timeWarnMinutes` | The configured thresholds, for legends only. |
| `presentation.providers[]` | Authoritative inventory: the same ids in the same order as `providerMetrics`. Each entry has `id`, `name`, `tag`, `logo` (the absolute path of `ProviderIcon-<id>.svg` in `SHOWY_QUOTA_CODEXBAR_RESOURCES`, the SVG SketchyBar draws, or `null` when that file does not exist), `plan`, `state` (`fresh`, `stale` or `error`; a provider without windows is `error`), `reason`, `updatedAt`, `ageSeconds`, `windows`, `worstWindow` (a slot name), `quotaRank`, `status` and `extras` (`cost`, `credits`, `bankedResets`, `details`). |
| `presentation.providers[].windows[]` | Every named window, without deduplication: `slot` (`primary`, `secondary`, `tertiary` or `extra:N`), `label`, `usageKnown`, `idle`, `usedPercent`, `remainingPercent`, `severity` (the band), `policy`, `resetsAtEpoch`, `resetDescription`, `windowMinutes`, `minutesUntilReset`, `expired`, `urgent`, `timeLeftFraction` and `lastKnownAt` (set on an extra window CodexBar stopped sending: last-known values, no `timeLeftFraction`). Unknown usage keeps the percents and `severity` `null`. Pools such as Cursor's Grok Bot are `extra:N` windows of their provider. |
| `presentation.rings[]` | SketchyBar's ring strip as data, from the same `ring_units` and stale ages as `--emit sketchybar-frame` with the ring body, in pill order: one unit per provider, or per model pool (`antigravity.g`, `antigravity.c`, `cursor.p0`). Each unit has `unit`, `provider`, `name`, `title` (the popup title), `pool` and `poolName` (no `pool` when the unit has a logo of its own), `logo` (the unit's logo file, the one the ring draws: the provider's, or an `@id` extra-window entry's), `ring` (the longest window) and `bars` (up to two shorter windows, shortest first), `label` (the strip label, glyphs included), `countdown` (without glyphs), `countdownMinutes`, `countdownTitle`, `urgent` (inside the time-warn window), `note`, `stale`, `staleMark` (only this provider's slice is stale), `staleNote`, `error` (`kind`, `message`, `lastRemaining`, `lastAt`), `incident` and `banked`. A window has `title`, `windowMinutes`, `length`, `remainingPercent`, `severity` (kept when stale; `null` when unknown), `paceFraction` (the fraction of time left; `null` when the strip draws no pace), `resetText`, `minutesUntilReset`, `breakdown`, `unknown`, `blocked` and `lastKnownAt` (the epoch second a window CodexBar stopped sending was last measured, else `null`: draw it stale). Optional: older producers omit it. |

The Tern plugin, a separate project, is one such client. Its host half polls
the cache and config bytes every 2 seconds without a process. It runs
`showy-quota-state --no-fetch` when they change or once a minute, with one
request in flight. On a failed or invalid run it keeps the last good document
and shows every provider stale; there is no raw-cache fallback.

The SketchyBar plugin triggers `showy_quota_provider_change` when that filtered provider set changes, so configs can subscribe without polling if they want immediate layout reconciliation.
