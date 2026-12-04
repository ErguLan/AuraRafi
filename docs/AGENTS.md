# Reglas por área para agentes

Este documento complementa AGENTS.md y Agent.md. Se aplica solo al área cuyos
`paths:` coinciden con los archivos tocados. Los invariantes globales (i18n,
sin builds sin permiso, CommandBus/undo, evidencia, alcance y ausencia de
competidores) no se repiten aquí.

Formato de cada bloque: `paths:` declara los disparadores; `Reglas:` contiene
solo lo específico del área; `Remisiones:` apunta a los contratos que debes
leer antes de cambiar esa área.

## Game

paths:
- `crates/raf_editor/src/commands/game/**`
- `crates/raf_editor/src/agent_executor/**`
- `crates/raf_editor/src/native_game_runtime.rs`
- `crates/raf_runtime/**`
- `crates/raf_script/**`
- `crates/raf_nodes/**`
- `assets/commands/**`
- `crates/raf_core/locales/*.json`

Reglas:
- Modela el dato y el comando antes de la superficie. Las mutaciones de escena
  entran por `CommandGateway`/`CommandBus` con revisión, diff y undo reales.
- Los scripts deben estar adjuntos a entidades y validados. Un archivo suelto o
  un grafo visual no prueba que el gameplay corra.
- No inventes cámaras, luces, físicas, partículas o efectos no soportados.
- Toda tarea de gameplay adjunta evidencia de runtime; una mutación con `ok` no
  es un playtest.
- Mantén los presupuestos de entidades, operaciones y bytes declarados por el
  comando.

Remisiones: `Agent.md`, `.ai/skills/raf-game-authoring/SKILL.md`,
`.ai/skills/raf-runtime-verify/SKILL.md`, `docs/SCRIPTING_GUIDE.md`,
`docs/NODES_SYSTEM.md`, `docs/COMMANDS.md`.

## Render

paths:
- `crates/raf_render/**`
- `crates/raf_agb/**`
- `crates/raf_editor/src/native_workbench*.rs`
- `crates/raf_editor/src/panels/viewport*`
- `crates/raf_editor/src/terrain_workspace/**`

Reglas:
- `ApiGraphicBasic` es el dueño público. Los backends nativos lo ejecutan; WGPU
  es un backend de compatibilidad controlado, nunca el dueño público.
- No crees un segundo renderer ni dupliques proyección, hit-test o presentación
  entre Game y CAD.
- Cada wrapper nativo reenvía la superficie completa de capacidades del backend
  o documenta explícitamente la omisión.
- No degrades la calidad en silencio para mejorar una métrica. Cámara, luces,
  transformaciones y overlays no entran en la topología retenida del mundo.
- No bloquees el frame principal con disco, decode, `join`, `wait` o uploads
  sobre presupuesto. La evidencia es frame time real p50/p95/p99, no un build.

Remisiones: `.ai/APIGRAPHICBASIC.md`, `docs/RENDERER.md`,
`docs/AGB_MIGRATION.md`, `.ai/roles/render_math.md`,
`.ai/skills/raf-performance-optimization/SKILL.md`.

## UI

paths:
- `crates/raf_ui/**`
- `crates/raf_editor/src/panels/*_surface.rs`
- `crates/raf_editor/src/panels/*_surface_host.rs`
- `crates/raf_editor/src/native_workbench/**`
- `crates/raf_editor/src/native_application/**`
- `crates/raf_editor/src/settings_surface/**`
- `crates/raf_editor/src/studio_surface/**`

Reglas:
- Separa documento `*_surface.rs` y host. La superficie declara nodos, layout,
  claves y acciones tipadas; el host resuelve estado, input y persistencia.
- No hardcodees texto visible. Usa `t("namespace.key", lang)` y actualiza EN/ES.
- Un `Row`/`Column` reserva su extensión principal y su mayor hijo transversal;
  no pintes hijos sobre un contenedor de altura cero.
- Diagnósticos frecuentes como FPS son actualizaciones paint-only; no reconstruyas
  el workbench.
- El movimiento comunica continuidad espacial, respeta reduced motion y no tapa
  un bug de estado.
- Verifica foco, teclado, contraste, layout y recuperación CPU/GPU en la ventana
  real cuando la ejecución esté autorizada.

Remisiones: `docs/RAF_UI.md`, `docs/EDITOR_RAFUI.md`,
`.ai/STUDIO_GRADE_UI.md`, `.ai/CREATIVE_DESIGN_AUTHORSHIP.md`,
`.ai/skills/raf-creative-ui-craftsmanship/SKILL.md`.

## Electronics

paths:
- `crates/raf_electronics/**`
- `crates/raf_editor/src/electronics_controller*`
- `crates/raf_editor/src/native_electronics*.rs`
- `crates/raf_editor/src/native_workbench_electronics*`
- `crates/raf_editor/src/panels/electronics_*`
- `crates/raf_editor/src/panels/pcb_*`

Reglas:
- El modelo vive en `raf_electronics`; la UI no inventa componentes, nets ni
  reglas propias.
- Toda edición de esquemático o PCB pasa por historial/gateway y persiste en el
  documento correspondiente.
- Ejecuta DRC, ERC o simulación cuando el cambio afecte reglas, conectividad o
  valores. No presentes una simulación decorativa.
- Elige conscientemente entre componente built-in, asset `.ron` o hook de
  extensión; no dupliques la librería dentro de una superficie.
- Define el hit-test CAD antes de la presentación y conserva nombres de nets
  intencionales.

Remisiones: `.ai/roles/electronics.md`,
`docs/ELECTRONICS_NATIVE_ARCHITECTURE.md`, `docs/ELECTRONICS_RELIABILITY.md`,
`docs/ELECTRONICS_LAB.md`, `docs/ElectricalSystem.md`.

## Runtime

paths:
- `crates/raf_runtime/**`
- `crates/raf_player/**`
- `crates/raf_script/**`
- `crates/raf_editor/src/native_game_runtime.rs`
- `crates/raf_editor/src/native_attached_executor.rs`
- `crates/raf_core/src/runtime_config.rs`
- `crates/raf_core/src/config.rs`

Reglas:
- El runtime es determinista y avanza a tick fijo. No introduzcas tiempo de
  pared en la simulación, el input o la navegación.
- El runtime nunca escribe el documento de autoría. `runtime.capture` y
  `runtime.state` son lecturas; no cambian la escena ni la revisión.
- `runtime.play`, `runtime.pause`, `runtime.step` y `runtime.stop` requieren
  `confirm=true` y una petición explícita. Headless es el default.
- Un run headless está acotado y no deja proceso persistente; `pause` y `stop`
  solo aplican a un runtime vivo (`headless=false`).
- Todo gameplay se prueba con input tape y evidencia de frames, report y
  estado de gameplay (entidades/variables); una captura estática no prueba
  interacción.
- No inventes fallbacks de cámara, física o input, ni presentes una omisión como
  una capacidad activa.

Remisiones: `.ai/skills/raf-runtime-verify/SKILL.md`, `docs/LOCAL_RUNTIME.md`,
`docs/RUNTIME_SERVICES.md`, `docs/PHYSICS_RUNTIME.md`,
`docs/CAMERA_RUNTIME.md`, `docs/SCRIPT_RUNTIME_PREPARATION.md`.
