# RafMind

RafMind is the data-driven agent foundation for AuraRafi. It provides:

- A scene component (`MindComponent`) that attaches one agent profile to a node.
- Versioned RON/JSON asset documents: `.rafmind` profiles and `.rafaction` action libraries.
- A standalone runtime (`raf_runtime::mind::MindRuntime`) that simulates perception, appraisal, continuous emotions, utility-based action selection, generic step execution, and mind events.

The system is generic. Emotional channels are arbitrary named data and can coexist simultaneously; no fixed emotion enum or character-specific behavior is built in. All actions, weights, thresholds, cooldowns, and steps are authored in asset documents.

## Data model (`raf_core::mind`)

### Scene component

```rust
pub struct MindComponent {
    pub profile: String, // normalized project-relative .rafmind reference
}
```

`SceneNode::mind: Option<MindComponent>` is serialized with `#[serde(default, skip_serializing_if = "Option::is_none")]`.

### Profile (`.rafmind`)

```rust
MindProfileDocument {
    format_version: u32,          // 1
    asset: MindProfile,
    metadata: MindDocumentMetadata, // optional in RON/JSON; missing fields use defaults
}

MindProfile {
    name: String,
    focus_tag: String,             // scene tag to perceive
    vision_distance: f32,
    vision_fov_degrees: f32,       // 0..=360
    scan_hz: f32,                  // > 0
    hearing_radius: f32,
    social_radius: f32,
    social_susceptibility: f32,    // 0..=1
    move_speed: f32,
    turn_speed_degrees: f32,
    emotions: Vec<EmotionChannelProfile>,
    appraisal: Vec<AppraisalRule>,
    actions: Vec<String>,          // .rafaction references below assets/
}

EmotionChannelProfile {
    name: String,                  // arbitrary data, for example fear or curiosity
    baseline: f32,
    min: f32,
    max: f32,
    decay_per_second: f32,
    weight: f32,                   // subjective salience, default 1.0, range 0..=8
}

AppraisalRule {
    stimulus: String,              // matched case-insensitively
    channel: String,               // must name a profile emotion channel
    gain: f32,
    decay_seconds: f32,            // extra decay window; zero uses channel decay only
}
```

All channels exist simultaneously in a map keyed by channel name. Decay moves each channel linearly back toward its baseline without overshooting. Appraisal adds `gain * strength`, clamped to `[min, max]`, and optionally raises the channel decay rate for `decay_seconds`.

`weight` is authored per channel and acts as subjective salience in action selection: each channel contributes `action_weight * (emotion_value * channel_weight)`. Missing `weight` fields in older documents deserialize to `1.0`, preserving existing utilities. Values must be finite and inside `0..=8`.

### Actions (`.rafaction`)

```rust
MindActionsDocument {
    format_version: u32,           // 1
    actions: Vec<MindAction>,
}

MindAction {
    name: String,
    base_utility: f32,
    cooldown_seconds: f32,
    weights: BTreeMap<String, f32>, // per emotion channel
    min_utility: f32,
    steps: Vec<MindStep>,
    interruptible: bool,
}

MindStep {
    kind: MindStepKind,
}
```

`MindStepKind` variants use snake_case in RON:

```ron
(kind: face_focus)
(kind: move_to_focus(speed_scale: 1.0, arrival_distance: 1.6, timeout_seconds: 4.0))
(kind: move_to_point(position: [3.0, 0.0, -3.0], speed_scale: 1.0, arrival_distance: 0.6, timeout_seconds: 4.0))
(kind: face_point(position: [3.0, 0.0, -3.0]))
(kind: wait(seconds: 0.5))
(kind: interact_target)
(kind: look_at_focus)
(kind: emit_event(name: "mind.observe", payload: "observed"))
(kind: follow_focus(speed_scale: 1.1, follow_distance: 2.5, timeout_seconds: 3.0))
(kind: wander(radius: 4.0, speed_scale: 0.6, arrival_distance: 0.4, timeout_seconds: 6.0))
(kind: investigate_stimulus(speed_scale: 0.9, arrival_distance: 0.6, timeout_seconds: 4.0, fallback_radius: 5.0))
(kind: flee_stimulus(distance: 7.0, speed_scale: 1.5, arrival_distance: 0.8, timeout_seconds: 4.5, fallback_radius: 7.0))
(kind: stop)
```

Optional numeric fields on variants use defaults when omitted. `Wander` defaults to `radius = 3.0`, `speed_scale = 1.0`, `arrival_distance = 0.25`, and `timeout_seconds = 0.0` (no timeout). `InvestigateStimulus` and `FleeStimulus` default `fallback_radius = 4.0`; `FleeStimulus` defaults `distance = 6.0`. Radii and flee distance must be finite and inside `0..=64`. JSON documents use externally tagged objects with the same snake_case variant names.

### Commands and events

```rust
pub enum MindCommand {
    EmitStimulus { kind: String, strength: f32, position: [f32; 3], source: Option<Uuid>, radius: f32 },
    ForceAction { actor: Uuid, action: String },
    ClearStimuli { actor: Uuid },
}

pub struct MindEvent {
    pub name: String,
    pub payload: String,
}
```

`EmitStimulus` queues a stimulus for active agents in range at command time. A `radius` of `0.0` means no explicit delivery radius: delivery uses each agent's `profile.hearing_radius`. A positive radius caps delivery, and sound/alarm stimuli are always capped by `hearing_radius`. `ClearStimuli` clears the pending inbox of one agent. `ForceAction` starts a named action immediately, bypassing utility, minimum utility, and cooldown; the forced action is protected from utility interruption until it finishes, stops, or fails.

## Asset loader (`raf_assets::mind_asset`)

- `normalize_mind_reference(reference)` normalizes a path relative to `<project>/assets`, strips one `assets/` or `./` prefix, rejects traversal, absolute paths, drive letters, URI schemes, control characters, duplicate `assets/` prefixes, and references above 512 bytes.
- `normalize_profile_reference` and `normalize_actions_reference` additionally enforce `.rafmind` and `.rafaction`.
- `load_profile(project_root, reference) -> Result<(String, MindProfile), String>` returns the normalized reference and validated profile. Action references inside the profile are normalized relative to assets.
- `load_actions(project_root, reference) -> Result<(String, Vec<MindAction>), String>` returns the normalized reference and validated actions.
- `list_mind_profiles` and `list_mind_actions` perform bounded, sorted scans under assets.
- RON and JSON are detected from the first non-whitespace byte (`(` or `{`).
- Files are resolved with `asset_paths::resolve_confined`, canonicalized under the assets root, and read with a hard 512 KiB cap.

## Runtime (`raf_runtime::mind::MindRuntime`)

```rust
MindRuntime::prepare(scene: &SceneGraph, project_root: &Path) -> (Self, Vec<String>)
MindRuntime::apply_command(&mut self, cmd: MindCommand, scene: &mut SceneGraph) -> Result<(), String>
MindRuntime::tick(&mut self, dt: f32, scene: &mut SceneGraph) -> Vec<MindEvent>
MindRuntime::snapshot(&self, scene: &SceneGraph) -> serde_json::Value
MindRuntime::state(&self, entity: Uuid) -> Option<MindAgentView>
MindRuntime::has_active(&self) -> bool
```

`prepare` iterates scene nodes with `MindComponent`. Profiles and action libraries are cached by normalized reference during preparation, so multiple agents sharing a profile do not reload the twin files. A missing or invalid profile produces a warning and leaves the agent inert: it remains addressable by `state` and `snapshot`, but is skipped by simulation. A missing action library produces a warning and skips that library without panicking; an agent with no valid actions simply stays idle.

### Tick order

For each active agent in deterministic scene order:

1. Decrement action cooldowns and the social propagation cooldown.
2. Decay continuous emotions toward baselines.
3. Decrement the per-agent scan timer. When it fires (initial scan on the first tick, then every `1 / scan_hz` seconds), scan visual focus.
4. Process queued stimuli: apply matching appraisal rules and schedule at most one social propagation for non-propagated sound/alarm stimuli.
5. Select, interrupt, or continue an action:
   - `utility = base_utility + sum(action_weight[channel] * (emotion[channel] * channel_weight[channel]))`.
   - Action weights on channels absent from the profile contribute zero; a channel without an explicit weight uses `1.0`.
   - Eligible when the action's cooldown is zero and `utility >= min_utility`.
   - An active interruptible, non-forced action is replaced when another eligible action has strictly higher utility by more than a tiny margin.
   - The highest utility wins; ties keep the first action in library order.
6. Execute steps, carrying unused tick time into following instantaneous or shorter steps (bounded by a per-tick iteration cap).
7. After all agents tick, socially propagated stimuli are delivered to recipients' inboxes for processing on the next tick.

### Perception

Visual perception is intentionally lightweight and deterministic:

- Candidate entities are nodes with a tag exactly equal to `profile.focus_tag`, excluding the agent itself and unnamed nodes.
- The nearest visible candidate inside `vision_distance` and the horizontal field of view `vision_fov_degrees` becomes the focus. The forward axis follows the shared scene transform convention: yaw 0 looks toward -Z.
- Line of sight is checked against the world-space AABB of every other node with a non-trigger collider (the agent and candidate nodes themselves are ignored). A scene with no such colliders keeps the purely position/tag/FOV behavior. Lighting visibility and physics raycasts are still not used.
- When focus changes from none or a different entity, a `visual` appraisal stimulus is applied to the agent with a proximity strength derived from the distance inside `vision_distance`. A focus that becomes occluded is cleared on the next refresh.

### Actions and generic execution

- Movement and facing mutate the agent node directly via `scene.get_mut`: `position` is updated in scene units, `rotation.y` in degrees, and `rotation.x` for full look-at.
- `MoveToFocus`, `MoveToPoint`, and `FollowFocus` use `profile.move_speed * speed_scale` and rotate yaw toward the target at `profile.turn_speed_degrees`. Zero speed completes immediately unless a timeout is authored for following/moving.
- `FaceFocus` and `FacePoint` turn yaw only until aligned within one degree. `LookAtFocus` turns pitch and yaw toward the focus.
- `Wait` advances step time and completes when the duration elapses.
- `InteractTarget` applies generic variable changes to the current focus node when it exists:
  - `interactable` Boolean `false` blocks the interaction.
  - `toggle` and `activated` Boolean values flip (Number 0/1 values also toggle).
  - `interaction_count` Number increments by one.
  - `last_action` Text receives the executing action name.
  - `last_actor` Entity receives the agent UUID.
  Variables that do not exist on the focus are not created.
- `Wander` picks a deterministic target inside `radius` around the agent's position at step start. The pick hashes the entity UUID, action name, step index, and a per-agent monotonic counter, uses a horizontal offset with the agent's current Y, and needs no focus or physics query. The target is stored on the active action until the step completes on arrival or timeout, and cleared on step or action changes. Movement uses the same speed, yaw turning, and `MoveToPoint` mechanics.
- `InvestigateStimulus` moves toward the last remembered sound/alarm position; `FleeStimulus` moves directly away from the last remembered threat (alarm, sound, threat, danger, damage, attack, hit or hurt) position, bounded by `distance`. Without a remembered stimulus both use the same deterministic per-agent target within `fallback_radius`.
- Focus-dependent steps (`MoveToFocus`, `FaceFocus`, `LookAtFocus`, `FollowFocus`, `InteractTarget`) cancel the active action when the focus is missing or invalid, so follow-up steps such as `EmitEvent` do not run without a valid recipient.
- `EmitEvent` returns a `MindEvent { name, payload }` from `tick`.
- `Stop` ends the active action immediately and applies its cooldown.
- Completing or interrupting an action stores its `cooldown_seconds` under its action name. An action with zero steps completes immediately.

### Social propagation

When an active agent processes a non-propagated stimulus whose kind is `sound` or `alarm` (case-insensitive) and its social cooldown is zero:

- The propagated radius is `profile.social_radius * profile.social_susceptibility`.
- The propagated strength is `stimulus.strength * profile.social_susceptibility`.
- The propagated stimulus originates at the receiver's node position, excludes the original source entity and the propagating agent, and only reaches recipients within both the propagated radius and their own `hearing_radius`.
- Recipients receive a stimulus marked as propagated. Propagated stimuli do not propagate again, and each propagating agent has a one-second cooldown.

### Snapshot and state

`MindAgentView` is public, cloneable, and serializable for script hosts:

```rust
pub struct MindAgentView {
    pub uuid: Uuid,
    pub profile: String,
    pub profile_name: String,
    pub inert: bool,
    pub emotions: BTreeMap<String, f32>,
    pub weights: BTreeMap<String, f32>, // serde default for older snapshots
    pub action: Option<String>,
    pub step_index: usize,
    pub focus: Option<Uuid>,
    pub cooldown: f32,
    pub cooldowns: BTreeMap<String, f32>,
    pub warning: Option<String>,
}
```

`state(entity)` returns the view for one UUID. `snapshot(scene)` returns a JSON array of the same fields plus `node`, `name`, `position`, and `rotation_y` when the node exists. `cooldown` reports the remaining cooldown of the active action's name when present, or the largest remaining idle cooldown otherwise.

## Starter templates

- `assets/foundations/mind/citizen.rafmind`: generic profile with `fear` (weight 1.6), `stress` (1.15), `trust` (0.7), `curiosity` (1.25), `wonder` (1.45), and `unease` (0.85) channels; visual appraisal raises curiosity, wonder, and trust; sound raises stress and unease; alarm raises fear and unease; `focus_tag = "player"`, `vision_distance = 16`, `vision_fov_degrees = 140`.
- `assets/foundations/mind/basic.rafaction`: generic actions `wander_ambient`, `ponder_existential`, `nervous_fidget`, `observe`, `approach_focus`, `greet_focus`, `flee_point`, `investigate_noise`, and `follow_focus`. Ambient actions use `Wander` and cooldown-tuned weights so the NPC keeps moving and emoting without any visual focus; focused actions take over when the player tag enters view.

### Starter NPC behavior and events

Game Starter's `ai_npc` toggle spawns `Mind_NPC` at `(2.0, 1.02, 2.0)`, facing the spawn origin using the shared yaw convention (yaw 0 looks toward -Z), tagged `npc`, with `MindComponent` profile `foundations/mind/citizen.rafmind`. The first Apply copies `citizen.rafmind` and `basic.rafaction` into `assets/foundations/mind/` when missing and never overwrites existing project files.

The bundled actions emit generic data-driven cues through `EmitEvent` for games and scripts:

- `mind.thought` with payloads such as `wandering` or `pondering_existence`.
- `mind.fidget` with `restless_shift` for nervous states.
- `mind.greet` with `greeted` after approaching and interacting with the focus.
- `mind.observe`, `mind.investigate`, and `mind.alert` for the remaining authored actions.

Because ambient actions need no focus, the NPC stays alive when the starter `player` option is disabled. AuraRafi's runtime forwards emitted `MindEvent` values to scripts as named events with string payloads.

## Wiring

The modules are registered in `crates/raf_core/src/lib.rs` (`pub mod mind;`), `crates/raf_assets/src/lib.rs` (`pub mod mind_asset;`), and `crates/raf_runtime/src/lib.rs` (`pub mod mind;`).

The native game runtime prepares `MindRuntime` when playback starts, applies queued script `MindCommand` values, ticks agents on the fixed simulation step, syncs per-agent `mind.*` variables for scripts, and forwards emitted `MindEvent` values to scripts as events carrying a string payload. A standalone host can use the same sequence directly: `prepare`, `apply_command`, fixed-step `tick`, and `state`/`snapshot` for diagnostics.
