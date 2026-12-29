# Programming in AuraRafi

This guide covers the current local Rhai workflow. Engine contributors should
use [Scripting internals](SCRIPTING_INTERNALS.md). For exact function contracts,
see [Camera](CAMERA_RUNTIME.md), [Physics](PHYSICS_RUNTIME.md) and
[Behavior runtime](BEHAVIOR_RUNTIME.md).

Status: the owner/typed-parameter/prefab workflow is connected in source. Rhai
is the executable language in local Play. Supported Nodes compile to Rhai and
use the same Host API. C++/WASM is prepared but not executable in this player
(see [MODDING.md](MODDING.md) and [SCRIPTING_INTERNALS.md](SCRIPTING_INTERNALS.md)).
Examples are ordinary files to copy into a project, never injected engine logic.

## 1. Create and attach a behavior

Create a Game project and an entity in Hierarchy. It can be a visible Part,
an Empty controller, or a camera entity: the engine does not choose a gameplay
role from its name.

Create a Rhai file from Assets, then edit it in your external editor and save.
For example, put `mover.rhai` under the project's `assets/scripts`:

```rhai
fn on_update(dt) {
    let me = owner();
    if !is_valid(me) { return; }
    let speed = parameter("speed", 2.0);
    if is_key_pressed("d") { me.move_by(speed * dt, 0.0, 0.0); }
    if is_key_pressed("a") { me.move_by(-speed * dt, 0.0, 0.0); }
}
```

Select your entity, open Inspector > Components > Behaviors, and choose the
Rhai file in Attach behavior. Under that attachment, open Parameters and add
`speed` as Number. Press Enter to commit a name or scalar value. The type
button cycles Number → Text → Bool → Entity and resets the value; Undo restores
an unintended change. No parameter is required here: absent `speed` uses `2.0`.

With both Console command switches enabled, the equivalent commands are:

```text
/behavior.attach target=/World/Block source=scripts/mover.rhai
/behavior.parameter target=/World/Block source=scripts/mover.rhai name=speed type=Number value=3
```

Those paths describe your authored hierarchy. Replace them with your own paths
or UUIDs. Commands reject ambiguous names. Attachment `source` paths are relative
to `assets`, not to the repository or executable folder.

Press Play manually to run an isolated scene; Stop leaves the authored scene
unchanged. Runtime input requires focus in the runtime view. Editing source is
not the same as starting Play, and Play does not rebuild the Rust engine.

## 2. Console output from scripts

Use the shared script logging functions instead of writing only to an external
terminal:

```rhai
log("inventory opened");
warn("target has no controller");
error("save request was rejected");
```

`print` and `log` are informational, `warn` is a warning and `error` is an
error. Every line reaches the editor Console and the runtime inline console with
the script path and lifecycle hook that produced it. The runtime console has an
All / Scripts / Errors filter. Lines are bounded and chronological; a single
line is capped before it can grow the log without limit.

The log carries the authored script path and hook, not an invented source line.
If you need to locate a failure, start from the reported path and hook and then
inspect the script. General editor notices stay in the editor Console; they are
not mixed into the runtime script view unless the runtime emitted them.

## 3. Owner is not parent

```rhai
let me = owner();
let group = get_parent(me);
let marker = find_child(me, "Marker");
if is_valid(marker) { marker.set_visible(true); }
```

`owner()` is the entity this behavior is attached to. `get_parent(me)` is its
real hierarchy parent and may be invalid at the root. Child names in this
example are your convention, not an engine requirement. For reusable objects,
prefer an Inspector reference over embedding a name in the source.

`entity("UUID")` and `entity("/World/Camera")` are available for explicit lookup.
`self_node()` and `script.parent` still work for old files, but new code should
use `owner()`. These functions are AuraRafi's API, not native Rhai syntax.

## 4. Assign another object without hardcoded names

Add a parameter called `target` to the attachment and change its type to Entity.
Choose an object from the reference selector. The selector shows up to 256 scene
objects plus the current assignment; use Console with a UUID/path for larger
scenes. Select Unassigned to deliberately leave it empty.

```rhai
fn on_update(dt) {
    let target = entity_parameter("target");
    if !is_valid(target) { return; }
    target.move_by(parameter("speed", 2.0) * dt, 0.0, 0.0);
}
```

The parameter stores a UUID. Renaming or reparenting the object keeps the link;
deleting it makes the handle invalid. A new object with the same name is not
automatically substituted. A Text value containing a name is **not** an Entity
parameter. Wrong types produce an error rather than a hidden fallback.

Use per-attachment parameters when several behaviors use the same parameter
names. Inspector > Components > Variables exposes shared entity values.
An attachment override wins over a shared value; a missing override can read
that shared value. Private `let` state belongs to one attachment.

## 5. Configure a runtime camera

For a fixed camera, add the Camera component to an authored entity and use
**Use as startup camera**. This sets one project reference, not a special class
or an immutable camera priority. Scripts may change the active camera later.
A Part can carry the component without losing its visible geometry.

For script-driven selection/follow:

1. Copy [camera_controller.rhai](../examples/runtime/camera_controller.rhai)
   to the project's `assets/scripts`.
2. Attach it to an authored Controller or another entity you choose.
3. Add an Entity parameter `camera` pointing to an entity with Camera component.
4. Optionally add `target` and `alternate` as Entity parameters.
5. Optionally set Number parameters `fov`, `offset_x/y/z`, `aim_height`,
   `sharpness`, and Text `switch_key`. Missing scalars use the example's defaults.

The example activates the configured camera on start, follows the target after
physics, and switches to/from the alternate using the configured key. An absent
target leaves the camera still; no player, rig or replacement object is spawned.
An absent camera leaves the runtime's existing startup selection untouched.
For direct movement, [free_camera.rhai](../examples/runtime/free_camera.rhai)
is a separate opt-in example to attach to a camera entity.

Units: positions/offsets are meters, time is seconds, scripting rotations are
radians, camera FOV is degrees. Do not pass Inspector Euler degrees as radians.
For a black/empty view, first inspect the active camera, position/orientation,
clip range and authored background; a valid reference alone proves none of those.

## 6. Compose behaviors and reactions

Attach multiple sources to one entity. Each has independent private state;
shared properties and local events are explicit communication channels.

```rhai
let behavior = #{ update_interval: 0.25, events: ["power.changed"] };
fn on_event(name, data) {
    if type_of(data) != "map" || !data.contains("enabled") { return; }
    owner().set_visible(data.enabled);
}
```

Another authored behavior can send
`send_event(target, "power.changed", #{ enabled: true })` after validating its
target. These are queued local messages, not online replication. Keep message
names, meanings and gameplay rules in your project.

Copy the optional signal emitter/receiver examples for a complete pair. Assign
the emitter's `receiver` Entity parameter to your receiver; neither file searches
for a mandatory object name. See [Behavior runtime](BEHAVIOR_RUNTIME.md) for
payload limits, tags, queries and scheduling. Avoid scene-wide scans every tick.

## 7. Reuse a hierarchy as a prefab

Select the root of your authored subtree. In Components > Behaviors > Reusable
subtree, enter an assets-relative filename ending in `.prefab.ron` and choose
Save subtree as prefab. A plain `rig.prefab.ron` saves at the assets root.
Refresh Assets after creation if the selector has not picked up the new file.
Choose it in Instantiate prefab to create an independent root copy.

```text
/prefab.capture target=/World/Rig file=rig.prefab.ron
/prefab.instantiate file=rig.prefab.ron parent=/World
```

Each copy gets new UUIDs. Typed references to entities inside the copied subtree
follow that copy, including per-behavior parameters. References outside it stay
external. Raw UUID/name strings embedded in Rhai are not rewritten. Include the
controller and camera under the same prefab root if they must copy together.

You can edit each copy's parameters independently. Updating the prefab file does
not update existing copies: live inheritance/override propagation is not part
of this implementation. Instantiation participates in scene Undo; capturing an
asset file does not. Existing files are never overwritten. Startup-camera project
selection is not changed by creating a copy.

## 8. Nodes and compiled languages

Global session Nodes have no implicit owner. Resolve an explicit entity with
Get Entity. To read its shared Entity variable, connect it to Entity Reference,
set Property to the variable name, then connect Value to camera/hierarchy
operations. These compile to the same Host API; they do not run another engine.

[camera_controller_contract.cpp](../examples/runtime/camera_controller_contract.cpp)
shows the intended neutral ownership/parameter contract. It is not a shipping
SDK, a working native behavior or a file you can attach to local Play today.
The existing native-mod/plugin discussion is a different integration boundary.

Rust currently implements the engine and its Host API; `.rs` gameplay files
are not executable attachments. Optional C++/Rust-to-WASM compiler/executor
interfaces are prepared without installing any tools. A compiler alone cannot
enable these languages: a concrete executor, guest ABI and Play loader
integration are still required. Keep using Rhai and Nodes for authored behavior.
See [MODDING.md](MODDING.md) for the extension and compiled-language boundaries.

## 9. Input, progress and saved worlds

[Runtime Services](RUNTIME_SERVICES.md) covers input axes, relative mouse/cursor,
filtered AABB queries, progress slots and saved-world transitions. Configure
policy in Project Settings > Game progress; define game rules in your scripts.
The optional [progress example](../examples/runtime/progress_checkpoint.rhai)
explicitly waits for load completion and only writes when requested. A queued
write is not a completed save; a loaded record does not restore entities itself.

## Rhai API catalog and runtime systems

Use `raf command script.api.catalog` or MCP `raf_script_api_catalog` to
discover registered Rhai functions, signatures, domains and host availability
(Play vs `script.run`). [RHAI_API.md](RHAI_API.md) documents progress,
navigation/crowd, inventory and grabbing, IK, game UI, environment phase and
runtime scene entities. Crowd agents require Play; `script.run` provides the
bounded navigation queries but does not simulate crowd agents.

## World wind

In **Hierarchy → Lighting → Wind**, enable wind and set its heading, speed
and gusts. Zero degrees points toward world +Z and 90° toward +X. Dynamic
bodies participate in Play with advanced physics, **Affect physics** enabled
and a positive **Aerodynamic area** in square meters. Wind works in any scene.

Rhai can sample air velocity in world-space meters per second, or override
the scene's wind for the current run. For a script attached to a dynamic body:

```rhai
fn on_start() {
    set_environment("wind.enabled", true);
    set_wind_direction([1.0, 0.0, 0.0]);
    set_wind_speed(8.0);
    let body = owner();
    body.set_wind_response(0.8);
    let air = get_wind_at([0.0, 2.0, 0.0]);
}
```

Use `set_environment_batch` to configure `wind.gust_mps`, `wind.gust_hz` and
`wind.affects_physics` together. Authoring clients use `lighting.inspect` and
`lighting.set` for the same properties. To opt an existing body in, update it
with `rigid_body: {"wind_area_m2": 0.8}`.

## Proximity interaction modes

The actor owns the interaction mode. ?focus? keeps one target and lets the
camera hand focus over. ?all? lists every reachable target and disambiguates
duplicated action keys with a second key.

???rhai
let actor = entity("Stick");
actor.player_set_interaction_mode("all");
actor.player_set_interaction_max(3);
actor.player_set_interaction_extra_keys("f,r,q");

let crate = entity("Crate");
crate.interaction_set_key("e");
crate.interaction_set_extra_key("r");

for candidate in actor.interaction_candidates() {
    print(candidate[0]);
}
???

## Troubleshooting and boundaries

- Nothing happens: confirm the file is saved, attached, Rhai enabled, and inspect
  runtime diagnostics. Empty optional hooks are valid and do nothing.
- Runtime-only failure: use attached `script.run` with `entity`, `ticks` and
  `keys` to exercise the hooks on a cloned scene before pressing Play. See
  [Raf CLI and MCP Quickstart](CLI_MCP_QUICKSTART.md).
- Parameter seems ignored: check exact source path, spelling, type and scope.
  Stop and Play again to copy authoring changes into a fresh runtime snapshot.
- New top-level variable after hot reload: Stop and Play; accepted reload keeps
  old scope and does not rerun top-level initialization.
- Missing object: check `is_valid`; assign a new reference explicitly.
- Prefab cannot save: choose a new filename in an existing folder under assets.
- Do not treat source compilation, native-window acceptance, low-end performance
  and v0.8 completion as the same check. This pass did not run those checks.

## Independent IK goals

Define contacts with 2 to 16 segments on the rig in Animations. Select each contact by its
zero-based index or unique root joint name. A target can be an entity handle
or a world position. The next fixed tick applies each weight once after pose
sampling. A missing target restores the authored contact. Runtime overrides
are excluded from scene documents.

```rhai
fn on_start() {
    let rig = get_node("Character");
    set_ik_goal(rig, "LeftArm", get_node("Handle"), 1.0);
    set_ik_goal(rig, 1, [0.4, 1.2, 0.2], 0.6);
}
```

Use weight zero to release one chain. Use `clear_ik_goal(rig)` to release all.
Ground queries and solid tip sweeps require physics. Explicit targets also
work when physics is disabled. A goal positions the tip and does not attach
a prop to the hand.

## Runtime materials

Runtime scripts can assign and tune Material v2 overrides through the project
material catalog. `set_material(entity, reference)` normalizes the `.rafmat`
reference relative to `assets/`, validates the document and requires a project
root. `get_material(entity)` returns a map with `path`, `name` and every
numeric parameter schema value; `clear_material(entity)` restores the legacy
color path. `set_material_parameter(entity, name, value)` rejects unknown names
and invalid ranges without mutating the entity and creates an inline `Inline`
material when none exists. `set_material_texture(entity, slot, reference)`
validates a project image for `base_color`, `metallic_roughness`, `normal`,
`emissive` or `occlusion`. `material_parameters()` lists the schema maps and
`material_list()` lists `{ reference, name }` project entries; both catalog
calls that touch files require a project root.

```rhai
fn on_start() {
    let crate = get_node("Crate");
    set_material(crate, "materials/oak.rafmat");
    set_material_parameter(crate, "roughness", 0.75);
    set_material_texture(crate, "base_color", "textures/oak.png");
    let info = get_material(crate);
    let schema = material_parameters();
    let catalog = material_list();
    clear_material(crate);
}
```

Material edits use `SceneGraph::get_mut` like `set_color`, advancing
`document_revision` and invalidating the retained render fingerprint so the next
render reflects the change.

## RafMind

RafMind scripting queues commands on the runtime view for the next tick.
`mind_emit_stimulus(kind, x, y, z, strength[, radius])` validates a 1..64 byte
kind, finite coordinates and strength and a finite non-negative radius; the
five-argument form uses radius `0.0`. `mind_emit_noise(x, y, z, loudness)` queues
a `"sound"` stimulus with `loudness` as strength and radius `0.0`.
`mind_force_action(entity, action)` and `mind_clear(entity)` queue
`ForceAction` and `ClearStimuli` for the entity UUID. `mind_state(entity)` reads
scene variables starting with `mind.` without a runtime and returns a map with
string, number, bool, UUID string or unit values.

A stimulus radius of `0.0` means no explicit delivery radius: the runtime falls
back to each agent's profile `hearing_radius`. Positive radii cap delivery, and
`"sound"`/`"alarm"` stimuli are always capped by `hearing_radius`; socially
propagated stimuli keep their existing radius, hearing and source-exclusion
rules. Visual focus scans use authored node tags, distance and FOV plus
line-of-sight against non-trigger collider AABBs (the segment ignores the agent
and candidate nodes themselves; scenes without colliders keep the unoccluded
behavior). The `investigate_stimulus` action step moves toward the last received
sound/alarm position and `flee_stimulus` moves away from the last received
threat/sound/alarm position with bounded deterministic fallback targets when no
stimulus was received. Focus-dependent steps cancel the active action when the
focus is lost, so actions such as `greet_focus` do not emit their follow-up
event without a recipient.

```rhai
fn on_start() {
    mind_emit_stimulus("sound", 0.0, 1.0, 2.0, 0.8, 12.0);
    mind_emit_stimulus("visual", 0.0, 1.0, 2.0, 0.5);
    mind_emit_noise(0.0, 1.0, 2.0, 0.8);
    let guard = get_node("Guard");
    mind_force_action(guard, "investigate");
    mind_clear(guard);
    let state = mind_state(guard);
}
```

## RafMotion and procedural

`motion_play(path)` queues a `.rafmotion` clip. Entity and RafUI tweens accept
1..4 finite values padded with zeros to four components, finite duration in
`0..=3600` and easing syntax `linear`, `ease_in`, `ease_out`, `ease_in_out`,
`step`, `bezier:x1,y1,x2,y2` or `spring:stiffness,damping,mass`. Procedural
targets accept an entity handle (stores `Some(uuid)` with zeroed coordinates)
or `[x, y, z]` (stores `None` plus the point). Reach and look-at weights must be
finite and clamp to `0..=1`; avoidance accepts finite non-negative radius and
finite strength. Commands are drained by the runtime motion tick.

```rhai
fn on_start() {
    motion_play("motions/door.rafmotion");
    motion_tween_entity(get_node("Door"), "position", [1.0, 2.0, 0.0], 0.8, "ease_in_out");
    motion_tween_ui("hud", "panel", "opacity", [0.0], 0.25, "linear");
    motion_stop();
    let hero = get_node("Hero");
    procedural_bind(hero, "bodies/hero.rafbody");
    procedural_reach(hero, "RightArm", get_node("Target"), 1.0);
    procedural_look_at(hero, get_node("Focus"), 0.75);
    procedural_grip(hero, get_node("Key"), "hand");
    procedural_release(hero, get_node("Key"));
    procedural_avoid(hero, [0.0, 0.0, 2.0], 1.5, 1.0);
    procedural_clear(hero);
}
```

## Sessions and quit

`session_list()` returns runtime session maps with `id`, `name`, `kind`,
`presentation` and `active`. `session_resolve(name)` resolves a display name
case-insensitively to its session UUID and fails with `runtime.session_missing`
when absent. `request_session(id)` and `session_status()` keep the existing
transition contract. `request_quit()` sets the runtime quit flag consumed by the
player host for an orderly stop.

```rhai
fn on_start() {
    let sessions = session_list();
    let menu = session_resolve("Menu");
    request_session(menu);
    let status = session_status();
    if status.status == "error" {
        request_quit();
    }
}
```

