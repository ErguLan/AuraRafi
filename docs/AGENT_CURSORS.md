# Agent Cursors Overlay

`crates/raf_agent_cursors` builds the standalone `raf-agent-cursors` binary.
It draws an animated, transparent, click-through overlay with one triangular
cursor per active agent over the editor client area. The overlay runs in its
own process and never links into the editor, renderer, or game runtime; it only
reads project metadata under `<project>/.aura_rafi/`.

The generated cursor icon asset lives at `assets/ui/cursors/agent_cursor.png`.
The overlay runtime draws it procedurally so it needs no image decoder or font
crate at runtime.

## In-process presence v2 (editor and Pilot)

The editor now renders the primary presence overlay inside its own compositor
as a dedicated RafUI layer (`pilot_presence.rs`, layer owner
`PilotWorkbench::presence_layer`). The standalone `raf-agent-cursors` process
remains as a compatibility consumer of the shared feed; the in-process overlay
does not depend on its heartbeat.

- **Pilot cursor**: a precision reticle plus a dark glass nameplate built from
  RafUI primitives and shared fonts. States map to vector icons and semantic
  colors (Ready, Thinking, Acting, Waiting, Playing, Error, Paused). It appears
  whenever the Pilot bar is open or a request is active, even with a single
  agent. It hides at rest instead of leaving fake pointers behind.
- **Anchors**: Pilot actions carry semantic anchors. Entity anchors project
  through the same editor camera view-projection used by the viewport; world
  anchors project directly; UI-free catalog edits that resolve no entity keep
  an honest empty anchor instead of inventing a position. Off-viewport anchors
  clamp to a small edge pin without a reticle. CLI/MCP feed agents use the
  shared feed's normalized viewport coordinates.
- **Guide annotations**: arrows, boxes, circles and labels anchor to entities,
  world points or normalized viewport coordinates. Each has its own color,
  step number, TTL (0.8–15 s) and the bar's Clear marks action.
- **Multi-agent rail**: with two or more visible agents (Pilot plus CLI/MCP
  clients), a compact numbered rail appears in the top-right of the viewport.
  Outside Pilot, the single-CLI rule stays as before: external feed cursors
  appear only when at least two external agents are active. Feed entries with
  id `pilot` or harness `editor` are ignored to avoid duplicating the
  built-in Pilot cursor.
- **Settings**: `show_agent_cursors` gates the cursor and rail layer for Pilot
  and external agents; hiding it keeps Guide annotations available. Camera
  follow uses `pilot_camera_follow`; edit confirmation holds use the
  `pilot_permission` profile (Ask, Auto, Wide, Free).
- **Feed compatibility**: `.aura_rafi/agent_cursor_feed.json` version 1 keeps
  its schema unchanged. The editor reads it at a bounded 150 ms cadence and
  projects alive external agents with their latest journal cursor.

## Usage

```text
raf-agent-cursors --project "D:\Projects\MyProject" [--fps 30] [--print] [--exit-when-idle]
```

- `--project <PATH>`: project root containing `.aura_rafi/`; defaults to the
  current directory.
- `--fps <N>`: render rate while visible, clamped to `15..=60` (default 30).
  Feed/override polling runs at 10 Hz; animation frames sleep between updates.
- `--print`: headless mode that logs parsed state and events instead of
  creating a window. It still writes the detection heartbeat.
- `--exit-when-idle`: exits after 10 seconds without an active overlay
  (fewer than two alive agents, disabled, or no fresh feed).
- `--help`, `--version`: usage and version.

An authorized local build can run it with:

```text
cargo run -p raf_agent_cursors --bin raf-agent-cursors -- --project "D:\Projects\MyProject"
```

## Data Files

All files live under `<project>/.aura_rafi/`. The editor collaboration layer
writes the feed and endpoint atomically.

### `agent_cursor_feed.json` (input)

```json
{
  "version": 1,
  "project_name": "MyProject",
  "process_id": 12345,
  "updated_at_ms": 1760000000000,
  "enabled": true,
  "overlay_detected": false,
  "agents": [
    {
      "id": "agent-1",
      "number": 1,
      "name": "Builder",
      "role": "programmer",
      "harness": "cli",
      "state": "alive",
      "last_seen_ms": 1760000000000,
      "expires_at_ms": 1760000030000
    }
  ],
  "events": [
    {
      "seq": 12,
      "at_ms": 1760000000000,
      "agent_id": "agent-1",
      "number": 1,
      "name": "Builder",
      "harness": "cli",
      "command": "game.add",
      "ok": true,
      "changed": true,
      "summary": "added cube",
      "cursor": {"x": 0.42, "y": 0.31}
    }
  ]
}
```

- `cursor.x` / `cursor.y` are normalized `0..1` within the editor client
  area. Missing, malformed, or non-finite coordinates fall back to a
  deterministic central viewport point derived from a hash of
  `command|summary`.
- `events` are newest-last and bounded by the writer. On first read the
  overlay records the newest `seq` and does not replay history.
- An agent is alive when `state == "alive"`, or `state == "idle"` while
  `now <= expires_at_ms` (or `last_seen_ms + 30s` when no expiry is given).
- The overlay shows cursors only when the feed is valid, fresh, `enabled` is
  true, no override disables it, and at least two agents are alive. With zero
  or one alive agent the window is fully hidden/transparent.
- Freshness: `updated_at_ms` older than 30 seconds clears the overlay; older
  than 120 seconds or a dead editor process makes the overlay exit cleanly.
- Event behavior: `ok == true && changed == true` animates an ease-out
  450 ms move to the target and shows an expanding click ring plus a subtle
  pulse on arrival. Other events (`changed == false` or `ok == false`) show
  a smaller click pulse at the current position without moving.
- Cursor labels read `Agent <number> · <name>`, adding
  ` · BY <HARNESS UPPERCASE>` only when `harness` is non-empty. Colors follow
  vivid per-agent palette order (cyan, magenta, amber, lime, violet, coral,
  sky blue, orange, then generated hues), adapting to the active agent count.

### `agent_endpoint.json` (editor fallback)

When `feed.process_id` is missing or zero, the overlay reads
`process_id` from `.aura_rafi/agent_endpoint.json` (the editor attach
descriptor) to track the editor window and check process liveness.

### `agent_cursors.json` (override)

Optional manual/engine override:

```json
{ "enabled": false }
```

If present and `enabled` is `false`, the overlay hides even when the feed is
active. A missing override or `enabled: true` leaves the feed's `enabled`
flag in control. The process keeps polling and publishing its heartbeat while
hidden so re-enabling is immediate.

### `cursor_overlay.json` (heartbeat output)

Every ~0.9 seconds while alive, the overlay writes atomically:

```json
{ "version": 1, "pid": 54321, "updated_at_ms": 1760000000000 }
```

On exit it removes this file only if the recorded `pid` is still its own.
The editor detects a live overlay when the file is under 5 seconds old and the
pid is alive.

## Window Behavior (Windows)

- Raw Win32 FFI only (`user32`, `gdi32`, `kernel32`);
  no additional window crate dependency.
- Creates a `WS_POPUP` window with `WS_EX_LAYERED | WS_EX_TRANSPARENT |
  WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`, so it never steals
  focus or pointer input.
- Finds the main visible, non-minimized, titled top-level window for the
  editor pid via `EnumWindows`, reads its client rect and screen origin with
  `GetClientRect`/`ClientToScreen`, and keeps the overlay sized and aligned to
  that client area. The overlay hides while the editor is minimized, has no
  eligible window, or is not the foreground application, and retries.
- Renders 32-bit premultiplied BGRA into a top-down DIB section and presents
  with `UpdateLayeredWindow` using `AC_SRC_OVER`/`AC_SRC_ALPHA`. Transparent
  pixels fully hide the window surface when overlays are disabled or empty.
- Each agent starts at window-local `(0, 0)` when first seen, moves with an
  eased transition, keeps its last target, and can drift subtly while idle.

## Non-Windows Behavior

On non-Windows targets the crate compiles with a minimal polling stub that
logs the unavailable-window notice and hides drawing. Feed parsing, event
logging (`--print`), heartbeat writes, exit-on-stale logic, and idle exit all
still run; `find_editor_rect` returns `None`, so no window is shown.

## Disabling and Integration

- Engine setting: `EngineSettings::show_agent_cursors` (default `true`,
  `serde(default)` so existing settings load).
- The editor is expected to write `.aura_rafi/agent_cursors.json` with
  `{ "enabled": settings.show_agent_cursors }` (or reflect it in
  `feed.enabled`) so general settings can hide/show the overlay live.
- Attach status detection lives in `crates/raf_editor/src/attach_status.rs`:
  `cursor_overlay_status(project_path)`, `AttachStatus::cursor_overlay()`,
  `cursor_overlay_json(project_path)`, and
  `current_cursor_overlay_json()` return `{"detected": bool, "pid": ...}`.
  The status response owner can attach it under `"cursor_overlay"`.
- Needed UI/locale wiring: a general settings toggle bound to
  `settings.show_agent_cursors` (toggle key adapter plus settings surface row),
  agent-surface toggle near `allow_external_agents`, and locale keys for the
  label/description in both English and Spanish.

## Limitations

- Actual layered-window rendering is Windows-only; other platforms use the
  hidden polling stub.
- The overlay attaches to the editor's main client window while that editor
  process owns the foreground window; floating editor windows or minimized
  editors hide the overlay until the main window returns.
- Labels use a built-in 5x7 bitmap font; non-ASCII characters map common Latin
  accents to base glyphs and other symbols to `?`.
- The overlay reads files on disk at 10 Hz, so event visibility can lag the
  editor by up to one poll interval plus frame pacing.
- No editor, scene, runtime, or input state is accessed or mutated by this
  process.
