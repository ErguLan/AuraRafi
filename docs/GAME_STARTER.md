# Game starter

The Hub creates the project immediately. Only the first editor mount of that
new Game shows Quick start in the lower left of the scene viewport. The panel
is scoped to that session. Existing projects and Electronics skip it. The
character settings page exposes camera, movement, jump and respawn choices.
Closing asks for confirmation. Leaving preserves the current scene.
Main also offers optional toggles, off by default: dynamic physics props, a
RafMind NPC and a field satchel. The satchel attaches an eight-slot container
to Stick, seeds a field kit and canteen, mounts a quiet loadout rail, and opens
the satchel panel with `I`. These recipes stay generic and do not assume a
specific game.

Apply stages a copy of the live document, preserving edits made since opening,
then commits through scene history. Project settings and newly generated
prefab files persist separately from scene undo. Save the scene as usual.
Starting Play remains a separate command.

## Graphics

Quick start can also apply an environment without spawning any objects. See [graphics profiles and costs](GRAPHICS_QUALITY.md).

## World size

Main offers a **World** choice row with `512 m` (default), `1024 m`,
`2048 m` and **Endless**. The default leaves the seeded 512 m terrain
untouched. Applying a different choice stages the scene, runs
`terrain.world.resize` on the virgin project terrain (`size_m` for 1024/2048,
`extent=endless` for Endless), and commits scene and terrain together; it works
even when no character, prop or NPC toggle is enabled. If the terrain is no
longer virgin the resize is rejected, Quick start shows its failure state and
the scene is left unchanged. Locale keys: `starter.world_size` and
`starter.world0`..`starter.world3`. See [TERRAIN.md](TERRAIN.md).

## Resources

The engine embeds the source recipes under `assets/foundations`.
The HUD theme is read when preparing the interaction panel. Rebuild after changing built-in recipes.
`stick.json` is an ordered list with unique roles, parent indices, local
positions, primitive shapes, scale, rest spread and RGB. Use a parent before
each child. The visual rig is a subtree under a two-meter capsule. Edit the
generated nodes and Inspector Variables, then capture a prefab for reuse.
Reparenting or renaming a node preserves its joint_role variable. A different
anatomy needs its own compatible motion mapping. Generated Gameplay prefabs
are snapshots. Editing the source recipe does not rewrite saved scenes.

## Optional physics props

When `physics_props` is enabled, Apply adds three cube roots named
`PhysicsCrate1`, `PhysicsCrate2` and `PhysicsCrate3` near the spawn, clear of
the player, the switch and the floor. Each crate has a dynamic rigid body
(`enabled`, `Dynamic`, gravity on, mass 6) and a unit AABB collider scaled with
the node; the first crate is captured as `assets/Gameplay/Crate.prefab.ron`
when that file does not exist yet. A floor named `Ground` is added when no
node already carries that name. Disable the option before Apply to skip the
crates, or turn off each node's rigid body in Inspector; removing the generated
prefab is optional because saved scenes keep their own nodes.

## Optional RafMind NPC

When `ai_npc` is enabled, Apply adds a root named `Mind_NPC` near the spawn,
facing the spawn point. Its visual subtree reuses the `stick.json` rig recipe
(roles, local transforms, spread, colors) but the root has no rigid body or
collider, so a RafMind runtime can move the root directly. The root receives
the tag `npc` and a `MindComponent` whose profile reference is
`foundations/mind/citizen.rafmind`. The player root spawned by the starter is
tagged `player`; the bundled citizen profile uses that focus tag to perceive
it. Tags are ordinary node data and can be renamed in the scene.

The first Apply that uses `ai_npc` copies the bundled profile and action
library into the project when they are missing:
`assets/foundations/mind/citizen.rafmind` and
`assets/foundations/mind/basic.rafaction`. Existing project files are never
overwritten, and the profile keeps its project-relative action reference
`foundations/mind/basic.rafaction`. The generated NPC subtree is captured as
`assets/Gameplay/MindNPC.prefab.ron` when absent. Both optional recipes also
ensure `Ground` exists once when the scene has no node with that name. Disable
the option before Apply to skip the NPC, remove the node or clear its `mind`
component to keep the visual rig, or edit the profile reference in Inspector.

## Editor and automation

In a Game project, enable physics and contextual interactions in Project
Settings. Quick start sets the interaction switch from the draft. The player,
physics props and RafMind NPC recipes add a floor only when the scene has no
node named `Ground`; the scene command respects existing geometry.
Use the existing command gateway, with preview and expected revision for
attached mutations. Select a target or pass its UUID explicitly.

```text
/game.generate_prefab kind=stick style=grounded jump=adaptive
/game.generate_prefab kind=interactable target=selected
```

The latter action is also available in Inspector > Add Component. An object
without a collider gets a unit box trigger. Adjust its bounds to fit the model.
Position the character root one meter above a solid floor. Use one active
root camera. Runtime motion is applied to the Play copy at fixed ticks.

## Controls and profiles

- WASD moves, Shift runs, Space jumps. Drag with the primary mouse button to
  orbit, scroll to zoom. Hold secondary to focus. Press E on the example switch.
- On Windows the first compatible pad maps the left stick to digital movement,
  the right stick to look, left trigger to focus, left stick click to run and
  face buttons to jump, E, F and R. The prompt currently displays keyboard keys.
- A second character created by the scene command defaults to IJKL, O, U and P
  for movement, run, jump and focus. Edit duplicated prefab bindings explicitly.
  The camera and visible prompt belong to the first actor. This is shared-screen
  input, with no network transport or automatic split-screen.
- Styles are responsive, balanced and grounded. Jump accepts off, arcade,
  natural, grounded, parkour or adaptive. The latter two probe obstacles and
  adjust impulse. They do not attach to ledges. Camera accepts orbit, shoulder,
  first, side or none. Side restricts forward motion. Set animate to false for
  a fully authored replacement animation.
- Tune speed and sprint in meters per second, acceleration, brake, air_control,
  jump_height, gravity_scale, walk_stride, run_stride, wind_x, wind_z,
  camera_distance, respawn and void_height. Keep gravity aligned to negative Y.
  Project wind uses body area and mass. Set knockdown to react to large impulses.
  Target grip_x, grip_y and grip_z offset the contact along the collider face. Eyes support neutral, happy, angry,
  tired, surprised, curious, pain and fear.

## Slopes and falls

A character uses its capsule's maximum slope, support distance and step height.
On steep faces the controller removes uphill pressure while gravity and lateral
input remain active. The animated feet sample the resident terrain and solids.
The gait shortens on slopes. Tall walls are obstacles and cannot be scaled.

Edit these actor variables in Inspector. Existing starter actors use the same
defaults when a variable is absent. The starter menu stays compact.

| Variable | Default | Meaning |
| --- | --- | --- |
| `fall_mode` | `balance` | Controlled falls brace in the air and flex the legs on impact. Quick start > Character options > Ragdoll on hard falls enables `physical`. `off` keeps the original jump pose. |
| `fall_height` | 2.4 m | Vertical drop below takeoff or last stable support. |
| `fall_impact` | 6.2 m/s | Minimum peak downward speed in addition to the drop threshold. |
| `get_up_seconds` | 1.35 s | Time on stable ground before full control returns. |

A jump returning to its starting height stays controlled. A jump over a cliff
can still cause a fall. The starter rig uses eleven particles and five constraint
iterations during a hard fall. Ground contact uses terrain samples and swept
probes against solids. The capsule remains the authoritative gameplay collider.
The limbs do not push rigid bodies independently. Void respawn clears the solver.
The starter motion model assumes positive Y up.

## Stretch links

Set `link_to` on a visual capsule to the destination joint role. The capsule
starts at the parent pivot. Its local Y axis follows the destination after IK.
`link_overlap` extends each end by a multiple of the larger transverse scale.
The recipe field is `overlap`. Enable `link_center` to align the inner tip
with the torso axis. This is the default for hip and shoulder segments. An empty link_to disables automatic fitting.
Legacy stick rigs resolve the stock roles on load. Bind changes take effect
on the next Play. The link is visual and leaves collision shapes unchanged.

## Editable interaction HUD

With proximity enabled, Interfaces seeds the live session document once.
`interaction.hud` is anchored bottom right. Select it or its children to
edit position, fill, typography and layout. Save before Play. Keep the
original localization keys for dynamic key, title and hint values. A literal
text override stays static. The bundled defaults live in `interaction.json`.
To remove the protected body, use `ui.document.apply` with the document path,
current revision and edits `[{"op":"force_remove","node":"interaction.hud"}]`.
The root class `interaction-hud-removed` suppresses reseeding. Use
`ui.document.undo` with the new revision to undo the last saved change.

## Interaction contract

The camera and player must have a clear view within range. The hint appears
before focus. Hold right mouse and press the action key within contact_distance
(default 0.72 m). Adjust reach_seconds, contact_seconds and palm_radius on the
target. The hand uses the oriented collider box and a solid geometry sweep.
A pending activation is canceled on target loss or leaving reach.

For tap input, enable auto_focus on the actor and set hold to zero. Tapping the HUD requests its primary action. The fixed tick rechecks the target UUID.

The runtime resolves a focused target through the physics spatial index, a
view cone and an occlusion sweep. Configure interactor, focus, auto_focus and
reach on an actor. On a target configure interactable, range, angle (degrees),
priority, through_walls, hold and cooldown (seconds). Assign up to three
key/action pairs using key, action, key2, action2, key3 and action3. Action
names are project data. The toggle example changes color with switch_color.
The open action rotates the node around its own pivot. Custom behavior can
observe the interaction counter in a fixed or late update.

The prompt and its rows show the authored display label of a target when it
carries one. The label is presentation only: the entity name stays the
identity used for addressing, so many entities may share one readable label
while their authored names stay unique. Set the label with the
`display_name` variable on the target.

```rhai
let seen = 0;
fn on_late_update(dt) {
    let item = self_node();
    let current = item.interaction_count();
    if current != seen {
        seen = current;
        let action = item.get_property("last_action");
        item.set_property("used", true);
    }
}
```

Attach that behavior to an interactable. The actor exposes interaction_target()
and characters accept character_set_profile, character_set_jump_mode,
character_set_expression and character_set_control_enabled. Targets accept
interaction_set_enabled and interaction_set_label. Runtime activation writes
last_actor, last_action, action_time, interaction_count and activated.
Keep script data changes on the runtime copy. Re-enter Play after changing
the authored hierarchy or adding new controllers.

### Focus modes and disambiguated keys

The actor owns the interaction mode. ?interaction_mode? is ?focus? by default
and keeps a single target: the camera leads the ranking, so steering the
camera while focused hands the focus over to another target, the way a
cinematic action game does. The automatic turn is soft. It ignores small
errors and it waits while the player is looking around.

?interaction_mode? set to ?all? lists every reachable interactable in the
prompt. Rows show the target name and the key that triggers it. When two
targets share an action key, the engine assigns a second key from
?interaction_extra_keys? (default ?f,r,q,c,x,z,v?) and the row reads ?E + R?.
A target can pin its own second key with ?extra_key?. The engine never
reuses a movement, jump, run or focus binding for that purpose.
?interaction_max? caps the number of listed rows.

Configure the actor and the targets from the editor, the agent or a script:

???
/game.interaction mode=all max=3
/game.interaction target=Switch key=e extra_key=r
???

Rhai exposes the same contract: ?player_set_interaction_mode?,
?player_set_interaction_max?, ?player_set_interaction_extra_keys?,
?interaction_set_key?, ?interaction_set_extra_key? and
?interaction_candidates?.

### Focus bindings

?focus? accepts a comma separated list of bindings, for example
?mouse:1,pad:1?. The right mouse button and the gamepad left trigger are
separate channels, so a resting trigger can no longer latch the focus on.
The prompt shows the hint that matches the active binding.

## Verification

Run the focused starter_ tests in raf_core and raf_runtime with authorization.
Observe the Hub at the selected scale, check eye and foot motion from two
angles, check moving supports and blocked actions, and measure actual editor
and Player frame times before making performance claims.
