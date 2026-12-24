# RAFMOTION

RafMotion is AuraRafi's two-layer motion model. The procedural layer drives
bodies from `.rafbody` profiles (IK reach, look-at, avoidance and socket grips).
The timeline and UI layer drives entities and RafUI nodes from `.rafmotion`
clips, entity/UI tweens and shared UI curve/keyframe primitives.

## Layers and priority

`MotionRuntime::tick` applies motion in this order:

1. Timelines: advance each clip, emit crossing events and sample tracks.
2. Entity tweens: advance `MotionCommand::Tween` values on scene entities.
3. UI tweens and timeline UI tracks: sample through `raf_ui::motion`
   keyframes and queue property changes.
4. Apply queued UI changes in batches through `UiGameRuntime::edit`.
5. Procedural layer: look/avoid, IK reach and grips, last.

Because the procedural layer runs last, procedural IK, look-at, avoidance and
grips take priority over timeline-driven transform changes on the same nodes.

## Core data model (`raf_core::motion`)

### Timeline

- `MotionClipDocument { format_version: u32, clip: MotionClip }`
- `MotionClip { name, duration, looping, tracks, events }`
- `MotionTarget`:
  - `Entity { uuid }`
  - `Ui { instance, node }`
- `MotionTrack { target, property, keys, easing }`
- `MotionKey { time: f32, value: [f32; 4] }`
- `MotionEvent { time, name, payload }`
- `MotionEasing`: `Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `Step`,
  `CubicBezier { x1, y1, x2, y2 }`, `Spring { stiffness, damping, mass }`

Validation enforced by `MotionClipDocument::validate`, `MotionClip::validate`,
`MotionTrack::validate` and `MotionEasing::validate`:

- Clip name is 1..=128 bytes; duration is finite and in `(0, 3600]`.
- At most 256 tracks and 8192 keys across tracks; at most 1024 events.
- Track keys are non-empty, finite, non-negative, inside the clip duration and
  strictly increasing in time. Values are finite.
- Track property must be supported by its target:
  - Entity: `position`, `rotation`, `scale`, `color`.
  - UI: `opacity`, `offset_x`, `offset_y`, `visible`.
- Bezier easing values are finite and `x1`/`x2` are in `[0, 1]`.
- Spring `stiffness`, `damping` and `mass` are finite and positive.
- Event names are 1..=128 bytes, payloads are at most 4096 bytes and event
  times are finite and inside the clip duration.

Pure sampling helpers:

- `sample_easing(easing: MotionEasing, t01: f32) -> f32` clamps progress to
  `[0, 1]` and returns 0 at 0 and 1 at 1. Cubic bezier solves the X axis with a
  bounded bisection (30 steps). Spring uses the damped harmonic response with
  underdamped, critically damped and overdamped branches; intermediate values
  may overshoot and callers clamp range-limited properties.
- `sample_track(track: &MotionTrack, time: f32) -> [f32; 4]` holds the first or
  last value outside the key range and interpolates between adjacent keys with
  the track easing.

### Procedural body profiles

- `BodyProfileDocument { format_version: u32, body: BodyProfile }`
- `BodyProfile { name, chains, look_chain, lean_chain, sockets }`
- `BodyChain { name, joints: Vec<String>, pole: [f32; 3] }`
- `GripSocket { name: String, node: String }`

Validation limits: 64 chains, 2..=16 joints per chain, 16 look nodes, 8 lean
nodes and 64 sockets. Names are non-empty, at most 128 bytes and unique where
required; pole hints are finite. Chain joint names are ordered root to tip and
are resolved relative to the bound actor.

### Commands

`MotionCommand` (timeline/UI/global):

- `PlayAsset { path }`: load a `.rafmotion` asset, validate it and add a
  timeline playback.
- `Tween { target, property, to, duration, easing }`: tween from the current
  value to `to`. A zero duration applies immediately. Invalid property, value,
  duration or easing is rejected with a clear error.
- `Stop { target: Option<MotionTarget> }`: stop timelines that contain a track
  for `target` and tweens matching `target`; `None` stops every timeline and
  tween.

`ProceduralCommand`:

- `BindBody { actor, profile }`: load a `.rafbody` asset, resolve chains, look
  chain, lean chain and sockets under the actor, and capture base transforms.
- `Reach { actor, chain, target_entity, target, weight }`: persist an IK reach
  task for one chain. `target` is world-space and used when `target_entity` is
  absent; weight blends the current tip toward the target.
- `LookAt { actor, target_entity, target, weight }`: persist a look task.
- `Grip { actor, item, socket }`: pin an item to a named socket.
- `Release { actor, item }`: release the item at its last pose.
- `Avoid { actor, obstacle, point, radius, strength, active }`: persist an
  avoidance task. `point` is world-space when `obstacle` is absent; `active`
  toggles the task without discarding it.
- `Clear { actor }`: clear reach/look/avoid tasks, release grips and restore the
  body's bound base transforms.

Commands validate actors, target/obstacle/item entities, chains, socket names
and live nodes at apply time. Missing actors, bodies, chains, sockets, items or
out-of-budget tasks return explicit `motion.*` error messages.

## Asset loading (`raf_assets::motion_asset`)

- `normalize_motion_reference(reference) -> Result<String, String>`
- `normalize_body_reference(reference) -> Result<String, String>`
- `load_motion(project_root, reference) -> Result<(String, MotionClip), String>`
- `load_body(project_root, reference) -> Result<(String, BodyProfile), String>`

References are project-relative below `<project_root>/assets` and never include
the `assets/` prefix after normalization. `asset_paths::normalize_reference`
strips one optional `assets/` or `./` prefix, converts backslashes, and rejects
absolute paths, URI schemes, traversal, control characters and double
`assets/assets/` prefixes. Extension checks are case-insensitive.

Files resolve through `asset_paths::resolve_confined(&assets, normalized)`.
Reads are bounded to 512 KiB per document (`MAX_MOTION_DOCUMENT_BYTES`) using a
`take(limit + 1)` guard around the metadata size check. Documents are parsed
from UTF-8 RON only, version-checked (`format_version: 1`) and validated before
the clip or profile is returned.

Templates:

- `assets/foundations/motion/stick.rafbody`: left/right arm chains
  `[Shoulder, Elbow, Hand]`, look chain `[Spine, Neck, Head]`, lean chain
  `[Body, Spine]`, sockets `left_hand -> LeftHand` and `right_hand ->
  RightHand`. Node names match the Stick foundation hierarchy; no character
  names are hardcoded in code.
- `assets/foundations/motion/pulse.rafmotion`: 1 second looping clip that
  animates entity `color` and `position` plus UI `opacity` and emits
  `pulse.peak` at 0.5 seconds. Replace the demo entity UUID and UI node with
  the project's targets.

## Runtime behavior (`raf_runtime::motion`)

`MotionRuntime::prepare(scene, project_root) -> (Self, Vec<String>)` creates an
empty runtime bound to the root. No asset is loaded during preparation.

`apply_command(cmd, scene, ui)` applies `MotionCommand`.
`apply_procedural(cmd, scene)` applies `ProceduralCommand`.
`tick(dt, scene, ui) -> Vec<MotionEvent>` advances all layers.
`snapshot() -> serde_json::Value` reports timelines, entity/UI tweens, bound
bodies, tasks, grips and applied flags. `has_active() -> bool` is true while
any timeline, tween, reach task, look task, active avoid task or grip exists.

Runtime budgets: 16 active timelines, 128 active entity/UI tweens, 64 bound
bodies, 32 reach tasks per body and 16 grips per body.

### Entity properties

- `position`: local position `[x, y, z]` in meters.
- `rotation`: local Euler rotation `[pitch, yaw, roll]` in degrees (YXZ order,
  matching `SceneNode::local_matrix`).
- `scale`: local scale `[x, y, z]`.
- `color`: simple RGBA `[r, g, b, a]` in `0..=255`; channels are rounded and
  clamped when applied.

### UI properties

UI values are read from and written to `UiGameRuntime` through the real
authoring path:

- `opacity`: writes `node.style.opacity` clamped to `[0, 1]`. Existing style
  fields are preserved by cloning the node style before the patch.
- `offset_x` / `offset_y`: write `layout.anchored.offset[0/1]` when the node
  has anchored placement, or `layout.rect.x/y` when it has an explicit rect.
  Because `UiDocumentUpdate` has no layout or opacity variants, all UI writes go
  through `UiGameRuntime::edit(instance, &[UiEdit::Patch { node, patch }])`.
  Nodes with neither anchored nor rect layout are skipped by timeline ticks and
  rejected by UI tweens on read (`motion.ui_offset_unsupported`).
- `visible`: writes `visible = value >= 0.5` (which maps to `node.hidden =
  !visible`).

UI values are sampled with `raf_ui::motion::UiKeyframeTween` (or the discrete
step driver for `MotionEasing::Step`). `EaseInOut` timeline segments are split
at their midpoint into an exact EaseIn half and EaseOut half so UI sampling
matches `raf_core::motion::sample_easing` exactly. Pending changes are batched
per node and per instance, and chunked to the 128-edit budget of
`apply_ui_edits`. Missing UI instances/nodes are skipped during ticks.

### Events

A non-looping clip fires each event once when the playhead crosses its time
(including an event at `time = 0` on the first positive tick and an event at
the clip end). Looping clips re-arm events naturally: an event fires once per
cycle crossing. Returned events are ordered by crossing time. Extremely large
ticks are bounded by per-tick emission and catch-up occurrence caps.

### Procedural details

When `BindBody` succeeds, the runtime stores base local position and rotation
for chain joints, look nodes and lean nodes. Joint lookup searches descendants
of the actor by `node.name`; the first chain joint may be any descendant, and
each following joint prefers a direct child of the previous joint before
falling back to descendant search under the actor.

- `Reach`: builds world-space joint positions, constructs
  `raf_core::scene::IkChain` and uses `solve_two_bone` with the actor-space pole
  transformed to world for 3-joint chains. Longer (or 2-joint) chains use
  `solve_fabrik_with_pole` with 24 iterations and 0.0005 tolerance, falling
  back to `solve_fabrik`. Solved joint directions are converted to local Euler
  rotations while preserving segment lengths and the root position. Weight is
  clamped to `[0, 1]`, blends the goal from the current tip toward the target,
  and a zero weight restores the chain to its bind base rotations.
- `LookAt`: measures the direction from the end of `look_chain` to the target
  in actor space, clamps yaw to +/-65 degrees and pitch to +/-35 degrees
  (scaled by weight), and splits yaw/pitch evenly over `look_chain` above each
  node's bind base rotation.
- `Avoid`: computes horizontal push away from the obstacle entity or point when
  inside `radius`. Inside the radius, `magnitude = (1 - distance / radius) *
  clamp(strength, 0, 1)`. It distributes up to +/-18 degrees of pitch/roll lean
  evenly across `lean_chain` over base rotation and adds up to 0.12 m of lateral
  displacement distributed across the lean nodes over base positions. Look and
  avoid rotations compose over the same bind base rotation, so shared nodes
  such as `Spine` keep both offsets.
- `Grip`: every tick, aligns the item's world position and world rotation to
  the socket node's world transform while preserving the item's scale. It does
  not hide or replace the item; pinning is also applied when `Grip` is issued.
- `Release`: removes the grip; the item keeps its last pinned pose.
- `Clear`: clears all tasks and grips for the actor and restores all body,
  look, lean and chain nodes to their bind base transforms. The body binding
  remains registered for future commands.

When look/avoid become inactive (cleared, weight zero, inactive avoid, or a
missing target), the runtime restores the bound base transforms once and stops
touching those nodes so timelines can drive them again.

## UI motion primitives (`raf_ui::motion`)

Existing `UiEasing`, `UiMotionSpec` and `UiTween` keep their exact behavior and
tests. New additions:

- `UiCurve`:
  - `CubicBezier([x1, y1, x2, y2])` with endpoints (0,0), (1,1); X controls in
    `[0, 1]`.
  - `Spring { stiffness, damping, mass }` with finite positive constants.
  - `validate()` and `sample(progress)`; same endpoint and overshoot semantics
    as core easing.
- `UiKeyframe { time_seconds, value, curve }`: the curve on a keyframe drives
  the outgoing segment to the next keyframe.
- `UiKeyframeTween { keyframes }`: `new(...)` validates non-empty, finite,
  strictly sorted keys; `sample(time_seconds)` and `duration_seconds()`.
- `sample_keyframes(&[UiKeyframe], time_seconds) -> f32`: pure helper used by
  timelines, tweens and hosts. Before/after the key range it holds the nearest
  value; empty input returns 0.0.

## Wiring checklist for shared files

The motion modules intentionally do not edit shared registration files. The
director should apply:

- `crates/raf_core/src/lib.rs`: `pub mod motion;`
- `crates/raf_assets/src/lib.rs`: `pub mod motion_asset;`
- `crates/raf_runtime/src/lib.rs`: `pub mod motion;`
- `crates/raf_ui/src/lib.rs` optional root re-exports:
  `pub use motion::{sample_keyframes, UiCurve, UiKeyframe, UiKeyframeTween, ...};`
  (keeping existing `UiEasing, UiMotionSpec, UiTween`).
- Runtime host (`world.rs` / script bridge): create
  `MotionRuntime::prepare(&scene, root)` during world preparation, collect
  warnings, call `motion.tick(dt, &mut scene, self.game_ui_mut())` once per fixed
  tick, route returned `MotionEvent`s to gameplay/services, and expose
  `apply_command` / `apply_procedural` plus `snapshot` to the command surface.

## Verification

When builds are authorized, the focused checks are:

- `cargo test -p raf_core motion`
- `cargo test -p raf_assets motion_asset`
- `cargo test -p raf_ui motion`
- `cargo test -p raf_runtime motion`