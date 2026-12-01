# Local physics scripting

Physics controls live once in `raf_script::physics_api`. Rhai registration is
a thin adapter, and visual Nodes generate the same API calls. Runtime physics
owns integration/contact history; scripts own behavior. No entity name,
character, camera, rig or gameplay controller is required or injected.
C++/WASM remains unimplemented: this shared contract is reusable, not a claim
that additional languages execute today. No new dependency is required.

## API and units

Use a stable entity reference or `self_node()` on an attached script:

```rhai
let body = entity("/World/Box");
if is_valid(body) {
    body.set_aabb_collider([-0.5,-0.5,-0.5], [0.5,0.5,0.5]);
    body.configure_body("dynamic", true, false, 2.0, 0.1);
    body.set_velocity([3.0,0.0,0.0]);
    body.apply_impulse([0.0,4.0,0.0]);
}
```

- `configure_body(type, gravity, trigger, mass, damping)` explicitly enables
  a body. Changing a moving body to static clears its velocity. Type is `static`, `dynamic` or `kinematic`.
  Mass is positive finite kilograms; damping is nonnegative finite 1/seconds.
- `get_velocity()`, `set_velocity([x,y,z])`, `add_velocity([x,y,z])` use
  world-space meters/second, including under transformed parents. Velocity
  setters do not enable a body. Arrays accept integers or floating-point values.
- `apply_impulse([x,y,z])` uses kg*m/s: delta velocity = impulse / mass.
  It requires an enabled dynamic body; this is not a collision impulse solver.
- `set_physics_enabled(bool)` controls body integration/trigger participation.
  Collider existence is independent: disabling a body leaves its static
  solid collider. Use `remove_collider()` to remove collision participation.
- `set_aabb_collider(min,max)` sets finite local bounds, strictly ordered on
  every axis, and resets the collider offset to zero. It never enables a body.
- `remove_collider()` does not remove the entity or its velocity/body.
- `set_character_body(bool)` marks a body for simulation in basic mode.
- `set_world_gravity([x,y,z])` changes the runtime instance's gravity in
  advanced mode, at the next physics boundary. Values are finite m/s².
- `apply_force([x,y,z])`, `apply_torque([x,y,z])` and `apply_impulse_at(impulse, point)`
  queue world-space force, torque and an impulse at a world position for the
  next fixed tick on an advanced dynamic body.
- `set_collision_filter(layer,mask)` assigns bitsets. Both sides must accept
  the other's layer. `attach_collider_to_parent(true)` explicitly assigns a
  child collider to its direct parent body.

Project `enable_physics` must be on for integration/events. Otherwise scripts
can configure their snapshot, but physics does not step. Script spawns and
configuration changes are collected at the next fixed physics boundary.

## Events

Attached entity scripts may declare any of these optional public hooks:

```rhai
fn on_collision_enter(other) { /* first touching fixed tick */ }
fn on_collision_stay(other)  { /* subsequent touching ticks */ }
fn on_collision_exit(other)  { /* first separated fixed tick */ }
fn on_trigger_enter(other)  { /* first overlapping fixed tick */ }
fn on_trigger_stay(other)   { /* subsequent overlapping ticks */ }
fn on_trigger_exit(other)   { /* first separated fixed tick */ }
```

They receive a scoped handle and run only for contacts involving the owner.
Pairs report both endpoints. If either collider is an enabled trigger, the
pair produces trigger events instead of collision events and is not blocking.
Static/static solid pairs do not generate events. An enabled static trigger
can overlap an ordinary static collider. Removing/changing a collider or
changing trigger mode exits the old pair on the next physics step.

`on_physics_event(event)` provides `kind` (for example `trigger_enter`),
`entity`, `other`, `entity_uuid` and `other_uuid`. On an entity attachment it
observes only that owner; a session graph observes all directed events.
Dedicated owner hooks execute before that attachment's generic physics hook.
Authored `emit_event`/`on_event` remain independent and cannot spoof these hooks.

Use `is_valid(other)` before dereferencing: an exit can refer to a deleted
object. UUID strings preserve identity even then. Events never redirect to an
unrelated/replacement entity. Callback edits affect subsequent callbacks and
the next integration step; contact generation for the current tick is fixed.

Order: update -> fixed-update/authored events -> physics -> physics callbacks
-> late-update. Callbacks share the script tick deadline and error policy;
they do not recursively execute events. Pause freezes contacts/time; Step
executes exactly one tick. Stop discards all snapshot changes.

## Visual Nodes

The shared catalog includes Get/Set/Add Velocity, Apply Impulse, Configure Body,
Set Physics Enabled, Set AABB Collider, Remove Collider and six contact events.
Vector/configuration inputs support wires or Inspector values. Physics event
nodes expose Entity/Other handles and an editable `entity` reference filter.
An empty filter explicitly observes every receiver; use a UUID/path/name to
avoid two executions for the two endpoints of one pair. Missing filters do
not silently match another entity. Delay retains the event payload; validate
handles again if the entity can disappear while waiting.

## Physics modes and known boundaries

- Project Runtime settings offer advanced physics and a world gravity vector.
  Basic mode uses 9.81 m/s² downward and simulates marked character bodies,
  kinematic bodies and sensors. Other dynamic bodies stay in place. Existing
  scripts must mark their character explicitly in basic mode.
- A retained bounding-volume tree selects candidates. Topology is rebuilt when
  the collider roster changes. Pose changes refit bounds in the existing tree.
  Runtime metrics count builds, refits, visits and candidates. Contact history admits up to
  16384 pairs and 65536 directed events; overflow is reported explicitly.
- Dynamic solid bodies use gravity/damping, swept oriented box blocking and
  minimum-translation initial-overlap correction (up to four passes).
  Unresolvable initial overlap reports an error; no infinite solver loop.
- Kinematic bodies integrate prescribed velocity, ignoring gravity, damping
  and blocking response. Scripts are responsible for their motion constraints.
- Advanced dynamics resolves linear and angular impulses, contact materials,
  gravity scale, per-axis locks and sleeping. The narrow phase uses oriented
  boxes. Convex and triangle meshes require a separate narrow phase. Swept
  tests use translation and the initial orientation. A fast traversal that
  starts and ends outside an advanced sensor emits enter and exit in the tick.
- Rotation and scale are applied once to local collider bounds. Raycasts use
  the transformed box; overlap_aabb remains a conservative world-box query.
  Nonfinite transforms and singular moving-body parents fail explicitly.
- No rollback of already-applied mutations within a failed tick; the existing
  runtime error policy applies. Scene changes never save into the project.

## Capsule controllers and joints

`configure_character(radius, height)` creates an explicit capsule, in meters,
using the project jump height and slope limit. `character_move(direction)`
uses the project movement speed. `character_set_velocity(velocity)` requests
an explicit world velocity. The controller projects movement onto the gravity
plane. `character_jump()` requests a grounded jump and `character_grounded()`
reports the last tick's support. The controller carries the character with a
translating support and can climb a step within its configured limit. In advanced
mode, side contacts can push dynamic bodies. Dynamic boxes test collisions
against the curved capsule instead of its enclosing bounds.

The Physics Inspector creates any authored kind between two selected bodies:
fixed, hinge, slider, ball, spring, rope, weld, motor, distance, cone-twist and
breakable. The joint JSON editor takes local anchors and axes, angle limits in
radians or slider limits in meters, optional motor and break thresholds, motor
targets and cone-twist twist limits. Scripts can use `add_physics_joint`,
`configure_joint_motion`, `configure_joint_spring` and
`configure_joint_extended`. Joints solve at fixed ticks in the advanced mode.

### Extended constraints (core)

The data model and the deterministic constraint solver also implement `rope`,
`weld`, `motor`, `distance`, `cone-twist` and `breakable` joints. Rope only
resists stretching, weld locks six degrees of freedom, motor targets an angular
position or velocity within a force budget, cone-twist clamps swing and twist,
and breakable variants report a `JointBreak` when their impulse or force
threshold is exceeded. Limits are 16,384 joints globally and 32 per body.

All kinds serialize in scenes, are exposed by the Inspector, and use the same
stable slugs in Rhai and inspector commands. `configure_joint_extended` accepts
`motor_target`, `twist_limits` and `break_force`; passing `()` clears a field.
The console/Agent `game.add` and `game.update` path accepts the same data as
`vehicle` and `physics_joints` component JSON.

### Vehicle core

`VehicleConfig` and `WheelConfig` describe the torque curve, gears, final
drive, wheelbase/track, steering, brakes and up to eight raycast-suspended
wheels. There is exactly one mass source: `RigidBody.mass`. The vehicle JSON
does not serialize a second mass field (a legacy `mass` key is ignored);
inertia is derived from that mass and the body/wheel geometry. A vehicle node
without a finite, positive `RigidBody.mass` is not simulated with an invented
default; telemetry reports `VehicleIssue::InvalidMass`.

`PhysicsWorld::step_vehicle(scene, body, config, controls, dt, gravity)` and
`step_authored_vehicle(scene, body, controls, dt, gravity)` apply suspension,
tire forces, drive/brake forces and anti-roll to an existing dynamic body. The
terrain-aware variants add an `Option<&dyn VehicleTerrainQuery>` argument:
`step_vehicle_with_terrain` and `step_authored_vehicle_with_terrain`. They
raycast the resident LOD0 terrain heightfield in addition to the AABB broad
phase, pick the closest valid support, use the terrain face normal, and combine
the wheel friction with the sampled layer friction. A terrain miss or an
exhausted query budget keeps the AABB fallback. `vehicle_state(uuid)` retains
gear/steering/suspension state and `reset_vehicle(uuid)` clears it. Mass
properties are cached once per solver step, and wheel samples use fixed arrays.
The only per-tick terrain allocation is the small tick-scoped XZ sample cache.

Terrain query budgets are deterministic and tick-scoped: at most two queries
per wheel (one raycast and one material sample, cached by exact world XZ), at
most 16 per vehicle, and 512 per fixed tick across all vehicles. Samples never
survive `begin_vehicle_tick` or a standalone `step_vehicle` call.

The automatic gearbox retains forward gears plus one bounded reverse state
(`reverse_ratio`, `reverse_max_speed`). Reverse is driven only by the generic
service brake: holding it at a standstill engages reverse, throttle or
releasing the brake leaves it. Telemetry reports `reverse` beside `gear`;
wheel angular speeds carry the reverse sign.

The tire solver uses a simple deterministic slip curve: lateral slip angle is
linear to `tire_peak_slip_angle` and then falls off by `tire_slip_falloff`;
longitudinal demand is exact up to the grip limit and saturates beyond it.
Bounded lateral/longitudinal load transfer shifts `wheel_normal_force` using
`tire_load_transfer` and `center_of_mass_height`. The combined impulse is still
clamped by the friction circle, preserving braking and handbrake behavior.

`RuntimeWorld` auto-steps every valid node with a `vehicle` component and an
enabled dynamic rigid body once per fixed tick, in scene order. The node name
and tags are irrelevant. `RuntimeWorld::vehicle_telemetry()` exposes bounded
snapshots (`speed`, `forward_speed`, `engine_rpm`, `gear`, `reverse`,
`steering`, wheel compression/contact/angular speed, suspension force and
normal load) for HUDs, inspectors and Rhai. The last snapshot is also copied
into the script view so scripts read the previous tick's state.

#### Vehicle input

Controls come only from project input actions/axes. Missing bindings produce
zero; the runtime never guesses WASD. Supported names:

| Control | Axis | Digital action |
| --- | --- | --- |
| Throttle | `wheeled.throttle` (0..1) | `wheeled.throttle` |
| Steering | `wheeled.steer` (-1..1) | `wheeled.steer_left`, `wheeled.steer_right` |
| Service brake | `wheeled.brake` (0..1) | `wheeled.brake` |
| Handbrake | `wheeled.handbrake` (0..1) | `wheeled.handbrake` |

An analog axis wins over its digital action. The same mapping is used by the
player and by in-place editor Play because both drive `RuntimeWorld`. Reverse
does not consume a separate key: the service brake engages the automatic
reverse state while the vehicle is nearly stopped.

#### Vehicle Rhai API

- `set_vehicle_controls(body, throttle, brake, handbrake, steer)` validates a
  finite throttle/brake/handbrake in 0..1 and steering in -1..1.
- `clear_vehicle_controls(body)` removes the script override.
- `reset_vehicle(body)` clears the override and retained gear/steering/
  suspension state on the next fixed tick.
- `vehicle_state(body)` returns a record with `mass`, `valid`, `issue`,
  `wheel_count`, `speed`, `forward_speed`, `rpm`, `gear`, `steering`,
  `wheel_compression`, `wheel_contact`, `wheel_angular_velocity` and
  `suspension_force`. `reverse` and `wheel_normal_force` are exposed on the
  core telemetry record and step report; the Rhai map does not add them yet.

All functions reject entities without a vehicle component, without an enabled
dynamic body or without a positive `RigidBody.mass`.

The Physics Inspector edits the same JSON (without mass), shows read-only
telemetry, and the editor viewport draws line-only wheel/suspension gizmos for
selected vehicles with a hard segment budget.

Vehicle v1 limits: suspension raycasts test AABB colliders and resident terrain
LOD0 pages, but there are no terrain page loads beyond the existing streaming
budget. The tire model is a deterministic slip/load-transfer approximation, not
a full Pacejka model. The handbrake still applies to every wheel rather than
per-wheel. Wheel meshes and editor tire tuning remain future work; tire and
reverse fields are edited through the vehicle component JSON.

### Terrain collision (runtime)

`RuntimeTerrainSet` discovers scene nodes with a `TerrainComponent`, loads the
`.rterrain` manifest and streams procedural LOD0 pages per node. Height
exaggeration is applied to the samples. Only the node's XZ translation is
considered; rotation and scale are ignored. Missing assets or invalid
manifests are reported as runtime diagnostics and do not abort startup.

Queries include `height_at`, `sample_at` (height, face normal, slope, dominant
layer, friction), DDA `raycast` with the same fixed `p00–p11` diagonal as the
mesh, `capsule_support`, and box penetration/resolution. Only resident LOD0
pages participate; a missing page returns no hit instead of an invented plane.
Raycasts share a 512-cell budget across all terrain nodes.

`move_character_with_terrain` keeps the existing AABB move-and-slide, then
applies terrain support, landing, bounded step-up, slope blocking above
`max_slope_degrees`, and vertical correction. `move_character` remains the
no-terrain wrapper. Dynamic boxes sample the four bottom AABB corners, correct
vertical penetration, apply layer friction/restitution (terrain restitution is
0.0), and slide downhill above 40°.

Budgets: 2 page builds per fixed tick globally (UUID order, deterministic
rotation), a 3×3 critical LOD0 ring (up to 5×5 retained), 4 critical spawn
builds per node, and 8 pages in flight. Generation is synchronous; the budget
limits per-tick latency, not total startup cost. Beyond the critical ring and
resident LOD0 streamer pages there is no collision.

Limits: no road carve, no on-disk RTH1/RTW1 page loader, no RTW layer pages in
runtime, no terrain Rhai/editor commands, and no render chunk meshes in the
runtime pass.

## Development overlays and transform animation

Open **Project Settings → Runtime** before Play. **Animation debug in Play**
draws red links between animated hierarchy nodes, including intermediate joints.
**Physics debug in Play** displays collider outlines and green support normals,
blue velocity, yellow gravitational weight, purple scripted force, pink angular
velocity and torque, and orange impulses. Each arrow type uses its own bounded
display scale. The development panel shows fixed tick and elapsed time, link
count, and SI readings for the first simulated dynamic body. `W` is its weight,
`F` is its sampled scripted force, and `J` is the peak contact impulse in the
sampled tick. Set an active camera to see the world overlay. Enter Play again
after changing the settings so they take effect in the new runtime snapshot.

Open **View → Animations** or the **Animations** tab in the bottom dock.
The panel can create an asset from the selected pose or publish an existing
inline rig. In **Assets → Animations**, double-click a `.animation.json` file
to open it. Select the target in Hierarchy and use **Link to selection**.
The time slider previews on a disposable scene copy. Exit preview before
posing an entity in the Inspector, then press **Capture key** to save the
authored transforms at the playhead. Capture saves every addressed track in
the selected non-additive layer. Play reads the currently saved asset, and
multiple compatible entities can share it. Unlinking leaves the file in Assets.

For a rigged GLB or glTF in Assets, select **Place with skeleton**. The command
equivalent is `game.mesh_asset action=rig path=models/actor.glb clip=0`.
The scene holds the model asset and its editable joint hierarchy. The first
clip is embedded in the placed rig and can be published from the Animations
dock. Key buttons jump the playhead, and each track can toggle linear/step.
Cubic transform tracks are sampled at import into editable linear keys.

An animation layer may declare `action` with a `request`, `priority`,
`interruptible` and a list of `free_slots`. Set the owner's `animation_action`
text variable to request a variant. Each free slot must be an existing null
entity reference. The evaluator reads those slots and never changes the held
entities or their parenting. Clear and reissue the request to repeat a take.
Optional `contacts` define direct two-bone chains and a ground or entity goal.
The runtime sweeps a tip-sized box against solid oriented boxes; this covers
tip translation. `physics_follow` blends a joint toward an authored dynamic
body and can apply bounded matching torque in advanced physics mode.

For motion matching, use looping base layers with `motion_speed` and
`motion_heading_degrees`, then set `motion_match` with a shared position
`pose_path`, `lookahead` in seconds and `pose_weight`. The matcher selects a
sample against the actor's planar velocity and its currently sampled pose.
The Animations dock can bake an editable transform take at 30 fps.
`game.animation.bake` accepts an explicit `fps`. `game.animation.retarget`
maps source and target joint paths with optional `translation_ratio` values.
These tools operate on authored transform tracks; contact and torque
simulation are not included in the baked file.

The command `game.update` takes `animation_asset` with the asset-relative file
path, or `null` to unlink. An inline transform rig can still be authored by
Agent, attached CLI/MCP or the editor console. For example, given `Puppet` with a child `Head`:

```json
{
  "target": "/Puppet",
  "animation": {
    "layers": [{
      "name": "Lift",
      "duration": 1,
      "looping": true,
      "tracks": [{
        "path": ["Head"], "channel": "position", "stepped": true,
        "keys": [{"time": 0, "value": [0, 1, 0]}, {"time": 0.5, "value": [0, 1.4, 0]}]
      }]
    }]
  }
}
```

Track values are local meters, YXZ Euler degrees or scale. Layer order defines
composition. Layers can set `start`, `fade_in`, `fade_out`, `weight` and
`additive`. Non-looping layers hold the final pose unless `fade_out` is set.
Optional `motion_speed` layers go first in increasing meters per second and
share loop duration and track bindings. The runtime blends them by the owner's
velocity projected onto the gravity plane while keeping the gait phase shared.
`game.animation.sample` accepts `target`, `time` and an optional `speed` for
read-only evaluation.
Use `animation: null` to clear the rig. To append a GLB layer instead, send
`animation_clip: {"asset":"puppet.glb","clip":0,"bindings":{"3":["Head"]}}`
to `game.update`. This reads embedded linear/step transform tracks from the
project's `assets` directory into the authored rig. The scene nodes and track
paths must already exist. Rebinding after renaming a tracked child is explicit.

An optional `impact` on the rig takes `path`, `duration`, `meters_per_impulse`
and `max_offset`. An impact on the owner offsets that visual child along the
received impulse and decays back to the current clip pose. The owner may retain
its physics collider on a separate hierarchy branch. Rig transform writes that
would move a physics body or collider are rejected during binding. Skinned mesh
deformation, limb-driven colliders and ragdolls are tracked in the roadmap.

## Minimal manual acceptance

Copy `examples/runtime/physics_body.rhai` into your project's script folder
and attach it explicitly to a Box. Author a static floor with an AABB and a
separate enabled static trigger. Enable physics/scripting; manually use Play.
Check falling/blocking, script velocity/impulse, trigger enter/stay/exit and
deleting a target. Repeat Pause/Step/Stop in both window modes; verify the
authored scene remains unchanged. The example is optional, not engine logic.
Audio output and whole-machine resource measurements are separate checks.
