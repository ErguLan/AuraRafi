# Electronics Architecture and Workflow

This document is the consolidated contract for AuraRafi Electronics. It merges
the former schematic/PCB architecture, physical workflow, reliability, desktop
redesign, and native migration notes into one current reference. The hardware
laboratory protocol remains in [ELECTRONICS_LAB.md](ELECTRONICS_LAB.md).

Status: **active domain**. Schematic, checks, DC simulation, synchronized PCB 2D,
PCB 3D inspection and component editing, footprints, manufacturing export, and
the laboratory are implemented in the workspace. Their verification boundaries
and known limits are recorded at the end of this document.

## 1. Ownership and architecture

The domain is a complete sibling of the game scene, not a mode of the scene
editor. It has its own documents, controller, CAD scene, and analysis path.

```text
RafUI retained surfaces and hosts
  -> CommandGateway / NativeElectronicsEditor
  -> raf_electronics (schematic, PCB, netlist, DRC/ERC, simulation, export)
  -> NativeElectronicsEditor.scene (CadScene)
  -> ApiGraphicBasic CadSurface -> RenderRuntime -> native AGB executor or CPU recovery
```

| Layer | Responsibility | Key files |
| :--- | :--- | :--- |
| `raf_core` | Shared project/session, command kernel, settings, locales, i18n, units. | `crates/raf_core/src/` |
| `raf_electronics` | Authoritative circuit and board model: components, library, schematic, netlist, DRC/ERC, DC simulation, PCB layout/geometry/rules, footprints, manufacturing/assembly, circuit generator, extensions, CAD scene. | `crates/raf_electronics/src/{component.rs,library.rs,schematic.rs,netlist.rs,drc.rs,simulation.rs,extensions.rs,fingerprint.rs,export.rs,storage.rs,symbol.rs,cad_scene.rs,cad_footprint_graphics.rs,cad_interaction.rs,circuit_generator.rs}`, `src/pcb/` |
| `raf_editor` | Live document, camera, selection, history, interaction, CAD presentation, analysis workers, lab, and RafUI surfaces. | `electronics_controller.rs`, `electronics_controller/`, `electronics_controller_interaction.rs`, `electronics_controller_interaction/`, `electronics_action.rs`, `electronics_analysis.rs`, `electronics_assets.rs`, `electronics_command_adapter.rs`, `electronics_component_authoring.rs`, `electronics_document.rs`, `electronics_history.rs`, `electronics_lab*.rs`, `electronics_manufacturing.rs`, `electronics_minimap.rs`, `electronics_pcb_authoring.rs`, `electronics_workspace_qa.rs`, `native_electronics.rs`, `native_workbench_electronics*.rs`, `native_workbench_footprints.rs`, `schematic_document.rs`, `pcb_document.rs`, `commands/electronics.rs`, `panels/electronics_*`, `panels/pcb_*` |
| `raf_render` / `ApiGraphicBasic` | CAD surface composition, board/schematic stroke fills, grid, minimap-independent presentation, picking support. | `ApiGraphicBasic/cad_surface*.rs`, `cad_board_surface.rs`, `raf_electronics/src/cad_scene.rs` |
| `raf_hardware` | Board profiles, serial sessions, simulated transport for the laboratory. | `board.rs`, `serial_session.rs`, `simulated.rs` |
| `raf_assets` / project | Symbol artwork assets, footprints, and `ElectricalAssets/` data. | `editor/assets/electronics/`, project `ElectricalAssets/` |

Agents, CLI, MCP, console, and UI all reach the same document through the shared
command catalog and gateway. There is no parallel document copy. The former
`SchematicGraph`, `SchematicViewPanel`, `PcbViewPanel`, and
`ElectronicsCadSurfaceHost` paths are retired; do not reintroduce them.

### Maintenance rules

1. Every document mutation goes through `NativeElectronicsEditor` (or the shared
   gateway) to record history, invalidate analysis, rebuild the CAD scene, and
   mark the document dirty.
2. RafUI surfaces emit semantic commands; they never mutate `Schematic` or
   `PcbLayout` directly.
3. CLI, MCP, Agent, and UI share the same command catalog and gateway.
4. DRC keeps a structured report and locations so the canvas can draw markers;
   the dock only renders the human-readable projection. Any document edit
   invalidates markers and stale dock results.
5. The domain owns hit-testing and semantics; ApiGraphicBasic renders the
   resulting CAD primitives. Picking must use the same geometry as rendering.

## 2. Schematics and component library

The schematic document is `schematic.ron`; `scene.ron` and `schematic.ron` have
separate responsibilities. The controller derives `CadScene` for rendering.

Schematic flow:

1. Open an Electronics project and load `schematic.ron`.
2. `NativeElectronicsEditor` derives the CAD scene; RafUI composes the shell,
   inspector, navigator, toolbar, and canvas overlay.
3. Placement, move, rotate, wiring, value edits, and deletes are recorded by the
   controller/history and mark the document dirty.
4. Save serializes `schematic.ron` (and synchronized `pcb_layout.ron` when
   applicable) through atomic replacement.
5. DRC/ERC and simulation run as bounded analysis tasks outside the UI thread.

### Library sources

- **Built-in components:** `ComponentLibrary::default_library()` (for example
  resistor, capacitor, LED, magnet, battery, ground).
- **Data-driven assets:** `ComponentLibrary::load_external_assets()` reads
  `.ron` component files from `ElectricalAssets/`.
- **Rust extension hooks:** `raf_electronics::register_component_template(...)`
  accepts `ComponentTemplate` entries; they are merged into
  `ComponentLibrary::default_library()`.
- Visual symbols are native assets from the Electronics artwork catalog and
  `editor/assets/electronics/library/`; `CadScene` owns hit rectangles, pins,
  and wires. Do not hardcode symbol drawing in a panel.

Example extension shape:

```rust
use raf_electronics::{register_component_template, ComponentTemplate, ElectronicComponent};

register_component_template(ComponentTemplate {
    name: "Thermistor NTC".to_string(),
    category: "Sensors".to_string(),
    description: "External mod component".to_string(),
    template: ElectronicComponent::resistor("10k"),
});
```

## 3. DRC/ERC and DC simulation

Built-in schematic checks include floating pins, missing values, isolated
components, unnamed nets, short circuits, and LED without a series resistor.
External rules implement `ElectricalRule` and register through
`raf_electronics::register_drc_rule(...)`; `run_drc` runs built-ins first, then
registered external rules. DRC markers keep their structured locations and
priority; editing the document invalidates old results.

Reliability behavior that must remain true:

- Multi-segment wires and explicit junctions preserve continuity; a crossing
  without a junction stays separate.
- Component references do not duplicate after delete/re-place. Automatic names
  do not collide with explicit names; repeated labels on disconnected islands
  receive distinct electrical names plus a warning, and the canvas shows those
  real names.
- Sharing the return of two sources is not a short circuit; incompatible sources
  on the same net pair are reported.
- LED protection requires a series path without a bypass; a parallel resistor
  does not prove protection. An off LED does not inject energy into a passive
  circuit.
- PCB connectivity uses geometric copper contact on the same layer; a bottom
  trace cannot connect top SMD pads.
- Rotating a footprint does not rotate the schematic symbol; undo/redo keeps
  both orientations independent.

DC simulation (MNA) behavior:

- Piecewise-linear LED (100 ohm series resistance), 1e-12 S leakage, 0.01 ohm
  source internal resistance, 64 iteration limit, 4096-unknown dense solver cap.
- Convention: branch voltage = pin 0 minus pin 1; positive current from pin 0 to
  pin 1; positive power is absorbed, negative power is delivered.
- Capacitors are open in steady-state DC; RC transients and magnetic induction
  are not simulated.
- The simulation panel shows net voltages and V/A/W per component; rows focus
  the matching part. An edit marks previous results stale. `electronics.drc`
  and `electronics.simulate` reuse the same domain result rather than running
  duplicate solvers.
- Each editor keeps one analysis worker and at most one pending request; newer
  requests cancel older ones. Netlist extraction, solver, and expensive PCB
  walks observe cancellation. Editing invalidates both the visible markers and
  dock results.

## 4. Synchronized PCB 2D and 3D viewport

`schematic.ron` remains the electrical and simulation source of truth.
`pcb_layout.ron` stores the physical document. The 2D CAD canvas remains the
authoring surface for traces, vias and outline. The 3D control hosts the same
Game viewport used by scene projects: orbit, pick a component, then move or
rotate it on the board. The projected scene is rebuilt from the PCB revision
and is discarded when the 3D view closes.

`pcb_layout.ron` stores:

- `BoardOutline`: board polygon.
- `PcbComponentPlacement`: stable schematic reference, position, layer,
  rotation, lock, footprint.
- `PcbTrace`: 2D copper traces by net and layer.
- `PcbAirwire`: unrouted connections derived from the synchronized netlist.

Sync rules (`schematic -> PCB`):

1. Add new schematic components to the PCB.
2. Preserve manual placement of existing components.
3. Refresh designator, value, footprint, and per-pin nets.
4. Remove orphan components that no longer exist in the schematic.
5. Recompute airwires from current traces and pads.
6. Remap traces by pin identity; when a net splits or disappears, preserve its
   traces in `removed_traces` (repeated sync must not clear that list; the list
   participates in history). The PCB warning shows the count and lets the user
   discard removed traces before rerouting; undo restores them.

Physical rules and footprint behavior:

- PCB units are millimeters. Footprint origin, component rotation, and pad
  rotation are independent; bottom footprints mirror X before component
  rotation.
- Pad shapes: rectangular, circular, oval, rounded; SMD, plated through-hole
  (PTH), and NPTH; circular or slotted holes with offsets. PTH connects both
  copper sides; NPTH generates no copper.
- Defaults live in the PCB document's rules and the Rules inspector (minimum
  width, clearance, edge, drill, annulus, via size; per-net width/clearance
  overrides; the most demanding clearance applies to a net pair). They are
  editing parameters, not a certified fabrication process profile.
- Preview/PCB use real physical shapes, not generic PNG illustrations. Track
  visual width follows physical width. Clearance uses a conservative outer
  bound; continuity uses an inner bound.
- Default schematic footprint ids (`0805`, `MAG-10x5`, `BAT-18650`, `TP-GND`)
  resolve to millimeter `FootprintAsset` geometry and are embedded on PCB sync.
  Legacy illustrative canvas-unit footprints are no longer the product path.
  Old documents remain readable; a later sync upgrades unresolved default ids.
- The MVP supports two copper layers and independent through vias (via /
  Shift+V during a route; next click places the via and continues on the other
  side). Copper pours, extra copper layers, paste generation, and autorouting
  are outside the current MVP.
- Drag/routing: routes can start/end on existing copper, join vertices while
  preserving track IDs; vias can be selected, moved with joined vertices, or
  deleted; DRC rechecks geometry. Quick routing tests two orthogonal elbows on
  the pad layer and rejects missing/shifted pads, other-net crossings, edge
  violations, and layer changes without a physical via.

Footprint library workflow:

- Select a part, open the PCB footprint picker in the inspector; the catalog
  appears left and details right while the canvas remains visible/interactive.
- Import a `.kicad_mod` file by path or fetch an official direct repository URL.
  Download is asynchronous, capped at 4 MiB, and preserves origin and license.
  There is no fake remote search or commercial integration.
- Review dimensions, shapes, and pin-to-pad mapping. Pad buttons cycle available
  numbers; mapping is explicit and never inferred by pin count.
- Assigning embeds the physical definition in the PCB so it works offline.
  Assignment and mapping undo together; tracks touching the previous footprint
  are parked for review and are not valid connections after their pads change.
- Built-in generic patterns cover the default schematic ids in millimeters:
  0805, MAG-10x5, BAT-18650 and TP-GND, plus the named 0805/LED/power-input
  library entries. PCB sync embeds those defaults; fabrication still requires
  verifying the chosen part. Imported footprints remain available.
- Legacy preview/geometry notes: the PCB outline fill follows the closed contour
  including concavities; open/crossed contours get no fill. Optional
  triangulation is capped at 512 vertices and preserves editable edges; it never
  changes contour, copper, DRC, or export.

## 5. Fabrication and assembly export

"Export manufacturing" checks physical representation and DRC, then creates a
new job directory under `ElectricalAssets/Manufacturing/board-<id>`; previous
jobs are preserved. `COMPLETE` is written only after all job files finish.

Outputs:

- Metric gerber (4.6) absolute: top/bottom copper, top/bottom solder mask,
  top/bottom vector silkscreen, and board outline. All layers share the same Y
  inversion; outline drawing width is 0.05 mm and board dimensions follow the
  outline centerline.
- Separate metric Excellon decimal files for plated (PTH) and non-plated (NPTH)
  holes, including slots.
- `board-fabrication.zip` with CAM files at the archive root;
  `board-assembly.zip`, `BOM.csv`, `CPL.csv`, electrical report, and DC results
  where applicable.
- Explicit exporter warnings for omitted silkscreen text and dashed decorative
  lines emitted as continuous. Paste, assembly models/3D, and arbitrary
  copper/mask/paste artwork or footprint cutouts are blocked until a complete
  physical contract exists.

Blocking behavior: with an active source, export blocks ERC errors, floating
terminals, LEDs without a verified series limiter, and non-converged DC results.
A passive test board may be exported with its electrical report for review.
Purchase codes remain empty; centroids and rotations must be verified against
real parts before ordering assembly. The editor does not upload an order.

## 6. Persistence, reliability, and analysis workers

- Files are replaced using unique temporaries, synchronized writes, and rename.
  A failed replacement keeps the previous destination.
- Pair save (schematic + PCB) first records the complete operation in
  `.<schema-file>.pending-save.ron`. Open/save attempts to complete an interrupted
  operation; if files differ from expected versions, it preserves them with the
  record and reports a conflict. This is pair recovery, not a cross-path
  filesystem transaction or multi-writer coordination.
- Analysis workers are outside the UI thread and cancellable; stale results are
  never presented as current. Previews reuse scene geometry while document
  revision is unchanged; overlays regenerate without re-extracting the netlist.
- Minimap caching: the minimap image keeps geometry/selection in cache and RafUI
  moves the camera rectangle separately; pan/zoom/hover do not rasterize again.
  The CAD surface output is reused for UI redraws when frame/device/surface are
  still valid.

## 7. Desktop CAD workspace and interaction

- Electronics keeps the native RafUI shell and native CAD controller. Games
  shares the downbar/console visual language; it keeps its own layout.
- Top: full-width Electronics toolbar under the menu (compact in narrow
  windows) with selection, placement, routing, outline, navigation, rotation,
  and undo actions.
- Left: Project/Library tree with collapsible groups and search; Components and
  Footprints have explicit access; the physical library shows catalog + details
  while the canvas remains usable.
- Center: document tab; active layer/width/grid/zoom controls; vertical drawing
  palette; minimap top-right with its own navigation geometry (184 pt width,
  collapse button). Grid/zoom percentage uses 96 px/inch reference and updates
  without rebuilding the desktop. PCB grid defaults to 0.25 mm for new projects;
  explicit old values are preserved; framing accounts for physical board size
  and reserves the expanded minimap strip at >= 600 canvas points.
- Right: full-height inspector with numeric X/Y/rotation entry (Enter apply,
  Escape discard), identity/surface preservation, locks, wire anchors, history,
  Properties/Appearance/Nets, physical geometry, dimensions, pin-pad mapping,
  highlight-net, and board-level reference/value visibility toggles.
- Bottom: dock with real tabs; log filters live in the header, not a permanent
  second bar; only real data columns are shown.
- Geometry/cost contract: `EditorFrameLayout` reserves global bar, tab, controls,
  rules, and palette; render, camera, framing, labels, and CAD input use
  `electronics_canvas_for_pcb`; do not recompute offsets separately. Rules live
  outside the CAD input rectangle in a camera-dependent overlay. Pan/zoom do not
  rebuild the whole desktop or re-rasterize an unchanged minimap.
- Overlay boundary: CAD symbols, wires, pins, grid, selection, and DRC markers
  are drawn by ApiGraphicBasic in the canvas rectangle; RafUI overlays for
  native PNG artwork/designators/help use the same physical target rect, root
  `UiOverflow::Clip`, and local ordering. Toolbar, navigator, inspector, dock,
  settings, and modals remain outside the CAD surface.
- Navigation: left click selects/edits; middle drag or Space + left drag pans;
  wheel zooms; right click/Escape cancels temporary tools. A right click cannot
  leave provisional geometry behind. Esc cancellation reaches the CAD draft even
  over passive panels; text/search/modal fields retain priority. Ctrl+S
  dispatches on key press without repeat while held.
- The 3D control opens the PCB in the Game viewport. `PcbLayout` stays the
  source of truth; `project_pcb_scene` builds a transient meter-scale
  `SceneGraph` for orbit, picking and component move/rotate. The projected
  scene is never saved as a Game `scene.ron`. Settings can disable the 3D
  viewport and keep the 2D CAD canvas only. Free board text, persistent
  dimensions, and interactive fillets are not fake controls.
- Typography/density: Electronics base is 14 px without rewriting the global
  10 px preference or changing Games; larger user fonts are respected.

## 8. Extensions and modding boundary

- **Rust electrical extensions (active):** `raf_electronics::register_component_template`
  and `register_drc_rule` extend components and validation; `.ron` assets in
  `ElectricalAssets/` provide data-only components.
- **Complements (prepared):** `raf_core::complement` defines
  `EngineComplement`/`ComplementRegistry` for UI/domain/lifecycle presence, but
  the native application does not automatically mount a live registry. Do not
  claim a complement appears merely by adding a file. See [MODDING.md](MODDING.md).
- **C++/DLL plugins:** not active in Play; use the prepared boundary described
  in [MODDING.md](MODDING.md). Electrical component/rule registration is not
  exposed through the C++ ABI; use Rust hooks or `.ron` assets for now.
- Electrical extensions are design-first for Rust/source mods in the workspace.
  The general complement UI boundary remains prepared.

## 9. Electronics laboratory

The lab is documented separately in [ELECTRONICS_LAB.md](ELECTRONICS_LAB.md):
DC analysis inspection, serial protocol v1, device search/connection, captures,
OTA preparation manifest, board profiles, and simulated transport. It shares the
Electronics controller/analysis path and `raf_hardware` serial/simulation
contract.

## 10. Verification and limits

Implemented verification (historical passes in October–November 2026; rerun
focused tests in the current tree when changing the area):

- `raf_electronics` unit and integration tests cover component/wire continuity,
  junctions, naming, source sharing, LED series detection, DC balance/current/
  power, off LEDs, PCB layer/clearance/pad geometry, routing rejection, net
  rename/split, removed traces, undo/rotation, persistence, cancellation, and
  circuit generator templates.
- Editor controller/surface tests cover numeric edit, locks, identity, anchors,
  undo, footprint assignment/history, PCB bar/layout, DRC surface, minimap cache
  and camera mapping, and workspace QA. `electronics_workspace_qa` combines real
  surfaces with CPU-executed CAD geometry; `RAF_ELECTRONICS_WORKSPACE_QA_DIR`
  selects optional image output.
- Export tests verify unique jobs, no overwrite, stale-schema rejection,
  Gerber/Excellon structure, ZIP CRC/names, board-fabrication/assembly/BOM/CPL
  outputs, and independent format parsing of a test design. These validate the
  implemented writer and test fixture, not every future design or a fabrication
  vendor's acceptance.
- Pair-save recovery and pending-save conflict tests exist in the storage /
  controller path.

Limits that remain explicit:

- Native-window acceptance (mouse gestures, focus, DPI, FPS) must be checked
  with the current executable; CPU captures and offscreen CAD runs do not
  replace that QA. Performance numbers from historical microbenchmarks are not
  native FPS claims.
- Fabrication MVP is two copper layers with independent through vias; no copper
  pours, extra layers, paste, 3D model export, or autorouting. Legacy
  illustrative footprints are not fabrication geometry. Default rules are not a
  certified manufacturer profile.
- PCB 2D and 3D share `cad_pcb_bodies`: the visible body is the part
  (0805 chip, LED, 18650 cell, magnet, pad), courtyard stays the placement
  envelope, and circular/oval pads keep their physical shape. The 3D viewport
  extrudes the real board outline, adds soldermask and silkscreen, and builds
  those same procedural bodies. It does not import vendor STEP models, and
  traces stay locked while components move.
  `pcb.view3d`, `pcb.view2d` and `pcb.view3d.describe` are the shared CLI, MCP
  and Agent commands for that view.
- Simulation is steady-state DC with a piecewise-linear LED model; no
  transients/inductance/RC/time-domain or manufacturer-calibrated models.
- The lab requires real hardware/firmware for physical measurements; simulated
  transport and protocol tests do not prove a physical board's calibration.

## 11. Source pointers

- Domain: `crates/raf_electronics/src/` (especially `schematic.rs`, `netlist.rs`,
  `drc.rs`, `simulation.rs`, `library.rs`, `component.rs`, `extensions.rs`,
  `export.rs`, `storage.rs`, `pcb/`).
- Editor: `crates/raf_editor/src/electronics_*`, `native_electronics.rs`,
  `native_workbench_electronics*.rs`, `panels/electronics_*`, `panels/pcb_*`,
  `commands/electronics.rs`.
- Rendering: `crates/raf_render/src/ApiGraphicBasic/cad_surface*.rs`,
  `crates/raf_electronics/src/cad_scene.rs`.
- Commands: [COMMANDS.md](COMMANDS.md); area rules: [AGENTS.md](AGENTS.md);
  lab: [ELECTRONICS_LAB.md](ELECTRONICS_LAB.md); modding: [MODDING.md](MODDING.md);
  roadmap/status: [ROADMAP.md](ROADMAP.md).