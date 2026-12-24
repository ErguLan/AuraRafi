# Agent Concurrency Contract

AuraRafi supports several authoring agents working against one live project through the attached editor endpoint. This document describes the coordination model, command workflows, CLI and MCP surfaces, and current limitations.

## Architecture

- The editor owns one authoritative document. Scene and document mutations still execute on the editor UI thread through the normal command gateway, revision ledger and undo history.
- The attach listener thread owns a `CollabHub` collaboration coordinator. Collaboration control commands (`agent.*`, `lease.*`, `journal.tail`, `collab.status`) answer directly from that listener thread without occupying the UI command queue.
- The coordinator keeps editor-process memory only: agent presence with a TTL, resource leases with a TTL, per-resource comparison stamps, an in-memory journal ring buffer, transaction/undo ownership, and overlay state. It owns no scene or renderer state.
- Non-control mutations submitted with an `agent_id` are checked before they enter the UI queue. Dry-run requests bypass lease checks. A successful mutation updates per-resource stamps, records a journal entry, and appends `data.collab` to the response:

```json
{
  "agent_id": "builder-a",
  "lane": "scene",
  "resources": ["scene:Main:*"],
  "stamps": [{"resource": "scene:Main:*", "stamp": 7}],
  "journal_seq": 12
}
```

- Agents are editor-process memory with a TTL of about 120 seconds. Leases default to 60 seconds (minimum 1000 ms, maximum 3600000 ms). Agents should heartbeat and renew leases while active.

## Resource Naming And Matching

Resources are plain strings with a namespace prefix:

| Resource | Meaning |
| :--- | :--- |
| `scene:<session>:*` | Scene/game/lighting/world/prefab/behavior/terrain work in a session; the session defaults to the active session or `*`. |
| `ui:<session>:<doc>` | One RafUI document in a session. |
| `script:<file>` | One script path such as `scripts/player.rhai`. |
| `asset:<path>` | One asset path or asset directory such as `assets/textures`. |
| `project:settings` | Whitelisted project settings (`project.settings.set`/`reset`). |
| `project:documents` | Project/session document registry changes. |
| `session:<id-or-name-or-*>` | One session identity or session document. |

Commands without explicit `request.resources` get resources inferred server-side from the command name and params (for example `game.add` -> `scene:<session>:*`, `ui.document.apply` -> `ui:<session>:<doc>`, `script.write` -> `script:<file>`, `asset.*` -> `asset:<path>`, `game.batch` -> union of its operations). Explicit `--resource`/`resources` claims provide granular leases.

Matching rules:

- Exact: `ui:Main:menu.ui.ron` covers `ui:Main:menu.ui.ron`.
- Trailing wildcard: `scene:Main:*` covers any resource starting with `scene:Main:`.
- Path/prefix boundary: `asset:assets/textures` covers `asset:assets/textures/oak.png` and `asset:assets/textures` but not `asset:assets/textures2/oak.png`. Prefix boundaries are `/`, `.`, `:`, `>`, `-` and `_`.
- Overlap is symmetric (`resource_covers(a, b) || resource_covers(b, a)`) and determines lease conflicts. Two write leases conflict when overlap occurs; read leases coexist with read leases and conflict with write leases.
- A command is allowed when at least one active write lease held by that agent covers every required resource. Expected-resource stamps use the exact resource string from the `stamps` array.

## Command Workflows

The golden path is: register identity -> acquire write lease(s) -> preview with `dry_run` -> apply with `expected_resources` CAS stamps from the last success `data.collab` -> release leases -> audit with `journal.tail`.

1. Register and heartbeat:

```bash
raf agent register --id builder-a --name "Builder A" --role builder --harness cli --lane scene --project D:/Projects/Demo
raf --agent builder-a agent heartbeat --project D:/Projects/Demo
```

2. Acquire write leases (dry-run requests do not need leases):

```bash
raf --agent builder-a lease acquire 'scene:Main:*' --mode write --ttl-ms 60000 --reason "shelf wall" --project D:/Projects/Demo
raf --agent builder-a lease acquire 'ui:Main:menu.ui.ron' --mode write --ttl-ms 60000 --project D:/Projects/Demo
```

The response includes `token`, `lease`, `resource` and `expires_at_ms`. Renew with `raf lease renew <token|resource>` and release with `raf lease release <token|resource>` or `--all`.

3. Preview without a lease:

```bash
raf --agent builder-a attach command game.add --params '{"primitive":"cube","name":"ShelfPreview"}' --dry-run --project D:/Projects/Demo
```

4. Apply with per-resource CAS stamps from the last success `data.collab.stamps`:

```bash
raf --agent builder-a --resource 'scene:Main:*' --expect-resource 'scene:Main:*=7' attach command game.add --params '{"primitive":"cube","name":"Shelf"}' --confirm --project D:/Projects/Demo
```

5. Release leases and audit:

```bash
raf --agent builder-a lease release --all --project D:/Projects/Demo
raf journal tail --since 0 --limit 40 --project D:/Projects/Demo
```

### Conflict Responses

Collaboration rejections return `ok: false` with a machine error code in `data.error`, a retryable flag and diagnostic fields:

```json
{
  "ok": false,
  "title": "Write lease required",
  "data": {
    "error": "lease_required",
    "retryable": true,
    "agent": "builder-b",
    "missing": ["scene:Main:*"],
    "holders": [{"holder": "builder-a", "resource": "scene:Main:*", "mode": "write"}],
    "hint": "Acquire a write lease first: raf lease acquire 'scene:Main:*' --agent builder-b --ttl-ms 60000",
    "message": "Agent 'builder-b' has no active write lease covering: scene:Main:*"
  }
}
```

Error codes:

- `lease_required`: the agent has no active write lease covering a required resource; `data.missing` lists resources and `data.holders` lists conflicting holders.
- `lease_conflict` / `resource_conflict`: lease acquisition overlap or stale `expected_resources` stamp; both are retryable. `resource_conflict` includes `mismatches` with expected/current stamps and holders.
- `undo_forbidden`: a `transaction.undo` or token targets a transaction owned by another agent; `data.owner` identifies the owner.
- `agent_required`: a control or gated request omitted agent identity; pass `--agent`/`RAF_AGENT_ID` or register.
- `lease_not_found` / `lease_forbidden` / `undo_unavailable` cover missing or unowned leases and missing agent undo history. `unsupported_control` is returned by the hub for `agent.undo`; the attached editor bridge resolves it to `transaction.undo` using the agent's latest undoable transaction.

All responses also include `data.message` and `data.retryable` when produced by the collaboration coordinator.

## Multi-Agent Golden Path

Use one lease per disjoint resource. For example, three agents can work in parallel:

- `builder-a` owns `scene:Main:*` (scene entities).
- `builder-b` owns `ui:Main:menu.ui.ron` (interface document).
- `builder-c` owns `asset:assets/textures` and `script:scripts/player.rhai` (assets/scripts).

```bash
# Agent A: scene work
raf agent register --id builder-a --name "Builder A" --role builder --lane scene --project D:/Projects/Demo
raf --agent builder-a --lane scene lease acquire 'scene:Main:*' --ttl-ms 120000 --project D:/Projects/Demo
raf --agent builder-a attach scene update --params '{"target":"Shelf","position":[0,1,0]}' --dry-run --project D:/Projects/Demo
# copy stamps from the last success data.collab, then apply with --expect-resource
raf --agent builder-a --lane scene --resource 'scene:Main:*' --expect-resource 'scene:Main:*=7' attach scene update --params '{"target":"Shelf","position":[0,1,0]}' --confirm --project D:/Projects/Demo
raf --agent builder-a lease renew 'scene:Main:*' --ttl-ms 120000 --project D:/Projects/Demo

# Agent B: UI work (disjoint resource, lease acquired while A holds scene)
raf agent register --id builder-b --name "Builder B" --role builder --lane ui --project D:/Projects/Demo
raf --agent builder-b --lane ui lease acquire 'ui:Main:menu.ui.ron' --ttl-ms 120000 --project D:/Projects/Demo
raf --agent builder-b --resource 'ui:Main:menu.ui.ron' attach command ui.document.apply --params @menu.json --confirm --project D:/Projects/Demo

# Agent C: assets and scripts
raf agent register --id builder-c --name "Builder C" --role builder --lane media --project D:/Projects/Demo
raf --agent builder-c lease acquire 'asset:assets/textures' --mode write --ttl-ms 120000 --project D:/Projects/Demo
raf --agent builder-c lease acquire 'script:scripts/player.rhai' --mode write --ttl-ms 120000 --project D:/Projects/Demo
raf --agent builder-c batch plan.json --dry-run --project D:/Projects/Demo
# after previewing and acquiring any additional resource leases the plan needs:
raf --agent builder-c batch plan.json --confirm --project D:/Projects/Demo

# Audit and release
raf collab status --project D:/Projects/Demo
raf journal tail --since 0 --limit 100 --filter-agent builder-b --project D:/Projects/Demo
raf --agent builder-a lease release --all --project D:/Projects/Demo
raf --agent builder-b lease release --all --project D:/Projects/Demo
raf --agent builder-c lease release --all --project D:/Projects/Demo
```

If `builder-b` tries to mutate `scene:Main:*` while `builder-a` holds it, the editor returns `lease_required` (or `lease_conflict` if acquiring an overlapping lease) with `retryable: true` and holder details. If `builder-a` holds `scene:Main:*` and `builder-b` holds `scene:Main:/Shelf`, the overlap is treated as a conflict because the wildcard lease overlaps the granular one.

## CLI Reference

New commands can be invoked directly (`raf agent ...`) or through `raf attach` (`raf attach agent ...`). All live commands require a running attached editor; otherwise they fail with an error stating that the command requires a live attached editor. Legacy commands without `--agent`/`RAF_AGENT_ID` remain ungated.

Global collaboration flags:

- `--agent <id>` or environment `RAF_AGENT_ID`: agent identity context applied to attached requests.
- `--lane <name>` or environment `RAF_AGENT_LANE`: lane label.
- `--name` / `--role`: optional registration metadata.
- `--resource <resource>` (repeatable): explicit resource claims; also used for granular leases.
- `--expect-resource <resource@stamp|resource=stamp>` (repeatable): per-resource CAS expectations, parsed as unsigned 64-bit stamps.
- `--project PATH`: select the live project descriptor explicitly; otherwise a single live editor is auto-selected.

### Agents

```bash
raf agent register [--id ID] [--name NAME] [--role ROLE] [--harness NAME] [--lane LANE] [--project PATH]
raf agent status [--all] [--project PATH]
raf agent heartbeat [--agent ID] [--project PATH]
raf agent history [--agent ID] [--target ID] [--limit N] [--project PATH]
raf agent undo [--agent ID] [--project PATH]
raf agent cursors [enable|disable|status] [--project PATH]
```

`agent.register` sends `harness=cli` by default; explicit `--id`/`--agent` is forwarded as the desired agent id, otherwise the server generates one. `history --target ID` queries another agent via `params.agent_id`; otherwise the caller's own identity is used. `agent undo` asks the editor to resolve the agent's own last undoable transaction; it requires an active write lease over that transaction's resources. `agent.cursors enable|disable` sets `params.enabled`; `status` omits it.

### Leases

```bash
raf lease acquire <resource> [--mode write|read] [--ttl-ms N] [--reason TEXT] [--lane L] [--agent ID] [--project PATH]
raf lease renew <token|resource> [--ttl-ms N] [--agent ID] [--project PATH]
raf lease release <token|resource> [--agent ID] [--project PATH]
raf lease release --all [--agent ID] [--project PATH]
raf lease list [--agent ID] [--project PATH]
```

Tokens start with `lease-`; renew/release treat that positional as a token and any other value as a resource. `collab.status` and `agent.status` show all active leases regardless of holder filter.

### Journal, Watch And Status

```bash
raf journal tail [--since N] [--limit N] [--agent ID] [--filter-agent ID] [--project PATH]
raf collab status [--project PATH]
raf watch [--since N] [--interval-ms 300] [--count N] [--seconds N] [--filter-agent ID] [--project PATH]
```

`journal tail` sends the filter only from `--filter-agent` (`params.agent`); `--agent` remains the actor context. `watch` keeps one attached connection, polls `journal.tail` with increasing `since`, and prints one JSON journal entry per line (JSONL) flushed immediately to stdout. Without `--since`, it initializes from the current journal `latest_seq` so only new events print. It stops after `--count` entries or `--seconds` (default 30; `--seconds 0` runs until interrupted). The transport reconnects automatically for read-only polls after an editor restart.

### Batch Plans

```bash
raf batch plan.json --confirm [--expected-revision N] [--idempotency-key KEY] [--resource RESOURCE ...] [--expect-resource RESOURCE@STAMP ...] [--project PATH]
raf batch @plan.json --dry-run --project PATH
raf batch - --dry-run < plan.json
```

Plan format:

```json
{
  "operations": [
    {"name": "game.add", "params": {"primitive": "cube", "name": "Crate"}},
    {"name": "game.update", "params": {"target": "Crate", "position": [0, 1, 0]}}
  ],
  "resources": ["scene:Main:*"],
  "expected_revision": 12,
  "dry_run": false
}
```

The plan must be an object with 1..512 operations, each having a non-empty string `name` and object `params`. Unknown plan keys or operation keys are rejected instead of dropped. `--expected-revision` overrides `plan.expected_revision`; `--dry-run` or `plan.dry_run` enables preview. Actual apply requires `--confirm`. `plan.resources` and repeatable `--resource` flags merge into the request resources; `--expect-resource` stamps fill `expected_resources`.

### Validation

```bash
raf validate [--scripts] [--assets] [--all] [--project PATH] [--json]
```

Defaults to all sections. The command is read-only and runs `project.health`, then for scripts enumerates up to 500 `.rhai` files under `assets/scripts` sorted deterministically and validates each with `script.validate` using the asset-relative path (`scripts/...`). It aggregates `{checked, ready, failed:[{file, status, error}], missing_assets, missing_scripts}` plus asset catalog summary from `assets.catalog` with an empty query. It exits non-zero with `ok: false` when any script is not ready, the health check fails, or missing asset/script references exist. `--json` prints the full result object; human mode lists failures. No files are written.

### Capture And Runtime

```bash
raf capture runtime [--label L] [--frames N] [--width W] [--height H] [--fixed-hz H] [--input FILE|JSON] [--out DIR] [--project PATH]
raf capture viewport [--preset contact_sheet|top_down_map] [--project PATH]
raf runtime state [--project PATH]
raf runtime play|pause|resume|step|stop --confirm [--params JSON|@FILE|-] [--project PATH]
```

`capture runtime` maps flags to `runtime.capture` params (`label`, `frames`, `width`, `height`, `fixed_hz`, `input`, `out`). `--input @file` strips `@` and sends the project-relative tape path; inline JSON is parsed into `input`. Capture/state are read-only. Runtime controls require `--confirm`; optional `--params` JSON passes command parameters through. Human output prints explicit evidence lines for `output_dir`, `report_path`, frames and artifacts in addition to the JSON data; `--json` returns the full response.

### Concurrency Doctor

```bash
raf doctor --concurrency [--project PATH] [--json]
```

With a live attached editor this runs read-only probes over one connection: `collab.status`, `lease.list`, `journal.tail` with `limit: 1`, and `agent.status`, returning a structured object with `checks`, `collab`, `leases`, `journal`, `agents` and a `concurrency` summary. Human mode prints concise check lines. Without an attached editor it returns a structured unsupported error (`error: concurrency_unsupported`, `attached: false`) and exits non-zero. `raf doctor` without `--concurrency` preserves the existing headless doctor behavior.

## MCP Surface

Environment fallbacks: `RAF_AGENT_ID`, `RAF_AGENT_LANE`, `RAF_AGENT_NAME`, `RAF_AGENT_ROLE`. MCP registration reports `harness: "mcp"`. Tool arguments `agent_id`, `lane`, `resources` and `expected_resources` are accepted on `raf_command` and every mutation tool that uses the shared control schema, stripped from command params via `strip_mcp_controls`, and applied to the request (one tool call overrides the environment context for that request).

Dedicated attached-only tools:

- `raf_collab_status` -> `collab.status`
- `raf_agent_register` -> `agent.register`
- `raf_agent_status` -> `agent.status`
- `raf_agent_heartbeat` -> `agent.heartbeat`
- `raf_agent_history` -> `agent.history`
- `raf_agent_undo` -> `agent.undo`
- `raf_agent_cursors` -> `agent.cursors`
- `raf_lease_acquire` -> `lease.acquire`
- `raf_lease_renew` -> `lease.renew`
- `raf_lease_release` -> `lease.release`
- `raf_lease_list` -> `lease.list`
- `raf_journal_tail` -> `journal.tail`
- `raf_batch` -> `game.batch`

`raf_batch` accepts inline `{operations, resources?, expected_resources?, expected_revision?, dry_run?, confirm?}`. Preview with `dry_run=true` needs no confirmation; actual apply requires `confirm=true`. Existing MCP mode guards still apply: `inspect` blocks mutations and `plan` blocks applying commands that are not plan compilers; collaboration control tools are not scene mutations. Tool responses keep the existing `content`/`structuredContent` shape and set `isError` when the command response is not `ok`.

Server instructions expose the golden path: register identity -> acquire write lease -> preview with `dry_run` -> apply with `expected_resources` stamps from `data.collab` -> release lease -> audit with `journal.tail`.

## Cursor Feed Files

The editor publishes collaboration data under `.aura_rafi/`:

- `.aura_rafi/agent_cursor_feed.json`: version-1 presence feed with active agents, recent journal events, overlay detection and `enabled` state.
- `.aura_rafi/agent_cursors.json`: persisted overlay override written by `agent.cursors` (`{ "enabled": bool }`).
- `.aura_rafi/collab_journal.json`: journal snapshot (`latest_seq`, `entry_count`, entries).
- `.aura_rafi/cursor_overlay.json`: heartbeat/state file written by the optional cursor overlay process (detected when fresh within 10 seconds). The overlay itself is delivered separately from this CLI/MCP lane.

## Limitations

- Commands without explicit granular resource claims use inferred resources, often a scene wildcard (`scene:<session>:*`); two agents editing different scene subtrees still need explicit `--resource` claims or `scene:<session>:/Path` leases to avoid overlap conflicts.
- Agents, leases, stamps and journal live in editor-process memory with TTL expiry and bounded capacity; they are not persisted across editor restarts and do not set up cluster/distributed coordination.
- Legacy agentless calls remain ungated for backward compatibility and record no collaboration ownership or stamps.
- Cancelling an in-flight UI command is not implemented; a submitted mutation completes or times out through the normal command budget.
- `agent.undo` works for scene-diff transactions that have a recorded undo token; asset/file-only changes or commands without an undo token have nothing to resolve and return `undo_unavailable`. Another agent's token is rejected with `undo_forbidden`.
- Lease TTLs renew only on explicit `lease.renew` or reacquiring the same resource; agent activity refreshes the agent TTL but does not renew leases. Expired leases are purged lazily when touched.
- The cursor overlay consumes feed files in another process and is not required for concurrency control.
