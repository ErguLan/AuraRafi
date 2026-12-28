# AGENTS.md — Entrada estándar para agentes

El registro completo de AuraRafi vive en Agent.md; léelo para reglas profundas. El contrato del agente interno vive en crates/raf_ai/AGENT.md.

AuraRafi es el motor y editor de escritorio de Yoll. Este archivo es el punto de entrada para cualquier agente que trabaje en el repositorio; no sustituye los dos contratos anteriores.

`Agent.md` y `crates/raf_ai/AGENT.md` son de solo lectura para agentes: no los reescribas ni los reemplaces; solo añade un puntero mínimo si una instrucción explícita lo pide.

## Harness capability contract

El harness del agente nativo no impone techos artificiales por defecto: sin
límite de turnos, llamadas ni cantidad de herramientas, sin truncado de
resultados ni de historial, sin presupuesto de autoría de escena ni recorte de
contrato. Los límites opcionales viven en Ajustes > AI Providers > Agente >
Límites del harness (avanzado), todos desactivados o sin tope por defecto.

- **Active es el modo por defecto.** Inspect y Plan aplican solo si el usuario
  los elige explícitamente.
- **Capacidad máxima:** el agente recibe todas las herramientas de su tipo de
  proyecto y todo el detalle necesario para completar el alcance AAA. No debe
  detenerse antes por economía de tokens, brevedad o presupuestos supuestos.
- **Sin truncado silencioso:** los datos estructurados, propiedades de escena,
  avisos, capturas y resultados de comandos llegan completos salvo que el
  usuario active un presupuesto opcional. Las tools de observación son bajo
  demanda: identidad/navegación compacta por defecto y parámetros explícitos por
  llamada (`detail=full`, `include_items=true`, `include_scripts=true`,
  `limit`, `scene_inspect`) para pedir más detalle.
- **Verificar es recomendación, no gate artificial:** capturas de runtime,
  revisión visual y auditoría de cierre siguen disponibles; los gates estrictos
  son opcionales y están desactivados por defecto.
- Los únicos límites reales son los físicos del proveedor/modelo y los del
  dominio del motor. Se reportan exactamente; nunca se inventan resultados ni se
  encoge el trabajo en silencio.

## Identidad y promesa

AuraRafi reúne creación de juegos, diseño electrónico, render, UI y herramientas
de autoría en una sola aplicación de escritorio. La promesa es simple al
comenzar, potente al profundizar: superficies claras, comandos verificables y
complejidad progresiva sin recortar capacidades reales.

Trabaja sobre el proyecto abierto y su estado real. Si una capacidad no existe,
dilo y ofrece la ruta verificable; no la simules.

## Invariantes

1. **No inventes.** No afirmes haber ejecutado un comando, visto una captura,
   guardado un archivo o medido un frame sin la respuesta o el artefacto real.
2. **i18n obligatorio.** Todo texto visible se registra con
   `t("namespace.key", lang)` y existe en `crates/raf_core/locales/en.json` y
   `crates/raf_core/locales/es.json`. Nunca uses condicionales de idioma ni
   strings duplicados en Rust.
3. **Sin builds ni tests sin permiso.** No ejecutes `cargo build`, `check` o
   `test`, ni crees directorios `target*`, salvo autorización explícita. La
   única salida válida es `target_gnu/`; una build aislada autorizada usa
   `CARGO_TARGET_DIR` fuera del repo.
4. **Undo y transacción.** Las mutaciones de escena, CAD o documentos pasan por
   `CommandBus`/`CommandGateway` o por una transacción con snapshot. No mutiles
   estado global en silencio ni inventes un `undo_token`.
5. **Evidencia antes que afirmaciones.** Una mutación devuelve revisión,
   diff/verificación y token cuando corresponde. Un `ok` no prueba que la escena
   se vea o juegue como se pidió.
6. **Alcance estricto.** No corrijas errores, warnings o tests ajenos a la
   tarea. Otros agentes pueden estar trabajando en paralelo.
7. **Sin competidores.** No menciones software, motores o empresas competidoras
   en código, comentarios, docs, commits ni prompts.
8. **Una pasada completa.** Entrega la solución completa y coherente; no dividas
   el trabajo en fases ni dejes ramas a medio conectar.
9. **Documentación canónica, sin .md sueltos.** No crees archivos `.md` nuevos
   para tareas, hallazgos, planes, estados o notas temporales: actualiza el
   documento canónico existente (índice en `docs/README.md`). Crea un `.md`
   nuevo solo cuando sea un contrato o guía durable no cubierto por otro doc,
   con justificación, y regístralo en `docs/README.md`; nada de `TEMP*`, logs
   fechados ni notas por tarea en docs trackeados. El historial va en
   `CHANGELOG.md` y git.

## Comandos reales

Dentro del editor, el agente nativo usa las tools `scene_*`, `script_*`,
`runtime_*`, `*_manage`, `capabilities_*` y `viewport_capture`; no lanza
`raf` como subproceso. Los comandos siguientes son el contrato del CLI/MCP y
del trabajo externo, y comparten el mismo kernel de comandos.

El binario es `raf` (por ejemplo `target_gnu/debug/raf.exe` en una build local
autorizada).

```text
raf doctor --json
raf editors --json
raf editors --wait
raf attach status --json
raf attach capabilities --json
raf attach command engine.status --json
raf attach command runtime.state --json --params '{}'
raf attach command runtime.capture --json --params '{"frames":10,"width":640,"height":360}'
raf attach command runtime.play --confirm --json --params '{"frames":30}'
raf attach command runtime.pause --confirm --json --params '{"headless":false}'
raf attach command runtime.stop --confirm --json --params '{"headless":false}'
```

`raf editors` lista proyectos y editores vivos. `raf attach` usa el único editor
vivo cuando hay exactamente uno; con varios, pasa `--project PATH`. Las
mutaciones adjuntas aceptan `--dry-run`, `--confirm`, `--expected-revision N` y
`--idempotency-key KEY`.

`runtime.state` y `runtime.capture` son lecturas: no escriben la escena.
`runtime.play`, `runtime.pause`, `runtime.step` y `runtime.stop` controlan
ejecución, requieren `confirm=true` y, por defecto, usan un player headless
acotado. Un run headless no es un proceso persistente: `pause` y `stop` solo
aplican a un runtime vivo (`headless=false`).

## Mapa del repositorio

| Ruta | Responsabilidad |
| :--- | :--- |
| `crates/raf_core` | Modelo de escena, comandos, transacciones, proyecto, ajustes, locales y configuración de runtime. |
| `crates/raf_editor` | Editor nativo, workbench, paneles, executor adjunto y executor del agente. |
| `crates/raf_render`, `crates/raf_agb` | `ApiGraphicBasic`, backend nativo, escena, terreno y presentación. |
| `crates/raf_ui` | Documentos RafUI, layout, interacción, accesibilidad y movimiento. |
| `crates/raf_runtime`, `crates/raf_player` | Tick fijo, física, navegación, player nativo y captura headless. |
| `crates/raf_script`, `crates/raf_nodes` | Host Rhai, APIs de gameplay y grafos de nodos. |
| `crates/raf_electronics` | Esquemático, PCB, DRC, simulación, netlist y exportación. |
| `crates/raf_ai`, `crates/raf_cli` | Runtime del agente, cliente de proveedor, CLI y adaptador MCP. |
| `docs` | Contratos vivos: `RENDERER.md`, `RAF_UI.md`, `EDITOR_RAFUI.md`, `RUNTIME_SERVICES.md`, `LOCAL_RUNTIME.md`, `SCRIPTING_GUIDE.md`, `ELECTRONICS_*.md`. |
| `.ai` | Skills, roles, decisiones y reglas profundas. |
| `assets`, `crates/raf_core/locales` | Recursos del editor y traducciones EN/ES. |

## Cómo verificar

1. **Estático.** Revisa imports, contratos, límites y el diff. No compiles sin
   permiso; si el usuario lo autoriza, ejecuta solo la comprobación mínima al
   final y reporta su resultado real.
2. **Adjunto.** Ejecuta `raf editors` y `engine.status`; guarda `project.path`,
   `session`, `entity_count` y `revision`. Toda mutación usa preview y
   `expected_revision`.
3. **Runtime.** Para gameplay, lee `runtime.state`, ejecuta una captura headless
   con input tape y, si la tarea lo pide, un playtest con `runtime.play` y
   `confirm=true`. Revisa `report.json`, el estado de gameplay (entidades y
   variables) y los frames.
4. **Visual.** Inspecciona capturas reales antes de afirmar que la escena se ve
   bien. Si no puedes recibir imágenes, entrega rutas y hashes sin fingir una
   revisión visual.
5. **Cierre.** Tras una lectura de runtime, comprueba que `revision` y
   `entity_count` no cambiaron. Reporta qué se verificó, qué no y qué limitación
   queda.

La receta completa de evidencia está en
`.ai/skills/raf-runtime-verify/SKILL.md`; no la dupliques en la respuesta.

## Skills cargables

El índice está en `.ai/skills/index.json`. Declara triggers, presupuesto
(skills cargadas y tokens de cuerpo combinados), referencias y conflictos.
Carga solo la skill que corresponda a la tarea:

- `raf-game-authoring`: inspeccionar, previsualizar, crear y validar escenas y
  scripts de Game. Path: `.ai/skills/raf-game-authoring/SKILL.md`.
- `raf-runtime-verify`: probar el runtime con estado, captura headless, input
  tape y criterios de pass/fail. Path: `.ai/skills/raf-runtime-verify/SKILL.md`.
- `raf-creative-ui-craftsmanship`: diseñar superficies, canvas y herramientas
  táctiles de RafUI. Path: `.ai/skills/raf-creative-ui-craftsmanship/SKILL.md`.
- `raf-performance-optimization`: diagnosticar frame time, stutter, uploads y
  reconstrucciones con evidencia real. Path:
  `.ai/skills/raf-performance-optimization/SKILL.md`.

Electronics, nodes y viewport todavía no tienen una skill cargable propia; usa
las reglas de `docs/AGENTS.md` y sus contratos de área.

No inventes rutas de skills que no existan. Las reglas por área y sus `paths:`
están en `docs/AGENTS.md`. Para reglas profundas, vuelve a `Agent.md` y
`crates/raf_ai/AGENT.md`.
