//! Read-only catalog of Rhai functions registered by the shipped backend.
//!
//! Keep signatures synchronized with `backends/rhai_*_api.rs`. This module is
//! dependency-light so the headless CLI can include the same source without
//! depending on the editor or scripting runtime crate.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy)]
struct ApiEntry {
    domain: &'static str,
    name: &'static str,
    signatures: &'static [&'static str],
    summary: &'static str,
    play: bool,
    script_run: bool,
    docs_path: &'static str,
    example: Option<&'static str>,
}

macro_rules! api {
    (
        $domain:literal,
        $name:literal,
        [$($signature:literal),+ $(,)?],
        $summary:literal,
        $play:expr,
        $script_run:expr,
        $docs_path:literal,
        $example:expr $(,)?
    ) => {
        ApiEntry {
            domain: $domain,
            name: $name,
            signatures: &[$($signature),+],
            summary: $summary,
            play: $play,
            script_run: $script_run,
            docs_path: $docs_path,
            example: $example,
        }
    };
}

const API_ENTRIES: &[ApiEntry] = &[
    api!(
        "progress",
        "progress_set",
        ["progress_set(key: string, value: Dynamic) -> ()"],
        "Write a bounded value into the active progress profile. Progress must be enabled in the runtime settings.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("progress_set(\"coins\", 12);")
    ),
    api!(
        "progress",
        "progress_get",
        ["progress_get(key: string, fallback: Dynamic) -> Dynamic"],
        "Read a value from the active progress profile, returning the supplied fallback when the key is absent.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("let coins = progress_get(\"coins\", 0);")
    ),
    api!(
        "progress",
        "progress_remove",
        ["progress_remove(key: string) -> ()"],
        "Remove one value from the active progress profile.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        None
    ),
    api!(
        "progress",
        "progress_clear",
        ["progress_clear() -> ()"],
        "Clear all current in-memory values in the active progress profile.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        None
    ),
    api!(
        "progress",
        "progress_discard",
        ["progress_discard() -> ()"],
        "Abandon in-memory progress edits without deleting or overwriting a stored slot.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        None
    ),
    api!(
        "progress",
        "progress_profile",
        ["progress_profile(name: string) -> ()"],
        "Select a progress profile. The progress state must be clean and idle before changing profiles.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("progress_profile(\"campaign\");")
    ),
    api!(
        "progress",
        "progress_save",
        ["progress_save(slot: string) -> int"],
        "Queue an asynchronous save request and return its request id; a runtime progress host must process the request.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("let request_id = progress_save(\"checkpoint\");")
    ),
    api!(
        "progress",
        "progress_load",
        ["progress_load(slot: string) -> int"],
        "Queue an asynchronous load request and return its request id. Loading stages data; it does not restore values automatically.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("let request_id = progress_load(\"checkpoint\");")
    ),
    api!(
        "progress",
        "progress_load_backup",
        ["progress_load_backup(slot: string) -> int"],
        "Queue a backup-load request for a progress slot and return its request id.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        None
    ),
    api!(
        "progress",
        "progress_apply_loaded",
        ["progress_apply_loaded() -> ()"],
        "Apply a previously loaded progress document after checking its schema and current runtime state.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("progress_apply_loaded();")
    ),
    api!(
        "progress",
        "progress_loaded_get",
        ["progress_loaded_get(key: string, fallback: Dynamic) -> Dynamic"],
        "Read a key from the staged progress document without applying that document.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("let saved_coins = progress_loaded_get(\"coins\", 0);")
    ),
    api!(
        "progress",
        "progress_status",
        ["progress_status() -> Dynamic"],
        "Return the progress request id, status, error, dirty/busy flags, profile and schema versions.",
        true,
        true,
        "docs/RHAI_API.md#progress-storage",
        Some("let status = progress_status();")
    ),
    api!(
        "navigation",
        "nav_bake",
        [
            "nav_bake() -> Map",
            "nav_bake(cell_size: number, tile_size: number) -> Map"
        ],
        "Bake navigation data from scene geometry. The no-argument overload uses the backend's default cell and tile sizes.",
        true,
        true,
        "docs/RHAI_API.md#navigation",
        Some("let bake = nav_bake(0.4, 16.0);")
    ),
    api!(
        "navigation",
        "nav_path",
        ["nav_path(start_x: number, start_z: number, goal_x: number, goal_z: number) -> Map"],
        "Find a bounded path on the default navigation profile. Call nav_bake first when the host has no current bake.",
        true,
        true,
        "docs/RHAI_API.md#navigation",
        Some("let path = nav_path(0.0, 0.0, 8.0, 4.0);")
    ),
    api!(
        "navigation",
        "nav_nearest",
        [
            "nav_nearest(x: number, z: number) -> Dynamic",
            "nav_nearest(x: number, z: number, max_distance: number) -> Dynamic"
        ],
        "Find the nearest point on the default navigation profile; returns unit when no point is within range.",
        true,
        true,
        "docs/RHAI_API.md#navigation",
        Some("let nearest = nav_nearest(2.0, 3.0, 6.0);")
    ),
    api!(
        "navigation",
        "nav_sample",
        ["nav_sample(x: number, z: number) -> Dynamic"],
        "Sample walkability and position on the default navigation profile; returns unit when there is no sample.",
        true,
        true,
        "docs/RHAI_API.md#navigation",
        Some("let sample = nav_sample(2.0, 3.0);")
    ),
    api!(
        "crowd",
        "crowd_spawn",
        [
            "crowd_spawn(x: number, z: number) -> int",
            "crowd_spawn(x: number, z: number, target_x: number, target_z: number) -> int"
        ],
        "Spawn a crowd agent on the default navigation profile, optionally with an initial target. This simulation is unavailable in script.run.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        Some("let agent = crowd_spawn(0.0, 0.0, 8.0, 0.0);")
    ),
    api!(
        "crowd",
        "crowd_set_target",
        ["crowd_set_target(agent: int, x: number, z: number) -> bool"],
        "Set a crowd agent's target on the default navigation profile. This simulation is unavailable in script.run.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        Some("crowd_set_target(agent, 4.0, 2.0);")
    ),
    api!(
        "crowd",
        "crowd_bind_to_entity",
        ["crowd_bind_to_entity(agent: int, entity: Handle) -> bool"],
        "Bind an existing crowd agent to a scene entity so the runtime drives that entity. Play only.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        Some("crowd_bind_to_entity(agent, guard);")
    ),
    api!(
        "crowd",
        "crowd_spawn_bound",
        ["crowd_spawn_bound(x: number, z: number, target_x: number, target_z: number, entity: Handle) -> int"],
        "Spawn and bind a crowd agent atomically; the host removes the new agent if binding fails. Play only.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        Some("let agent = crowd_spawn_bound(0.0, 0.0, 8.0, 0.0, guard);")
    ),
    api!(
        "crowd",
        "crowd_get_position",
        ["crowd_get_position(agent: int) -> Dynamic"],
        "Return the crowd agent's position as a three-number array, or unit when the agent is missing. Play only.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        None
    ),
    api!(
        "crowd",
        "crowd_get_state",
        ["crowd_get_state(agent: int) -> string"],
        "Return the agent state slug (idle, walking, blocked or arrived); a missing agent returns an empty string. Play only.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        None
    ),
    api!(
        "crowd",
        "crowd_remove",
        ["crowd_remove(agent: int) -> bool"],
        "Remove a crowd agent. Play only.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        None
    ),
    api!(
        "crowd",
        "crowd_set_speed",
        ["crowd_set_speed(agent: int, speed: number) -> bool"],
        "Set an agent speed in the host's accepted range. Play only.",
        true,
        false,
        "docs/RHAI_API.md#crowd-agents",
        Some("crowd_set_speed(agent, 2.0);")
    ),
    api!(
        "inventory",
        "inv_count",
        [
            "inv_count(container: Handle, definition: string) -> int",
            "inv_count(container: string, definition: string) -> int"
        ],
        "Return the count of a definition in an inventory container. The string overload resolves an entity reference.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("let count = inv_count(bag, \"health_potion\");")
    ),
    api!(
        "inventory",
        "inv_has",
        [
            "inv_has(container: Handle, definition: string, count: int) -> bool",
            "inv_has(container: string, definition: string, count: int) -> bool"
        ],
        "Check whether an inventory container has at least the requested count. The string overload resolves an entity reference.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("if inv_has(bag, \"key\", 1) { /* unlock */ }")
    ),
    api!(
        "inventory",
        "inv_add",
        [
            "inv_add(container: Handle, definition: string, count: int) -> int",
            "inv_add(container: Handle, definition: string, count: int, quality: number) -> int",
            "inv_add(container: string, definition: string, count: int) -> int"
        ],
        "Add items and return the accepted count. Only the Handle overload accepts an explicit quality value.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("let added = inv_add(bag, \"health_potion\", 2);")
    ),
    api!(
        "inventory",
        "inv_remove",
        [
            "inv_remove(container: Handle, definition: string, count: int) -> bool",
            "inv_remove(container: string, definition: string, count: int) -> bool"
        ],
        "Remove the requested item count from a container. The string overload resolves an entity reference.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("inv_remove(bag, \"health_potion\", 1);")
    ),
    api!(
        "inventory",
        "inv_transfer",
        [
            "inv_transfer(source: Handle, target: Handle, definition: string, count: int) -> bool",
            "inv_transfer(source: string, target: string, definition: string, count: int) -> bool"
        ],
        "Transfer items between containers atomically. The string overload resolves both entity references.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("inv_transfer(chest, bag, \"key\", 1);")
    ),
    api!(
        "inventory",
        "inv_scan",
        ["inv_scan(barcode: string) -> Dynamic"],
        "Find a registered inventory scan target. Returns a map with entity, definition, count and barcode, or unit when unmatched.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("let hit = inv_scan(\"A-104\");")
    ),
    api!(
        "inventory",
        "inv_total_value",
        [
            "inv_total_value(container: Handle) -> number",
            "inv_total_value(container: string) -> number"
        ],
        "Return the total value of an inventory container. The string overload resolves an entity reference.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("let value = inv_total_value(bag);")
    ),
    api!(
        "inventory",
        "inv_save_progress",
        ["inv_save_progress(container: Handle) -> int"],
        "Save aggregate inventory counts into the active progress state and return the number of stored definitions.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("let saved = inv_save_progress(bag);")
    ),
    api!(
        "inventory",
        "inv_load_counts",
        ["inv_load_counts(container: Handle) -> Map"],
        "Read previously saved aggregate counts as a map keyed by item definition.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("let counts = inv_load_counts(bag);")
    ),
    api!(
        "inventory",
        "inv_apply_counts",
        ["inv_apply_counts(container: Handle, counts: Map) -> ()"],
        "Replace a container's inventory counts from a map whose values are non-negative integers.",
        true,
        true,
        "docs/RHAI_API.md#inventory",
        Some("inv_apply_counts(bag, #{ \"health_potion\": 2 });")
    ),
    api!(
        "grab",
        "grab_attach",
        ["grab_attach(holder: Handle, socket: string, item: Handle) -> ()"],
        "Attach an item to a named socket on a holder, preserving the state needed for a later release.",
        true,
        true,
        "docs/RHAI_API.md#grabbing",
        Some("grab_attach(player, \"right_hand\", item);")
    ),
    api!(
        "grab",
        "grab_release",
        ["grab_release(item: Handle) -> ()"],
        "Release an item attached by grab_attach and restore the captured body state.",
        true,
        true,
        "docs/RHAI_API.md#grabbing",
        Some("grab_release(item);")
    ),
    api!(
        "grab",
        "grab_throw",
        ["grab_throw(item: Handle, velocity: Array, angular_velocity: Array) -> ()"],
        "Release an attached item and apply linear and angular velocity vectors; each vector must contain three numbers.",
        true,
        true,
        "docs/RHAI_API.md#grabbing",
        Some("grab_throw(item, [2.0, 3.0, 0.0], [0.0, 0.5, 0.0]);")
    ),
    api!(
        "grab",
        "held_item",
        ["held_item(holder: Handle) -> Handle"],
        "Return the holder's currently attached item, or an invalid Handle when no item is held.",
        true,
        true,
        "docs/RHAI_API.md#grabbing",
        Some("let item = held_item(player);")
    ),
    api!(
        "ik",
        "set_ik_goal",
        ["set_ik_goal(rig: Handle, chain: Dynamic, target: Dynamic, weight: number) -> ()"],
        "Set an inverse-kinematics goal. Chain accepts an index, name or unit; target accepts a Handle or [x, y, z].",
        true,
        true,
        "docs/RHAI_API.md#inverse-kinematics",
        Some("set_ik_goal(rig, \"LeftArm\", target, 1.0);")
    ),
    api!(
        "ik",
        "clear_ik_goal",
        [
            "clear_ik_goal(rig: Handle) -> ()",
            "clear_ik_goal(rig: Handle, chain: Dynamic) -> ()"
        ],
        "Clear all inverse-kinematics goals on a rig, or clear one chain by index or name.",
        true,
        true,
        "docs/RHAI_API.md#inverse-kinematics",
        Some("clear_ik_goal(rig, \"LeftArm\");")
    ),
    api!(
        "ui",
        "ui_create",
        ["ui_create(instance: string, parent: string, id: string, kind: string) -> UiElement"],
        "Create an element in an existing client UI instance.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("let label = ui_create(\"hud\", \"root\", \"score\", \"label\");")
    ),
    api!(
        "ui",
        "ui_remove",
        ["ui_remove(element: UiElement) -> ()"],
        "Remove a client UI element.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        None
    ),
    api!(
        "ui",
        "ui_rect",
        ["ui_rect(element: UiElement, x: number, y: number, width: number, height: number) -> ()"],
        "Set an element's rectangle in the UI document coordinate space.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_rect(label, 16.0, 16.0, 240.0, 48.0);")
    ),
    api!(
        "ui",
        "ui_present",
        ["ui_present(instance: string, mode: string, target: string) -> ()"],
        "Set an instance presentation mode (screen, camera, plane, surface or billboard) and target.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_present(\"hud\", \"screen\", \"\");")
    ),
    api!(
        "ui",
        "ui_size",
        ["ui_size(instance: string, width: number, height: number) -> ()"],
        "Set the mounted UI instance size in meters.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_size(\"panel\", 1.2, 0.8);")
    ),
    api!(
        "ui",
        "ui_element",
        ["ui_element(instance: string, node: string) -> UiElement"],
        "Resolve a UI document node to a client-scoped UiElement handle.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("let label = ui_element(\"hud\", \"score\");")
    ),
    api!(
        "ui",
        "ui_text",
        ["ui_text(element: UiElement, value: string) -> ()"],
        "Set a UI element's text value.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_text(label, \"Score: 12\");")
    ),
    api!(
        "ui",
        "ui_image",
        ["ui_image(element: UiElement, source: string) -> ()"],
        "Set a UI element's image source.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        None
    ),
    api!(
        "ui",
        "ui_visible",
        ["ui_visible(element: UiElement, visible: bool) -> ()"],
        "Set a UI element's visibility.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_visible(label, true);")
    ),
    api!(
        "ui",
        "ui_enabled",
        ["ui_enabled(element: UiElement, enabled: bool) -> ()"],
        "Set whether a UI element is enabled.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        None
    ),
    api!(
        "ui",
        "ui_show",
        ["ui_show(instance: string, visible: bool) -> ()"],
        "Show or hide a UI instance.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_show(\"hud\", true);")
    ),
    api!(
        "ui",
        "ui_clone",
        ["ui_clone(source: string, instance: string) -> ()"],
        "Clone a UI instance under a new instance id.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_clone(\"menu_template\", \"pause_menu\");")
    ),
    api!(
        "ui",
        "ui_close",
        ["ui_close(instance: string) -> bool"],
        "Close a UI instance and report whether it existed.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("let closed = ui_close(\"pause_menu\");")
    ),
    api!(
        "ui",
        "ui_value",
        ["ui_value(key: string, value: string) -> ()"],
        "Set a string value in the shared client UI value store.",
        true,
        true,
        "docs/RHAI_API.md#game-ui",
        Some("ui_value(\"player_score\", \"12\");")
    ),
    api!(
        "environment",
        "environment_phase",
        ["environment_phase() -> Dynamic"],
        "Return the current environment cycle phase as a record with phase_index, phase_name_key, day_progress, sun_elevation and is_night.",
        true,
        true,
        "docs/RHAI_API.md#environment-phase",
        Some("let phase = environment_phase();")
    ),
    api!(
        "scene",
        "spawn_entity",
        ["spawn_entity(name: string, primitive: string) -> Handle"],
        "Create an entity in the current script scene and return its scoped Handle.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("let marker = spawn_entity(\"Marker\", \"cube\");")
    ),
    api!(
        "scene",
        "set_parent",
        ["set_parent(child: Handle, parent: Handle, keep_world: bool) -> ()"],
        "Reparent a child entity and choose whether to preserve its world transform.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("child.set_parent(parent, true);")
    ),
    api!(
        "scene",
        "set_local_position",
        ["set_local_position(entity: Handle, x: number, y: number, z: number) -> ()"],
        "Set an entity's local position relative to its parent.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("entity.set_local_position(1.0, 0.0, 2.0);")
    ),
    api!(
        "scene",
        "set_local_rotation",
        ["set_local_rotation(entity: Handle, x: number, y: number, z: number) -> ()"],
        "Set an entity's local Euler rotation in radians.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("entity.set_local_rotation(0.0, 1.57, 0.0);")
    ),
    api!(
        "scene",
        "set_scale",
        ["set_scale(entity: Handle, x: number, y: number, z: number) -> ()"],
        "Set an entity's local scale.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("entity.set_scale(1.0, 2.0, 1.0);")
    ),
    api!(
        "scene",
        "set_color",
        ["set_color(entity: Handle, r: int, g: int, b: int, a: int) -> ()"],
        "Set all RGBA color channels as integers in the range 0..=255.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("entity.set_color(240, 80, 32, 255);")
    ),
    api!(
        "scene",
        "set_color_rgb",
        ["set_color_rgb(entity: Handle, r: int, g: int, b: int) -> ()"],
        "Set RGB color channels as integers in the range 0..=255 and preserve full alpha.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("entity.set_color_rgb(240, 80, 32);")
    ),
    api!(
        "scene",
        "set_visible",
        ["set_visible(entity: Handle, visible: bool) -> ()"],
        "Set an entity's visibility.",
        true,
        true,
        "docs/RHAI_API.md#scene-entities-and-transforms",
        Some("entity.set_visible(false);")
    ),
    api!(
        "scene",
        "billboard_set_visible",
        ["billboard_set_visible(entity: Handle, visible: bool) -> ()"],
        "Show or hide one billboard instance without changing its shared asset.",
        true,
        true,
        "docs/BILLBOARD_SYSTEM.md#inspector-and-scripting",
        Some("billboard_set_visible(entity, false);")
    ),
    api!(
        "scene",
        "billboard_set_tint",
        ["billboard_set_tint(entity: Handle, tint: [int; 4]) -> ()"],
        "Set the multiplicative RGBA tint of one billboard instance.",
        true,
        true,
        "docs/BILLBOARD_SYSTEM.md#inspector-and-scripting",
        Some("billboard_set_tint(entity, [255, 180, 120, 255]);")
    ),
    api!(
        "scene",
        "billboard_set_frame",
        ["billboard_set_frame(entity: Handle, frame: int) -> ()"],
        "Hold one atlas frame on a billboard instance.",
        true,
        true,
        "docs/BILLBOARD_SYSTEM.md#inspector-and-scripting",
        Some("billboard_set_frame(entity, 2);")
    ),
    api!(
        "scene",
        "billboard_clear_frame",
        ["billboard_clear_frame(entity: Handle) -> ()"],
        "Resume the billboard asset flipbook clock.",
        true,
        true,
        "docs/BILLBOARD_SYSTEM.md#inspector-and-scripting",
        Some("billboard_clear_frame(entity);")
    ),
    api!(
        "scene",
        "billboard_set_sorting",
        ["billboard_set_sorting(entity: Handle, layer: int, order: int) -> ()"],
        "Override billboard draw order for one instance.",
        true,
        true,
        "docs/BILLBOARD_SYSTEM.md#inspector-and-scripting",
        Some("billboard_set_sorting(entity, 1, 10);")
    ),
    api!(
        "scene",
        "billboard_set_texture",
        ["billboard_set_texture(entity: Handle, texture: string) -> ()"],
        "Replace the resolved billboard texture of one instance.",
        true,
        true,
        "docs/BILLBOARD_SYSTEM.md#inspector-and-scripting",
        Some("billboard_set_texture(entity, \"textures/npc.png\");")
    ),
    api!(
        "material",
        "set_material",
        ["set_material(entity: Handle, reference: string) -> ()"],
        "Bind a project .rafmat document to an entity and replace its Material v2 override. The reference is normalized relative to the project assets root and requires a project root.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("set_material(get_node(\"Crate\"), \"materials/oak.rafmat\");")
    ),
    api!(
        "material",
        "get_material",
        ["get_material(entity: Handle) -> Map"],
        "Return a map with path, name and every numeric MaterialAsset parameter for the entity material override, or fail when the entity has no material.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("let info = get_material(get_node(\"Crate\"));")
    ),
    api!(
        "material",
        "clear_material",
        ["clear_material(entity: Handle) -> ()"],
        "Remove the Material v2 override from an entity and return to the legacy color and base-color texture path.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("clear_material(get_node(\"Crate\"));")
    ),
    api!(
        "material",
        "set_material_parameter",
        ["set_material_parameter(entity: Handle, name: string, value: number) -> ()"],
        "Set one scalar material parameter by schema name. Invalid names or values are rejected without mutating the entity. Creates an inline material named Inline when the entity has no material.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("set_material_parameter(get_node(\"Crate\"), \"roughness\", 0.75);")
    ),
    api!(
        "material",
        "material_parameters",
        ["material_parameters() -> Array"],
        "Return the scalar material parameter schema as an array of maps with name, min, max and default values.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("let schema = material_parameters();")
    ),
    api!(
        "material",
        "material_list",
        ["material_list() -> Array"],
        "List validated .rafmat documents from the project material catalog as an array of maps with reference and name. Requires a project root.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("let materials = material_list();")
    ),
    api!(
        "material",
        "set_material_texture",
        ["set_material_texture(entity: Handle, slot: string, reference: string) -> ()"],
        "Validate a project texture image for one slot (base_color, metallic_roughness, normal, emissive or occlusion) and assign it to the entity material. Creates an inline material when absent and requires a project root.",
        true,
        true,
        "docs/RHAI_API.md#runtime-materials",
        Some("set_material_texture(get_node(\"Crate\"), \"base_color\", \"textures/oak.png\");")
    ),
    api!(
        "mind",
        "mind_emit_stimulus",
        [
            "mind_emit_stimulus(kind: string, x: number, y: number, z: number, strength: number) -> ()",
            "mind_emit_stimulus(kind: string, x: number, y: number, z: number, strength: number, radius: number) -> ()"
        ],
        "Queue a spatial stimulus for the RafMind runtime. Kind must be 1..64 bytes, coordinates and strength must be finite, and radius must be finite and non-negative; the five-argument form uses radius zero.",
        true,
        true,
        "docs/RHAI_API.md#rafmind",
        Some("mind_emit_stimulus(\"sound\", 0.0, 1.0, 2.0, 0.8, 12.0);")
    ),
    api!(
        "mind",
        "mind_emit_noise",
        ["mind_emit_noise(x: number, y: number, z: number, loudness: number) -> ()"],
        "Queue a sound stimulus for the RafMind runtime with the supplied loudness as strength and radius zero.",
        true,
        true,
        "docs/RHAI_API.md#rafmind",
        Some("mind_emit_noise(0.0, 1.0, 2.0, 0.8);")
    ),
    api!(
        "mind",
        "mind_force_action",
        ["mind_force_action(entity: Handle, action: string) -> ()"],
        "Queue a forced RafMind action for one actor entity, bypassing utility selection and cooldown in the runtime.",
        true,
        true,
        "docs/RHAI_API.md#rafmind",
        Some("mind_force_action(get_node(\"Guard\"), \"investigate\");")
    ),
    api!(
        "mind",
        "mind_clear",
        ["mind_clear(entity: Handle) -> ()"],
        "Queue a command that clears pending stimuli for one RafMind actor entity.",
        true,
        true,
        "docs/RHAI_API.md#rafmind",
        Some("mind_clear(get_node(\"Guard\"));")
    ),
    api!(
        "mind",
        "mind_state",
        ["mind_state(entity: Handle) -> Map"],
        "Read scene variables whose names start with \"mind.\" into a map; Text becomes string, Number becomes number, Bool becomes bool and Entity becomes a UUID string or unit.",
        true,
        true,
        "docs/RHAI_API.md#rafmind",
        Some("let state = mind_state(get_node(\"Guard\"));")
    ),
    api!(
        "motion",
        "motion_play",
        ["motion_play(path: string) -> ()"],
        "Queue playback of a project .rafmotion clip for the RafMotion runtime.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("motion_play(\"motions/door.rafmotion\");")
    ),
    api!(
        "motion",
        "motion_tween_entity",
        ["motion_tween_entity(entity: Handle, property: string, values: Array, duration: number, easing: string) -> ()"],
        "Queue an entity property tween. Values accept 1..4 finite numbers padded with zeros to four components; easing accepts linear, ease_in, ease_out, ease_in_out, step, bezier:x1,y1,x2,y2 or spring:stiffness,damping,mass.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("motion_tween_entity(get_node(\"Door\"), \"position\", [1.0, 2.0, 0.0], 0.8, \"ease_in_out\");")
    ),
    api!(
        "motion",
        "motion_tween_ui",
        ["motion_tween_ui(instance: string, node: string, property: string, values: Array, duration: number, easing: string) -> ()"],
        "Queue a RafUI node property tween with the same value padding and easing syntax as entity tweens.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("motion_tween_ui(\"hud\", \"panel\", \"opacity\", [0.0], 0.25, \"linear\");")
    ),
    api!(
        "motion",
        "motion_stop",
        ["motion_stop() -> ()"],
        "Queue a stop command clearing every timeline and tween in the RafMotion runtime.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("motion_stop();")
    ),
    api!(
        "procedural",
        "procedural_bind",
        ["procedural_bind(entity: Handle, profile: string) -> ()"],
        "Queue binding of a project .rafbody procedural body profile to an actor entity.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_bind(get_node(\"Hero\"), \"bodies/hero.rafbody\");")
    ),
    api!(
        "procedural",
        "procedural_reach",
        ["procedural_reach(entity: Handle, chain: string, target: Dynamic, weight: number) -> ()"],
        "Queue a procedural reach task on one body chain. Target is an entity handle or [x, y, z]; an entity target stores zeroed coordinates. Weight must be finite and is clamped to 0..1.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_reach(hero, \"RightArm\", get_node(\"Target\"), 1.0);")
    ),
    api!(
        "procedural",
        "procedural_look_at",
        ["procedural_look_at(entity: Handle, target: Dynamic, weight: number) -> ()"],
        "Queue a procedural look-at task. Target is an entity handle or [x, y, z], and weight must be finite and is clamped to 0..1.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_look_at(hero, get_node(\"Focus\"), 0.75);")
    ),
    api!(
        "procedural",
        "procedural_grip",
        ["procedural_grip(entity: Handle, item: Handle, socket: string) -> ()"],
        "Queue attachment of an item entity to a named grip socket on the actor body profile.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_grip(hero, get_node(\"Key\"), \"hand\");")
    ),
    api!(
        "procedural",
        "procedural_release",
        ["procedural_release(entity: Handle, item: Handle) -> ()"],
        "Queue release of an item held by an actor body profile.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_release(hero, get_node(\"Key\"));")
    ),
    api!(
        "procedural",
        "procedural_avoid",
        ["procedural_avoid(entity: Handle, target: Dynamic, radius: number, strength: number) -> ()"],
        "Queue an active avoidance task. Target is an obstacle entity handle or [x, y, z]; radius must be finite and non-negative and strength must be finite.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_avoid(hero, [0.0, 0.0, 2.0], 1.5, 1.0);")
    ),
    api!(
        "procedural",
        "procedural_clear",
        ["procedural_clear(entity: Handle) -> ()"],
        "Queue a clear command removing every procedural task and grip from an actor body profile.",
        true,
        true,
        "docs/RHAI_API.md#rafmotion-and-procedural",
        Some("procedural_clear(hero);")
    ),
    api!(
        "session",
        "request_quit",
        ["request_quit() -> ()"],
        "Mark the runtime quit flag so the player host can stop the session cleanly after advancing the world.",
        true,
        true,
        "docs/RHAI_API.md#sessions-and-quit",
        Some("request_quit();")
    ),
    api!(
        "session",
        "session_list",
        ["session_list() -> Array"],
        "List runtime sessions as an array of maps with id, name, kind, presentation and active fields.",
        true,
        true,
        "docs/RHAI_API.md#sessions-and-quit",
        Some("let sessions = session_list();")
    ),
    api!(
        "session",
        "session_resolve",
        ["session_resolve(name: string) -> string"],
        "Resolve a session display name case-insensitively to its runtime session ID. Fails with runtime.session_missing when no session matches.",
        true,
        true,
        "docs/RHAI_API.md#sessions-and-quit",
        Some("let menu = session_resolve(\"Menu\");")
    ),
    api!(
        "session",
        "request_session",
        ["request_session(id: string) -> ()"],
        "Request a runtime session transition by session UUID. Rejects nil IDs and busy transitions.",
        true,
        true,
        "docs/RHAI_API.md#sessions-and-quit",
        Some("request_session(session_resolve(\"Menu\"));")
    ),
    api!(
        "session",
        "session_status",
        ["session_status() -> Dynamic"],
        "Return the current session ID, transition status and transition error as a map.",
        true,
        true,
        "docs/RHAI_API.md#sessions-and-quit",
        Some("let status = session_status();")
    ),
];

/// Valid values for the `host` filter. Any other value is rejected by the
/// command handler instead of silently returning zero functions.
pub const VALID_HOSTS: &[&str] = &["play", "script.run"];

/// Search the registered Rhai API without loading a project or scene.
///
/// This compatibility entry point returns the complete result set. Tool and
/// command callers use [`search_page`] when they want explicit cursor/limit
/// pagination; omitting limit returns every match.
pub fn search(query: Option<&str>, domain: Option<&str>, host: Option<&str>) -> Value {
    search_page(query, domain, host, 0, 0)
}

/// Tokenized, paginated search over the registered Rhai API.
///
/// `limit == 0` returns every match (used by the library compatibility entry
/// point and existing callers). A positive limit is honored as given.
pub fn search_page(
    query: Option<&str>,
    domain: Option<&str>,
    host: Option<&str>,
    cursor: usize,
    limit: usize,
) -> Value {
    let query = normalize_filter(query);
    let domain = normalize_filter(domain);
    let host = normalize_filter(host);
    let terms = query.as_deref().map(search_terms).unwrap_or_default();
    let host_valid = host
        .as_deref()
        .is_none_or(|filter| VALID_HOSTS.contains(&filter));
    let limit = if limit == 0 { usize::MAX } else { limit };

    let mut matches: Vec<(usize, &ApiEntry)> = API_ENTRIES
        .iter()
        .filter(|entry| {
            domain
                .as_deref()
                .is_none_or(|filter| entry.domain.eq_ignore_ascii_case(filter))
        })
        .filter(|entry| {
            let Some(filter) = host.as_deref() else {
                return true;
            };
            if !host_valid {
                return false;
            }
            match filter {
                "play" => entry.play,
                "script.run" => entry.script_run,
                _ => false,
            }
        })
        .filter_map(|entry| {
            if terms.is_empty() {
                return Some((0, entry));
            }
            let matched = terms
                .iter()
                .filter(|term| entry_matches_term(entry, term))
                .count();
            (matched > 0).then_some((matched, entry))
        })
        .collect();
    if !terms.is_empty() {
        matches.sort_by(|left, right| right.0.cmp(&left.0));
    }
    let total = matches.len();
    let cursor = cursor.min(total);
    let page: Vec<Value> = matches
        .into_iter()
        .skip(cursor)
        .take(limit)
        .map(|(_, entry)| {
            let mut value = json!({
                "domain": entry.domain,
                "name": entry.name,
                "signatures": entry.signatures,
                "summary": entry.summary,
                "host_availability": {
                    "play": entry.play,
                    "script.run": entry.script_run
                },
                "docs_path": entry.docs_path
            });
            if let Some(example) = entry.example {
                value["example"] = json!(example);
            }
            value
        })
        .collect();
    let returned = page.len();
    let next_cursor = (cursor.saturating_add(returned) < total).then_some(cursor + returned);
    let page_limit = if limit == usize::MAX { total } else { limit };

    json!({
        "version": 1,
        "filters": {
            "query": query,
            "domain": domain,
            "host": host,
            "host_valid": host_valid,
            "valid_hosts": VALID_HOSTS,
        },
        "total": total,
        "count": total,
        "returned": returned,
        "cursor": cursor,
        "limit": page_limit,
        "next_cursor": next_cursor,
        "functions": page
    })
}

fn entry_matches_term(entry: &ApiEntry, term: &str) -> bool {
    let normalized = term.replace('_', " ");
    entry.name.to_ascii_lowercase().contains(term)
        || entry
            .name
            .to_ascii_lowercase()
            .contains(&term.replace('-', "_"))
        || entry.domain.to_ascii_lowercase().contains(term)
        || entry.summary.to_ascii_lowercase().contains(term)
        || entry.summary.to_ascii_lowercase().contains(&normalized)
        || entry.docs_path.to_ascii_lowercase().contains(term)
        || entry
            .signatures
            .iter()
            .any(|signature| signature.to_ascii_lowercase().contains(term))
        || entry
            .example
            .is_some_and(|example| example.to_ascii_lowercase().contains(term))
}

fn search_terms(query: &str) -> Vec<String> {
    const STOP_WORDS: &[&str] = &[
        "a", "an", "and", "any", "are", "can", "de", "del", "el", "en", "for", "how", "i", "in",
        "is", "la", "las", "los", "me", "of", "on", "or", "para", "por", "que", "show", "the",
        "to", "un", "una", "use", "with", "y",
    ];
    query
        .split(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    ',' | ';' | ':' | '?' | '!' | '(' | ')' | '/' | '|'
                )
        })
        .map(|term| {
            term.trim_matches(|character: char| {
                !character.is_ascii_alphanumeric() && character != '_' && character != '.'
            })
        })
        .filter(|term| !term.is_empty() && !STOP_WORDS.contains(term))
        .map(str::to_string)
        .collect()
}

fn normalize_filter(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::search;
    use serde_json::Value;

    fn names(result: &Value) -> Vec<&str> {
        result["functions"]
            .as_array()
            .expect("catalog functions array")
            .iter()
            .map(|entry| entry["name"].as_str().expect("function name"))
            .collect()
    }

    #[test]
    fn search_filters_by_query_domain_and_host() {
        let nav = search(Some("nav_"), Some("navigation"), Some("script.run"));
        assert!(names(&nav).contains(&"nav_path"));
        assert!(names(&nav).iter().all(|name| name.starts_with("nav_")));

        let crowd = search(Some("crowd"), Some("crowd"), Some("script.run"));
        assert_eq!(crowd["count"], 0);

        let play_crowd = search(Some("crowd_spawn"), Some("crowd"), Some("play"));
        assert!(names(&play_crowd).contains(&"crowd_spawn"));
    }

    #[test]
    fn catalog_contains_required_backend_registered_apis_and_signatures() {
        let all = search(None, None, None);
        for required in [
            "progress_set",
            "progress_load_backup",
            "nav_bake",
            "nav_nearest",
            "crowd_spawn_bound",
            "inv_transfer",
            "grab_throw",
            "set_ik_goal",
            "ui_present",
            "environment_phase",
            "spawn_entity",
            "set_parent",
            "set_local_position",
            "set_local_rotation",
            "set_scale",
            "set_color",
            "set_visible",
        ] {
            assert!(names(&all).contains(&required), "missing {required}");
        }
        let nav_bake = all["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "nav_bake")
            .unwrap();
        assert_eq!(nav_bake["signatures"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn catalog_contains_material_mind_motion_procedural_and_session_apis() {
        let all = search(None, None, None);
        for (domain, name) in [
            ("material", "set_material"),
            ("material", "get_material"),
            ("material", "clear_material"),
            ("material", "set_material_parameter"),
            ("material", "material_parameters"),
            ("material", "material_list"),
            ("material", "set_material_texture"),
            ("mind", "mind_emit_stimulus"),
            ("mind", "mind_emit_noise"),
            ("mind", "mind_force_action"),
            ("mind", "mind_clear"),
            ("mind", "mind_state"),
            ("motion", "motion_play"),
            ("motion", "motion_tween_entity"),
            ("motion", "motion_tween_ui"),
            ("motion", "motion_stop"),
            ("procedural", "procedural_bind"),
            ("procedural", "procedural_reach"),
            ("procedural", "procedural_look_at"),
            ("procedural", "procedural_grip"),
            ("procedural", "procedural_release"),
            ("procedural", "procedural_avoid"),
            ("procedural", "procedural_clear"),
            ("session", "request_quit"),
            ("session", "session_list"),
            ("session", "session_resolve"),
            ("session", "request_session"),
            ("session", "session_status"),
        ] {
            let entry = all["functions"]
                .as_array()
                .expect("catalog functions array")
                .iter()
                .find(|entry| entry["name"] == name && entry["domain"] == domain)
                .unwrap_or_else(|| panic!("missing {domain}.{name}"));
            assert_eq!(entry["host_availability"]["play"], true);
            assert_eq!(entry["host_availability"]["script.run"], true);
            assert!(entry["docs_path"]
                .as_str()
                .expect("docs path")
                .starts_with("docs/RHAI_API.md#"));
        }
        let stimulus = all["functions"]
            .as_array()
            .expect("catalog functions array")
            .iter()
            .find(|entry| entry["name"] == "mind_emit_stimulus")
            .unwrap();
        assert_eq!(stimulus["signatures"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn paginated_search_reports_cursor_and_bounds() {
        let first = super::search_page(None, None, None, 0, 8);
        assert_eq!(first["returned"], 8);
        assert_eq!(first["total"], 93);
        assert_eq!(first["next_cursor"], 8);
        let last = super::search_page(None, None, None, 88, 8);
        assert_eq!(last["returned"], 5);
        assert!(last["next_cursor"].is_null());
        let page = super::search_page(Some("nav path"), None, None, 0, 16);
        assert!(page["total"].as_u64().unwrap() >= 1);
        assert!(page["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "nav_path"));
    }

    #[test]
    fn unknown_host_is_reported_without_silent_broadening() {
        let result = super::search_page(None, None, Some("editor"), 0, 16);
        assert_eq!(result["total"], 0);
        assert_eq!(result["filters"]["host_valid"], false);
        assert_eq!(
            result["filters"]["valid_hosts"],
            serde_json::json!(["play", "script.run"])
        );
    }
}
