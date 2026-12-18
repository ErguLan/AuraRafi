# Rhai API

El catálogo enumera las funciones Rhai registradas e indica cuáles están
disponibles en Play y cuáles en `script.run`. Para consultar firmas,
sobrecargas, dominios y disponibilidad por host, usa el catálogo de solo lectura:

```text
raf command script.api.catalog --json --params '{"query":"nav","domain":"navigation","host":"script.run"}'
raf mcp serve
```

En MCP, la herramienta dedicada es `raf_script_api_catalog`; acepta los filtros
opcionales `query`, `domain` y `host` (`play` o `script.run`). Cada resultado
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
