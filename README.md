[![CI](https://github.com/ErguLan/AuraRafi/actions/workflows/ci.yml/badge.svg)](https://github.com/ErguLan/AuraRafi/actions/workflows/ci.yml)

# Rafi (Project)

Open-source hybrid engine for video games and electronic design.

Built in Rust for maximum performance and safety. Designed to run on low-end
hardware while scaling up to high-end systems.

This repository is in active development. Some systems are production-usable
inside the editor today, while others are experimental or still have feature,
acceptance, or performance work pending.

## Features

- **Hybrid Engine**: Game development (2D/3D) and electronic design in one tool
- **Performance Focused**: shared graphics runtime for Scene, Schematic, and PCB surfaces, using GPU hardware first when available and CPU software fallback for potato PCs
- **Visual Scripting**: No-code node editor with graph validation; supported graphs compile to Rhai and run in the isolated local Play runtime
- **Local Game Runtime**: manual Play/Pause/Step/Stop runs an isolated local game runtime with Rhai and supported Nodes flows; native-window acceptance and performance measurement remain separate gates. See [Local Runtime](docs/LOCAL_RUNTIME.md).
- **Electronics Design**: Schematic editor, simulation, DRC, exports, synchronized PCB 2D workspace, and a PCB 3D viewport that reuses the Game scene renderer
- **Modern Editor**: Dark/light themes, modular panels, intuitive layout
- **AI Agent**: integrated contextual tool-calling with Inspect, Plan (sandboxed preview), and Active (apply) modes, plus structured verification
- **Modular**: 19 workspace crates plus the main editor binary, with clean domain boundaries
- **Multilingual**: English and Spanish support
- **Tested Modules**: Inline Rust tests are distributed across core, render, electronics, nodes, and AI crates

## Quick Start

```bash
# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Clone and build
git clone https://github.com/ErguLan/AuraRafi.git
cd AuraRafi
cargo check -p raf_editor

# Build the editor and its matching standalone Player together
cargo build
# Run the editor
cargo run -p aura_rafi_editor
```

If you are on Windows and use the GNU toolchain, see the Windows GNU/MinGW
section in [Getting Started](docs/GETTING_STARTED.md) before running the editor.

What works today after launch:

- Game projects open with the scene editor, hierarchy, properties, asset browser, and a scene viewport routed through the shared graphics runtime (GPU when available, CPU fallback retained).
- Game projects also expose a native RafUI Nodes tab backed by `raf_nodes`; the active graph is loaded from and saved to the current session.
- Manual Game Play launches an isolated local runtime in a separate or shared window. Rhai and supported Nodes flows use the same Host API; cameras are optional entity components. See [Local Runtime](docs/LOCAL_RUNTIME.md) and [Camera Runtime](docs/CAMERA_RUNTIME.md) for verification status and limits.
- Electronics projects enter the shared native CAD canvas. Schematic and PCB
  authoring, checks, DC simulation, footprints, manufacturing export and the
  PCB 3D viewport are active in the editor.
- Save/load, undo/redo, project persistence, DRC, DC simulation, SVG/BOM/netlist export, and localized UI are already integrated.
- Some roadmap systems are intentionally present as prepared architecture and are documented as such in the changelog and architecture docs.

## Architecture

| Crate | Purpose |
|-------|---------|
| `raf_core` | ECS, scene graph, command bus, events, configuration |
| `raf_render` | Shared graphics runtime for Scene/Schematic/PCB, CPU software fallback path, and prepared render abstraction/backends |
| `raf_editor` | Native Winit editor UI with retained RafUI surfaces |
| `raf_assets` | Asset importing, browsing, primitives |
| `raf_electronics` | Schematic editor domain, simulation, DRC, export pipeline, synchronized PCB layout model |
| `raf_nodes` | Visual node-based scripting, graph validation, executor |
| `raf_ai` | AI agent interface, tool registry, director and mesh-generation infrastructure |
| `raf_net` | Self-made cloud streaming transport: framing, token handshake, input and RGBA video frames |
| `raf_player` | Standalone runtime host for windowed Play, `--headless` capture and `--stream` sessions |
| `raf_web` | WebAssembly canvas host for the renderer core |
| `raf_hardware` | Serial, sensors, actuators, robotics and ML-facing hardware models |

Current implementation profile:

- The active editor surfaces use a shared graphics runtime: GPU hardware first when available, CPU software fallback retained for low-end compatibility.
- The local game runtime is implemented and connected to manual Play. It runs from an isolated scene snapshot; native-window acceptance and measured performance are tracked separately in [Local Runtime](docs/LOCAL_RUNTIME.md).
- Headless rendering and one-client streaming are available through `aurarafi-player --headless` and `--stream`; the transport is self-made and documented in [Cloud Streaming](docs/CLOUD_STREAMING.md).
- Electronics is currently the most end-to-end vertical: schematic, checks, simulation, export, PCB 2D sync and the PCB 3D viewport already live in the editor, unified under the same shared graphics runtime.
- The repository favors modular staging: some systems are usable now, others are intentionally prepared without being wired into final runtime flows yet.

## Documentation

- [Documentation index](docs/README.md) - Map of all canonical docs, skills, and status
- [Architecture](docs/ARCHITECTURE.md) - Current crates, ownership laws, and main flows
- [Architecture map](docs/ARCHITECTURE_MAP.md) - Detailed file/module connections, diagrams, and evidence matrix
- [RafUI internals](docs/RAF_UI.md) - Retained data model, rendering boundary,
  resource lifecycle, invalidation and current source map
- [RafUI authoring](docs/RAF_UI_AUTHORING.md) - Rust panels, controls, events,
  layout pitfalls and native integration
- [Game interfaces](docs/GAME_UI.md) - Visual editing, interface assets,
  game-only scripting and runtime presentations
- [Programming in AuraRafi](docs/SCRIPTING_GUIDE.md) - Rhai, Inspector references,
  cameras, reactions and reusable subtrees; explicit verification limits
- [Scripting internals](docs/SCRIPTING_INTERNALS.md) - Runtime lifecycle, Host API,
  source ownership and extension points for engine contributors
- [Electronics](docs/ELECTRONICS.md) - Schematic, PCB, DRC/simulation,
  fabrication export, reliability and limits
- [Modding](docs/MODDING.md) - Complements, Rust electronics hooks, and prepared
  compiled-language boundaries
- [Getting Started](docs/GETTING_STARTED.md) - Installation (including Windows
  GNU/MinGW), first steps, editor overview and shortcuts
- [Contributing](docs/CONTRIBUTING.md) - How to contribute
- [Roadmap](docs/ROADMAP.md) - Stabilization policy, 1.0 visual/performance/product gates, and post-1.0 work
- [Changelog](CHANGELOG.md) - Actual feature progression by version
- [Studio Grade UI](.ai/STUDIO_GRADE_UI.md) - Visual defaults, reference handling,
  and interface quality criteria

Documentation note:

- `README.md` gives a quick project-facing overview.
- `docs/README.md` is the full documentation index and reading map.
- `CHANGELOG.md` is the best source for what changed version by version.
- `docs/ARCHITECTURE.md` and `docs/ARCHITECTURE_MAP.md` separate active systems from prepared infrastructure and map file ownership more precisely than this short README summary.

## Technology

- **Language**: Rust (2021 edition)
- **Rendering**: shared graphics runtime via `RenderRuntime` + `ApiGraphicBasic`, using native Vulkan/DX12/Metal on desktop and WebGPU in the browser, with CPU software fallback when no adapter is available
- **UI**: RafUI retained surfaces under a native Winit host
- **ECS**: hecs
- **Math**: glam (SIMD-optimized)
- **Serialization**: serde + RON
- **Localization**: JSON dictionaries through `raf_core::i18n::t()`
- **Testing Style**: Inline `#[test]` modules across workspace crates

## License

AuraRafi Core is open source under **MIT OR Apache-2.0**, at your option.
The dual license covers the engine core, editor, tools, and repository
documentation unless a path states otherwise. See [LICENSE](LICENSE),
[LICENSE-MIT](LICENSE-MIT), and [LICENSE-APACHE](LICENSE-APACHE).

Games made with AuraRafi are separate works: their code, assets, story,
characters, music, branding, and commercial terms remain with their authors
unless those authors explicitly publish them under another license.

For the documentation reading map, start at [docs/README.md](docs/README.md) and [docs/ARCHITECTURE_MAP.md](docs/ARCHITECTURE_MAP.md).
