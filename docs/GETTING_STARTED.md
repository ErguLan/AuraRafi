# Getting Started with AuraRafi

This guide walks you through setting up and using AuraRafi for the first time.

## Installation

### From Source

1. Install Rust via [rustup.rs](https://rustup.rs):
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

2. Clone and build:
   ```bash
   git clone https://github.com/ErguLan/AuraRafi.git
   cd AuraRafi
   cargo check -p raf_editor
   ```

3. Run the editor:
   ```bash
   cargo run -p aura_rafi_editor --release
   ```

4. On Windows with the GNU toolchain, follow [Windows GNU/MinGW](#windows-gnumingw) below.

### Windows GNU/MinGW

The repository's Windows default target is the GNU toolchain. Select the GNU
Rust toolchain and install MinGW before building:

```powershell
rustup default stable-x86_64-pc-windows-gnu
winget install BrechtSanders.WinLibs.POSIX.UCRT
```

Close and reopen the terminal after installing MinGW so PATH is refreshed.
Linux and macOS use the system GCC/clang toolchain; see
[LINUX_BUILD.md](LINUX_BUILD.md). No Visual Studio installation is required.

## First Launch

When you first launch AuraRafi, you will see:

1. **Loading Screen** - A brief splash screen while the engine initializes
2. **Project Hub** - The main starting point

## Creating a Project

### Game Project

1. From the Project Hub, click **Create Game**
2. Enter a project name and choose a save location
3. Click **Create Project**
4. The editor opens with a default scene containing:
   - Scene Root
   - Main Camera (positioned at 0, 5, 10)
   - Directional Light

### Electronics Project

1. From the Project Hub, click **Create Electronics**
2. Enter a project name and choose a save location
3. Click **Create Project**
4. The editor opens in **Schematic View** with:
   - An empty schematic canvas
   - The component library sidebar
   - Save/load support through `schematic.ron`
   - A secondary **PCB View** workspace available from the top switch row and the View menu

## Editor Overview

### Menu Bar

- **File**: New project, save, settings, exit to hub
- **Edit**: Undo/redo, duplicate, delete, select all
- **View**: Toggle grid, switch between Scene, Schematic, and PCB views depending on project type
- **Project**: Current project information and per-project runtime/render settings
- **Help**: Shortcuts reference and version/status information

### Scene View (Game Projects)

The central viewport shows your game scene in 2D or 3D:

- **Orbit Camera**: Hold right mouse and drag in the viewport (3D mode)
- **Pan**: Middle-mouse drag
- **Zoom**: Scroll wheel
- **Reset View**: Use the Reset View control in the viewport toolbar
- **Tools**: Move (G), Rotate (R), Scale (T), Select mode (C)
- **Render Style**: Use the available shading dropdown and polygon-edge toggle in the viewport toolbar
- **2D/3D Toggle**: Click buttons at top-center
- **Change Color**: Use the color picker in the Properties panel (right side)
- **Change Shape**: Use the primitive dropdown in Properties > Shape
- **Multi-select**: Shift+Click in hierarchy/viewport, Ctrl+A for all entities
- **Camera shortcuts**: WASD/QE move, G/R/T select Move/Rotate/Scale, F focuses selection
- **Edit Mode**: Tab toggles Object / Vertex mode foundations

### Play Mode

The local game runtime is implemented and connected to manual Play. Play starts
an isolated scene snapshot in the same or a separate window; Pause and Step
control simulation, and Stop discards runtime changes without modifying the
authoring document. Rhai scripts and supported Nodes graphs run through the
runtime Host API. Native-window acceptance and measured performance remain
separate verification gates; see [Local Runtime](LOCAL_RUNTIME.md) for current
coverage and limits.

- Attached `.rhai` scripts can be checked with `/script.run`; this executes
  `on_start` once against a cloned scene and does not mutate the edit document.
- Physics, audio formats, and runtime scripting APIs have documented limits;
  this is an implemented local runtime, not a claim that every engine feature
  or acceptance gate is complete.

### Schematic View (Electronics Projects)

The schematic editor for circuit design:

- **Place Component**: Select from the library sidebar, click on canvas
- **Draw Wire**: Click "Draw Wire" button or use context menu, click two points
- **Select**: Click on a component or wire
- **Move Component**: Click and drag a selected component
- **Rotate**: Select component, press R or use right-click menu
- **Duplicate**: Select component, press Ctrl+D or use right-click menu
- **Edit Value**: Right-click a component and select "Edit Value"
- **Delete**: Select and press Delete, or use right-click menu
- **Right-click Menu**: Context-sensitive options for component/wire/canvas
- **Pan**: Middle-mouse drag or right-mouse drag (when not on component)
- **Zoom**: Scroll wheel
- **Electrical Test**: Click the button to run DRC checks
- **Simulation**: Use the build/run action on electronics projects to run DC simulation and report voltages/currents in the console
- **Save Flow**: Ctrl+S saves the project and keeps the PCB layout synchronized from the schematic

### PCB View (Electronics Projects)

The PCB editor is a physical 2D board workspace synchronized from the schematic:

- **Switch View**: Use the top workspace switch or View menu
- **Select**: Click components, traces, or airwires
- **Move Components**: Drag placements on the board canvas
- **Route**: Route selected airwires into traces with the Route tool
- **Outline**: Draft or close the board outline in the Outline tool
- **Layers**: Inspect top/bottom copper assignments in the properties panel
- **Persistence**: The board document is saved as `pcb_layout.ron`
- **Sync Model**: Schematic remains the electrical source of truth; PCB preserves manual physical placement while refreshing nets/components on save

### Hierarchy Panel (Left)

Shows the scene tree structure:
- Click to select entities
- Collapsible groups for parent-child relationships
- "Add Entity" button at the bottom

For electronics projects, this panel changes role:

- In Schematic View it lists components and wiring-related document data
- In PCB View it lists board, components, traces, and airwires

### Properties Panel (Right)

Edit the selected entity:
- **Name**: Rename the entity
- **Transform**: Position (X, Y, Z), Rotation, Scale
- **Visibility**: Toggle visibility

In electronics workspaces, the same area becomes a domain-specific inspector:

- Schematic: component values, footprint, orientation, selection context
- PCB: component placement, copper layer, trace width, lock state, board status, missing footprints

### Bottom Panels (Tabbed)

- **Console**: Log messages with severity filters (Info, Warning, Error)
- **Assets**: Browse and filter project assets
- **Node Editor**: Visual scripting authoring with typed connections and an
  Inspector
- **AI Chat**: Native RafUI Agent surface with sessions, approvals and the
  shared command boundary. Configure a supported provider in Settings > AI
  Providers before sending requests.

## Node Editor

The visual scripting system allows logic creation without code:

1. Switch to the **Nodes** tab at the bottom.
2. Search or choose a node in the visible palette.
3. Click a node to select it; edit its declared values in the right Inspector.
4. Select an output pin and then a compatible input pin to connect nodes.
5. Drag a node to reposition it; click a wire to disconnect it.
6. Press **Delete** on a focused node to remove it. Use Ctrl+Z/Ctrl+Y for
   node authoring history.

### Node Types

- **Events**: On Start, On Update, Key Press, Mouse Click
- **Actions**: Print, Spawn Entity, Destroy Entity, Set Position
- **Logic**: If, For Loop, While Loop, Delay
- **Math**: Add, Greater Than, Less Than, Equals, Not Equals
- **Electronics**: Serial Read, Serial Write, Read Sensor, Write Actuator

The native Nodes surface authors, validates, saves, and restores `nodes.ron`.
Supported graphs compile to Rhai and run in the isolated local Play runtime;
unsupported nodes are reported during preparation. See
[Scripting internals](SCRIPTING_INTERNALS.md) for the execution boundary and
[Programming guide](SCRIPTING_GUIDE.md) for authoring.

## Script Behaviors

Game entities can also attach external `.rhai` scripts from the Assets/Behaviors workflow.

- Attach a `.rhai` file from `assets/scripts/`
- Use `fn on_start(ctx)`, `fn on_update(ctx)`, and `fn on_trigger_enter(ctx, other_path)` as entry points
- Runtime context exposes entity path/name, parent path/name, custom variables, simple movement helpers, audio triggers, and keyboard state
- `.rs`, `.cpp`, and `.lua` files can still be tracked in the editor, but direct in-editor execution currently targets `.rhai`

## Settings

Access settings from the menu bar or Project Hub:

- **Simple Mode**: Toggle to hide advanced parameters (ideal for beginners)
- **Theme**: Dark, Light, or System
- **Font Size**: 10-24px
- **UI Scale**: 0.5x-2.0x
- **Language**: English or Spanish (all UI text translates)
- **Target Platform**: Desktop, Mobile, Web (WASM), Cloud/Streaming, Console
- **Render Quality**: Potato (0) to High (3)
- **FPS Limit**: 15-240
- **VSync**: On/Off
- **Grid**: Visibility, snap, size (hidden in Simple Mode)
- **Auto-save**: Interval in seconds (hidden in Simple Mode)
- **Units**: Metric or Imperial (hidden in Simple Mode)

Settings are saved to your system config directory.

## Project Files

Each project creates this directory structure:

```
MyProject/
  project.ron       Project metadata
  assets/           Imported assets (images, models, audio)
  scenes/           Scene files
   scripts/          User scripts / native experiments
```

Additional persisted documents depend on project type:

- Game projects save editor scene data as `scene.ron` and node graphs as `nodes.ron`
- Electronics projects save `schematic.ron` and `pcb_layout.ron`

New Game projects start with a protected `Terrain` root and one empty
`Terrain Region`. The empty region owns no pages and renders and collides as
nothing, so a fresh project stays empty and cheap instead of showing an
unrequested flat plane. Press `Ctrl+T` to enter Terrain Sculpt; the first
brush stroke writes page records for the chunks it touches and shows the flat
canvas only on those chunks. Later strokes grow that authored area and deform
the ground under the brush. A small edit does not materialize the rest of the
region. Near a region edge the brush anchors to the nearest
editable edge while its footprint still overlaps the canvas; beyond the terrain
asset the cursor reports `Outside terrain`. To remove authored physical
terrain without deleting the Terrain Root, run
`/terrain.pages.clear path=terrain/terrain.rterrain confirm=true` or call the
`raf_terrain_clear` MCP tool / `terrain_pages_clear` Agent tool; the command
can be undone with `terrain.undo`.

The Game Quick Start panel includes a **World** row to choose `512 m`
(default), `1024 m`, `2048 m` or **Endless** before applying the starter.
That row is only the editor limit and the maximum terrain extent. Applying
resizes the untouched project world and writes no terrain pages. Endless only
removes the finite edge; terrain still appears where it is authored. Recipes
(`flat`, `hills`, `mountains`, `islands`, `valley`, `endless`) can be applied
with `/terrain.recipe action=apply recipe=<id>` or `raf_terrain_recipe`;
terrain tools also include `terrain.stats`, `terrain.cross_section`,
`terrain.sites`, `terrain.map`, `terrain.region.grid`,
`terrain.region.generate` and `terrain.apply_plan`.
See [TERRAIN.md](TERRAIN.md) for the complete contract.

## Keyboard Shortcuts

| Shortcut | Action |
|----------|--------|
| Q | Select tool |
| W | Move tool |
| E | Rotate tool |
| R | Scale tool / Rotate component (schematic) |
| Z | Cycle available viewport render style |
| Tab | Enter/apply the focused Tab Mesh Editor for the selected block |
| 1 / 2 / 3 | Vertex / edge / face selection inside Tab Mode |
| A / Backspace | Select all / clear mesh selection inside Tab Mode |
| E / I / Ctrl+R | Extrude / inset / subdivide selected faces inside Tab Mode |
| X or Delete | Delete selected faces inside Tab Mode |
| Double right-click | Add a movable point on a face inside Tab Mode |
| Ctrl+S | Save current project/document |
| Ctrl+T | Enter/leave Terrain Sculpt |
| Ctrl+Z / Ctrl+Y | Undo / Redo |
| Delete | Remove selected entity/node/component/wire |
| Ctrl+D | Duplicate selected component (schematic) |
| Ctrl+A | Select all supported items in the active workspace |
| Escape | Cancel current operation / Close overlay |
| Left-drag | Orbit camera (3D viewport) |
| Middle-drag | Pan viewport |
| Scroll | Zoom viewport |
| Double-click | Reset viewport |
| Right-click | Context menu (schematic) |

## Next Steps

- Explore the [Architecture](ARCHITECTURE.md) and [Architecture Map](ARCHITECTURE_MAP.md) documents to understand the codebase
- Use the [Documentation index](README.md) to find canonical contracts
- Check [Contributing](CONTRIBUTING.md) to help improve AuraRafi
- See the [Roadmap](ROADMAP.md) for planned features
- Read `../CHANGELOG.md` to compare roadmap intent against implemented milestones
