# Skills — Catálogo de skills y playbooks para IA

Este archivo es el catálogo legible para humanos de `.ai/skills/`. El índice
machine-readable es [`.ai/skills/index.json`](index.json); ambos deben listar las
mismas skills cargables. Este archivo no inventa una arquitectura paralela: cada
flujo respeta `Agent.md`, `.ai/SYSTEM_TRUTH.md`, `.ai/instructions.md` y las
fronteras del código activo.

Antes de implementar, inspecciona el código real y confirma que la ruta sigue
vigente. Las rutas retiradas o históricas no deben reactivarse copiando una guía
vieja. El índice general de documentación está en `docs/README.md` y el mapa de
arquitectura en `docs/ARCHITECTURE_MAP.md`.

## Skills cargables

Cada una vive en su propio `SKILL.md` y se invoca por su `id`:

| Skill | Cuándo usarla | Archivo |
| :--- | :--- | :--- |
| `raf-game-authoring` | Inspeccionar, crear, modificar o validar escenas, entidades, luces y scripts Rhai a través de la consola, editor adjunto, CLI o MCP. | [raf-game-authoring/SKILL.md](raf-game-authoring/SKILL.md) |
| `raf-runtime-verify` | Probar gameplay con estado de runtime, input tape, frames capturados, reporte y veredicto pass/fail. | [raf-runtime-verify/SKILL.md](raf-runtime-verify/SKILL.md) |
| `raf-performance-optimization` | Diagnosticar y corregir caídas de FPS, frame time, tirones, uploads, rebuilds de packet retenido y reenvío de UI con evidencia real. | [raf-performance-optimization/SKILL.md](raf-performance-optimization/SKILL.md) |
| `raf-memory-optimization` | Diagnosticar memoria CPU/GPU, presupuestos de VRAM, caches, lifetimes, undo, atlas de UI, leaks y congelamientos. | [raf-memory-optimization/SKILL.md](raf-memory-optimization/SKILL.md) |
| `raf-creative-ui-craftsmanship` | Diseñar e implementar superficies, paneles, herramientas y canvas de RafUI con calidad de instrumento de escritorio. | [raf-creative-ui-craftsmanship/SKILL.md](raf-creative-ui-craftsmanship/SKILL.md) |
| `new-features` | Crear o modificar una feature completa de AuraRafi (asset, componente, render, sistema, UI, runtime) desde un pedido corto, siguiendo `Agent.md`. | [new-features/SKILL.md](new-features/SKILL.md) |

`frontend-design-ui-ux` es una skill externa de método visual; no reemplaza los
defaults de `.ai/STUDIO_GRADE_UI.md` ni las fronteras nativas de RafUI, y no
obliga a usar React, CSS ni delegación externa. Para trabajo de RafUI, conservar
la división `*_surface.rs` / host / dominio y validar la ventana real además de
los checks de código.

`raf-creative-ui-craftsmanship` también existe como espejo exacto en
`.agents/skills/raf-creative-ui-craftsmanship/` para descubrimiento de OpenCode;
edita ambos y verifica que sus hashes coincidan. Las skills del Agent nativo
viven aparte en `crates/raf_ai/agent_contract/skills/` (contrato embebido en el
editor/CLI).

## Playbooks de autoría (no son skills cargables independientes)

Estas guías son procedimientos inline; no tienen `SKILL.md` propio ni aparecen
en `index.json`.

### Playbook: agregar-feature-electronica

**Cuándo usar**: agregar un componente, una regla DRC/ERC, una exportación o una
extensión del schematic/PCB.

**Archivos clave**:

- `crates/raf_electronics/src/component.rs` — componentes y `SimModel`.
- `crates/raf_electronics/src/library.rs` — built-ins en
  `ComponentLibrary::default_library()` y assets externos.
- `crates/raf_electronics/src/schematic.rs` — documento esquemático.
- `crates/raf_electronics/src/pcb/layout.rs` — documento PCB 2D.
- `crates/raf_electronics/src/drc.rs` y `extensions.rs` — reglas base y hooks de
  extensión.
- `crates/raf_editor/src/electronics_controller.rs` y
  `electronics_controller_interaction.rs` — estado, interacción, historial y
  persistencia del editor.
- `crates/raf_editor/src/native_electronics.rs`,
  `native_workbench_electronics.rs` y `panels/electronics_*_surface.rs` — CAD
  nativo y superficies RafUI.

**Flujo**:

1. Leer `docs/ELECTRONICS.md` y el modelo de datos antes de tocar la UI.
2. Implementar la lógica en `raf_electronics`; no ocultarla dentro de un builder
   de superficie.
3. Elegir conscientemente entre built-in, asset `.ron` o hook de extensión.
4. Conectar la mutación al historial/CommandGateway y a la persistencia
   correspondiente.
5. Agregar la presentación CAD sólo cuando el modelo y sus hit-tests estén
   definidos.
6. Validar según el permiso disponible; leer todos los errores antes de corregir.

### Playbook: agregar-nodo-visual

**Cuándo usar**: agregar un tipo de nodo o cambiar su ejecución.

**Archivos clave**:

- `crates/raf_nodes/src/node.rs` — tipos, categorías y pins.
- `crates/raf_nodes/src/catalog.rs` — fábrica y descriptor estable.
- `crates/raf_nodes/src/runtime_compiler.rs` — compilación activa de grafos
  soportados a Rhai.
- `crates/raf_nodes/src/executor.rs` — infraestructura histórica/preparada, no
  es el camino activo de Play.
- `crates/raf_editor/src/panels/nodes_surface.rs`, `nodes_canvas.rs`,
  `nodes_catalog.rs`, `nodes_surface_host.rs` — superficie y host nativos.
- `crates/raf_editor/src/native_workbench.rs` y hosts asociados — integración.

**Flujo**:

1. Definir el dato y los pins en `raf_nodes`.
2. Registrar la fábrica y el descriptor estable en `catalog.rs`; no crear una
   segunda lista dentro de la superficie.
3. Implementar la compilación/ejecución sólo cuando la tarea incluya runtime; la
   superficie de authoring no activa Play.
4. Verificar que el grafo se conserve en `nodes.ron` y que las mutaciones
   respeten la frontera de comandos/historial.

### Playbook: mejorar-viewport

**Cuándo usar**: cambiar la interacción, proyección o presentación del viewport
de escena o CAD.

**Archivos clave**: `crates/raf_editor/src/panels/viewport_controller.rs`,
`panels/viewport*.rs`, `native_workbench*.rs`,
`crates/raf_editor/src/native_electronics.rs`,
`crates/raf_render/src/bridge/` y `.ai/APIGRAPHICBASIC.md`.

**Reglas**:

- Mantener ApiGraphicBasic como dueño público de gráficos.
- Los backends nativos (Vulkan, DX12, Metal, WebGPU) son el camino normal; CPU
  es recuperación, headless, pruebas o incompatibilidad. WGPU está retirado.
- Proyección y contratos compartidos deben servir al viewport de juego y al CAD.
  No crear un segundo renderer.
- RafUI posee chrome, superficies retenidas e interacción semántica; el
  compositor resuelve la presentación.
- Validar render invalidation, hit-test, escalado y recuperación CPU; una
  compilación exitosa no prueba una ventana visual.

### Playbook: traducir-ui

**Cuándo usar**: agregar o cambiar texto visible.

**Reglas**:

- No usar localización inline con `if is_es` ni duplicar strings en Rust.
- Crear una clave semántica y agregarla en ambos archivos:
  `crates/raf_core/locales/en.json` y `crates/raf_core/locales/es.json`.
- Resolver el texto con `t("namespace.key", lang)` desde la superficie o modelo
  correspondiente.
- Revisar longitud, fallback, foco y contraste en ambos idiomas.
- Ver `docs/translations.md` para el contrato completo.

### Playbook: debug-compilacion

**Cuándo usar**: hay errores de compilación o una validación falla.

**Checklist**:

1. Ejecutar la comprobación apropiada al final del cambio completo (sólo con el
   permiso correspondiente).
2. Leer todos los errores y separar la primera causa de sus consecuencias.
3. Verificar imports y rutas contra `rg --files`, no contra una guía antigua.
4. No corregir errores no relacionados ni usar reparaciones automáticas sobre
   trabajo ajeno.
5. Reportar claramente qué se verificó y qué quedó sin probar.

### Playbook: agregar-panel-nativo

**Cuándo usar**: agregar un panel, dock, menú, overlay o inspector del editor.

**Flujo**:

1. Leer `docs/RAF_UI.md`, `docs/EDITOR_RAFUI.md`,
   `.ai/APIGRAPHICBASIC.md` y `.ai/STUDIO_GRADE_UI.md`.
2. Crear una superficie `*_surface.rs` enfocada bajo el módulo dueño.
3. Crear un host sólo si hacen falta estado temporal, input, texturas,
   persistencia o traducción de acciones.
4. Emitir `UiAction` tipadas y resolverlas en el controlador/gateway, nunca mutar
   el modelo desde el builder.
5. Verificar layout, foco, teclado, GPU y recuperación CPU.

## Resumen de skills de rendimiento y memoria

- `raf-performance-optimization`: medir la ruta real con foco, target,
  p50/p95/p99, CPU/GPU, rebuilds y uploads; no usar `CAP` ni el carril de
  benchmark como FPS; mantener cámara/luz/transformaciones/overlays fuera de la
  topología del paquete; verificar el forwarding de capacidades nativas; no
  bloquear el redraw con disco/`join`/`wait`/decode/uploads fuera de
  presupuesto; evidencia antes/después en el mismo proyecto y calidad.
- `raf-memory-optimization`: medir los tres ledgers (CPU residente, CPU
  transitorio, GPU residente+staging); distinguir churn de leak; clasificar antes
  de tocar; presupuestos por bytes/LRU, snapshots `Arc`, staging reutilizable, un
  fence por frame y texturas retenidas; UI frecuente en capa propia y runtime/
  play/bake en workers; nunca degradar calidad en silencio.

Ver las guías completas en [raf-performance-optimization/SKILL.md](raf-performance-optimization/SKILL.md)
y [raf-memory-optimization/SKILL.md](raf-memory-optimization/SKILL.md).