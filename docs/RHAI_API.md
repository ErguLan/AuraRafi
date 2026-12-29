# Rhai API

El catálogo enumera las funciones Rhai registradas e indica cuáles están
disponibles en Play y cuáles en `script.run`. Para consultar firmas,
sobrecargas, dominios y disponibilidad por host, usa el catálogo de solo lectura:

```text
raf command script.api.catalog --json --params '{"query":"nav","domain":"navigation","host":"script.run"}'
raf mcp serve
```

En MCP, la herramienta dedicada es `raf_script_api_catalog`; acepta los filtros
opcionales `query`, `domain` y `host` (`play` o `script.run`, cualquier otro
host se rechaza indicando los valores válidos). `query` se tokeniza y busca por
palabras en nombres, dominios, resúmenes, firmas y ejemplos. Los resultados se
paginan con `cursor` (por defecto `0`) y `limit` (por defecto `16`, máximo
`48`); la respuesta incluye `total`, `returned` y `next_cursor`. Cada resultado
incluye `domain`, `name`, `signatures`, `summary`, `host_availability`,
`docs_path` y, cuando existe, `example`.

## Progress storage

`progress_*` usa el estado de progreso del runtime. `progress_save`,
`progress_load` y `progress_load_backup` encolan solicitudes asíncronas que
debe atender el host; cargar datos los deja staged hasta llamar
`progress_apply_loaded`.

## Navigation

`nav_bake`, `nav_path`, `nav_nearest` y `nav_sample` trabajan sobre la geometría
de la escena. `script.run` provee un host acotado de navegación sobre la copia
de escena que ejecuta; llama `nav_bake` antes de consultar una geometría nueva.

## Crowd agents

`crowd_*` necesita el simulador del host Play. `script.run` no simula agentes de
crowd; el catálogo los marca como no disponibles allí.

## Inventory and grabbing

`inv_*` opera en contenedores de escena; las variantes con `string` resuelven
referencias de entidad. `grab_attach`, `grab_release` y `grab_throw` usan
handles y sockets de entidad. `held_item` lee el objeto sujeto por un holder.

## Inverse kinematics

`set_ik_goal` admite cadena por índice, nombre o unit, y destino por handle o
vector `[x, y, z]`. `clear_ik_goal` limpia todas las cadenas o una cadena
concreta.

## Game UI

`ui_*` usa el estado UI del cliente. Requiere un rol distinto de Server y las
instancias/nodos indicados deben existir cuando la operación los resuelve.

## Environment phase

`environment_phase()` devuelve el índice y nombre localizado de fase, progreso
del día, elevación solar y el indicador de noche. No emite eventos; la detección
de cambios pertenece al tick del runtime.

## Scene entities and transforms

`spawn_entity` devuelve un handle con alcance de runtime. Los setters de
posición y rotación local trabajan en coordenadas del padre; la rotación usa
radianes. `set_color` y `set_color_rgb` aceptan canales enteros de 0 a 255.

## Billboard instances

- `billboard_set_visible(entity, visible)` / `billboard::set_visible(entity, visible)`:
  shows or hides one billboard component without editing its shared asset.
- `billboard_set_tint(entity, [r, g, b, a])` / `billboard::set_tint(entity, tint)`:
  sets the multiplicative RGBA instance tint (channels 0..255).
- `billboard_set_frame(entity, frame)` holds one atlas frame;
  `billboard_clear_frame(entity)` resumes the asset clock.
- `billboard_set_sorting(entity, layer, order)` overrides instance draw order.
- `billboard_set_texture(entity, texture)` replaces the resolved instance texture.
- `get_property(entity, "billboard.visible")` returns the instance flag or `()`.
- `get_property(entity, "billboard.asset")` returns the project-relative
  `.rafbillboard` path or `()`.
- `set_property(entity, "billboard.visible", true)` and
  `set_property(entity, "billboard.tint", [255, 255, 255, 255])` update the
  instance component.

## Runtime materials

`set_material(entity, reference)` carga y valida un documento `.rafmat` del
proyecto (referencia relativa a `assets/`) y lo asigna como override Material v2
de la entidad; requiere project root. `get_material(entity)` devuelve un mapa con
`path`, `name` y todos los parámetros numéricos de
`MaterialAsset::parameter_specs()`; falla si la entidad no tiene material.
`clear_material(entity)` elimina el override.

`set_material_parameter(entity, name, value)` valida el parámetro con
`MaterialAsset::set_parameter` y rechaza nombres, rangos o valores no finitos sin
mutar la escena; si la entidad no tenía material crea uno inline llamado
`Inline`. `set_material_texture(entity, slot, reference)` valida la imagen
contra el proyecto para `base_color`, `metallic_roughness`, `normal`,
`emissive` u `occlusion`. `material_parameters()` expone el esquema (`name`,
`min`, `max`, `default`). `material_list()` recorre el catálogo del proyecto y
devuelve mapas `{ reference, name }`; falla si falta project root.

Las mutaciones usan `SceneGraph::get_mut`, igual que `set_color` y los setters de
transformación: invalidan la caché de render y avanzan `document_revision`, por
lo que el render reproduce el cambio.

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

## RafMind

`mind_emit_stimulus(kind, x, y, z, strength[, radius])` y
`mind_emit_noise(x, y, z, loudness)` encolan `MindCommand::EmitStimulus` para que
el tick de runtime los aplique. El kind debe medir 1..64 bytes; posición,
strength y radius deben ser finitos y radius no negativo. La sobrecarga de cinco
argumentos usa radius `0.0`; `mind_emit_noise` encola kind `"sound"` con
`loudness` como strength y radius `0.0`.

`mind_force_action(entity, action)` encola `ForceAction` para el UUID de la
entidad y `mind_clear(entity)` encola `ClearStimuli`. `mind_state(entity)` no
necesita runtime: lee las variables de escena cuyo nombre empieza por `mind.` y
las convierte en un mapa: `Text` a string, `Number` a number, `Bool` a bool y
`Entity` a UUID string o unit.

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

`motion_play(path)` encola `PlayAsset` para un clip `.rafmotion`.
`motion_tween_entity(entity, property, values, duration, easing)` y
`motion_tween_ui(instance, node, property, values, duration, easing)` encolan
`Tween`: `values` acepta 1..4 números finitos y rellena con `0.0` hasta
`[f32; 4]`; `duration` es finita en `0..=3600`; `easing` acepta `linear`,
`ease_in`, `ease_out`, `ease_in_out`, `step`, `bezier:x1,y1,x2,y2` o
`spring:stiffness,damping,mass`. `motion_stop()` encola `Stop { target: None }`.

`procedural_bind(entity, profile)` encola `BindBody`.
`procedural_reach(entity, chain, target, weight)` y
`procedural_look_at(entity, target, weight)` aceptan un handle de entidad
(objetivo `Some(uuid)` con coordenadas `[0, 0, 0]`) o un array `[x, y, z]`
(objetivo `None`); el peso debe ser finito y se limita a `0..=1`.
`procedural_grip(entity, item, socket)` y `procedural_release(entity, item)`
gestionan grips. `procedural_avoid(entity, target, radius, strength)` encola
una tarea activa con obstáculo o punto; `radius` finito y no negativo,
`strength` finito. `procedural_clear(entity)` limpia capas procedurales y
grips.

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

`session_list()` devuelve un array de mapas con `id`, `name`, `kind`,
`presentation` y `active` desde las sesiones disponibles del runtime.
`session_resolve(name)` busca por nombre de visualización sin distinguir
mayúsculas (recortando espacios) y devuelve el UUID; si no existe falla con
`runtime.session_missing`. `request_session(id)` continúa solicitando la
transición por UUID y `session_status()` devuelve `current`, `status` y
`error`.

`request_quit()` marca `RuntimeServices.quit_requested`; el host del reproductor
consume la bandera tras avanzar el mundo y cierra la sesión de forma ordenada.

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

## Script runtime resilience, shared state, timers and limits

Rhai limits are no longer tuned for toy snippets: 8192 variables, 512 functions,
64 call levels, 128 expression depth, 64 KiB strings, 65536-element arrays,
4096-entry maps and a 1000 ms per-hook wall-time ceiling. Runtime errors and
wall-time overruns are logged once per distinct failure and the script keeps
running on later ticks; they never pause the world or disable sibling scripts.
The default runtime error policy is `DisableScript` (log and continue).

Shared per-runtime state is reachable from helper functions (which cannot see
script variables): `state_set(key, value)`, `state_get(key[, fallback])`,
`state_has(key)`, `state_remove(key)`. Keys are 1..=128 bytes, values use the
event payload bounds and the store holds at most 256 keys per runtime.

Delayed events: `after(delay_seconds, name, value)` schedules an event that is
delivered to `on_event` on the next fixed dispatch once simulation elapsed time
reaches the delay (0..=3600 s, 256 pending timers). `emit_event(name, value)` and
`send_event(entity, name, value)` remain immediate queued events.

```rhai
fn on_event(name, value) {
    if name == "interaction" {
        log(value.name + " -> " + value.action + " (" + value.kind + ")");
        after(1.0, "cooldown_done", #{ target: value.target });
    }
    if name == "cooldown_done" {
        state_set("ready", true);
    }
}
fn on_update(dt) {
    if !state_has("ready") { state_set("ready", false); }
}
```

## Interaction events

When the native proximity interactor applies an action, the runtime emits the
`interaction` event (delivered to `on_event` on the next fixed dispatch) with a
record payload: `actor` (UUID string), `target` (UUID string), `target_id`
(number), `kind`, `name`, `action`, `slot`, `activated` (bool) and `count`
(number). Scripts no longer need to poll the target's `action_time`.

## Physics vector overloads

`set_velocity`, `add_velocity` and `apply_impulse` accept both `[x, y, z]` and
three scalar arguments `(x, y, z)`.
