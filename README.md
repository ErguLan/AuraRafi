[![CI](https://github.com/ErguLan/AuraRafi/actions/workflows/ci.yml/badge.svg)](https://github.com/ErguLan/AuraRafi/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE)

# AuraRafi

An open-source Rust engine for games, electronics and interactive worlds.

AuraRafi brings game development (2D/3D), electronic design and agent tooling
into one desktop editor with a shared native graphics runtime. It is built in
Rust and runs on low-end hardware through a CPU software fallback while using
GPU backends when available.

[![Download / Releases](https://img.shields.io/badge/Download-Releases-2ea44f?style=for-the-badge&logo=github)](https://github.com/ErguLan/AuraRafi/releases)
[![Getting Started](https://img.shields.io/badge/Getting%20Started-Docs-1f6feb?style=for-the-badge&logo=readthedocs&logoColor=white)](docs/GETTING_STARTED.md)
[![Documentation](https://img.shields.io/badge/Documentation-Index-555555?style=for-the-badge&logo=gitbook&logoColor=white)](docs/README.md)
[![Contributing](https://img.shields.io/badge/Contributing-Guide-f59e0b?style=for-the-badge&logo=github&logoColor=white)](docs/CONTRIBUTING.md)

> The repository is in active development. Some systems are production-usable
> inside the editor today, while others are experimental or still have feature,
> acceptance or performance work pending. The contracts and limits live in
> [docs/README.md](docs/README.md) and [docs/ROADMAP.md](docs/ROADMAP.md).

## Quick start: first game in five minutes

```bash
# 1. Install Rust (stable)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. Clone and start the editor
git clone https://github.com/ErguLan/AuraRafi.git
cd AuraRafi
cargo run --bin aura_rafi_editor
```

On Windows with the GNU toolchain, install MinGW and follow the Windows GNU
section in [Getting Started](docs/GETTING_STARTED.md). From the Hub create a
Game project, then use **Play** to launch the isolated local runtime. The
[Local Runtime](docs/LOCAL_RUNTIME.md) and [Camera Runtime](docs/CAMERA_RUNTIME.md)
docs describe controls, cameras and verification limits.

## What you can do today

- **Games 2D/3D:** scene editor, hierarchy, properties, asset browser, shared
  Viewport through the graphics runtime, local Play/Pause/Step/Stop, visual
  scripting with Nodes, and Rhai gameplay scripts.
- **Electronics:** schematic capture, DC simulation, DRC/ERC, BOM/netlist/SVG
  and fabrication exports, synchronized PCB authoring, and a PCB 3D viewport
  that reuses the Game scene renderer.
- **Agents and MCP:** the integrated AI Agent with contextual tools and the
  `raf` CLI/MCP host share the same command kernel, including preview,
  confirmation, revisions, idempotency and headless execution.
- **Hardware:** serial links, sensors/actuators, ESP32/Arduino board profiles,
  telemetry and an in-memory simulated transport for tests.
- **Visual scripting:** a node graph editor with validation;
  supported graphs compile to Rhai and run in the local runtime.
- **Localization:** English and Spanish UI through
  `raf_core::i18n::t()`.

## Demos and examples

- **Game runtime fixture:** [`examples/headless/project`](examples/headless/project)
  with an input tape and Rhai gameplay probe used by the headless smoke tests.
- **Electronics serial lab:** [`examples/electronics/raf_serial_lab`](examples/electronics/raf_serial_lab)
  for ESP32/Arduino ADC telemetry and LED output experiments.
- **Agent/MCP quick start:** [docs/CLI_MCP_QUICKSTART.md](docs/CLI_MCP_QUICKSTART.md).
- **Electronics walk-through:** [docs/ELECTRONICS.md](docs/ELECTRONICS.md).

## Performance

Performance tooling and measurement contracts are documented in
[docs/PERFORMANCE_TELEMETRY.md](docs/PERFORMANCE_TELEMETRY.md) and
[docs/ROADMAP.md](docs/ROADMAP.md). AuraRafi exposes `raf perf` and benchmark
commands for real measurements; reproducible stress tests, budgets and
hardware comparisons are tracked in the roadmap rather than inferred from
synthetic numbers.

## Platform support

| Platform | Status |
| --- | --- |
| Windows (GNU/MinGW) | Supported development target; see [Getting Started](docs/GETTING_STARTED.md). |
| Linux | CI checks, tests and headless player smoke run on Ubuntu with Vulkan/Mesa. |
| macOS | Core crate checks and tests run in CI; native editor bring-up is tracked in the roadmap. |
| WebAssembly | `raf_web` is the canvas host for the renderer core and is checked in CI; it is not a full editor replacement. |

## Documentation

- [Documentation index](docs/README.md) - Map of all canonical docs, skills, and status
- [Getting Started](docs/GETTING_STARTED.md) - Installation, first steps, editor overview and shortcuts
- [Architecture](docs/ARCHITECTURE.md) - Current crates, ownership rules and main flows
- [Architecture map](docs/ARCHITECTURE_MAP.md) - Detailed file/module connections and evidence matrix
- [RafUI internals](docs/RAF_UI.md) - Retained data model, rendering boundary, lifecycle and invalidation
- [RafUI authoring](docs/RAF_UI_AUTHORING.md) - Rust panels, controls, events, layout pitfalls and native integration
- [Game interfaces](docs/GAME_UI.md) - Visual editing, interface assets, game-only scripting and runtime presentations
- [Programming in AuraRafi](docs/SCRIPTING_GUIDE.md) - Rhai, Inspector references, cameras, reactions and reusable subtrees
- [Scripting internals](docs/SCRIPTING_INTERNALS.md) - Runtime lifecycle, Host API, source ownership and extension points
- [Electronics](docs/ELECTRONICS.md) - Schematic, PCB, DRC/simulation, fabrication export, reliability and limits
- [Modding](docs/MODDING.md) - Complements, Rust electronics hooks and prepared compiled-language boundaries
- [Contributing](docs/CONTRIBUTING.md) - How to contribute
- [Changelog](CHANGELOG.md) - Actual feature progression by version
- [Roadmap](docs/ROADMAP.md) - Stabilization policy, 1.0 visual/performance/product gates and post-1.0 work

## Architecture

| Crate | Purpose |
| --- | --- |
| `raf_core` | ECS, scene graph, command bus, events, configuration, terrain and mind data |
| `raf_render` | Shared graphics runtime for Scene/Schematic/PCB, CPU software fallback and backend abstraction |
| `raf_editor` | Native Winit editor UI with retained RafUI surfaces |
| `raf_assets` | Asset importing, browsing, terrain assets and primitives |
| `raf_electronics` | Schematic domain, circuit templates, simulation, DRC/ERC, export pipeline and PCB layout |
| `raf_nodes` | Visual node-based scripting, graph validation and executor |
| `raf_ai` | AI agent interface, tool registry and provider integration |
| `raf_net` | Cloud streaming transport: framing, token handshake, input and RGBA video frames |
| `raf_player` | Standalone runtime host for windowed Play, `--headless` capture and `--stream` sessions |
| `raf_web` | WebAssembly canvas host for the renderer core |
| `raf_hardware` | Serial, board profiles, sensors, actuators, robotics and ML-facing hardware models |

## Topics

`rust` · `electronics` · `esp32` · `simulation` · `mcp` · `robotics` · `visual-scripting` · `vulkan`

## Contributing

Read [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md) and the repository
[`AGENTS.md`](AGENTS.md) before opening a change. Keep changes focused, add
regression tests where behavior changes, and keep English/Spanish locale keys
in sync.

## Technology

- **Language:** Rust (2021 edition)
- **Rendering:** shared graphics runtime via `RenderRuntime` + `ApiGraphicBasic`,
  using native Vulkan/DX12/Metal on desktop, WebGPU in the browser, and CPU
  software fallback when no adapter is available
- **UI:** RafUI retained surfaces under a native Winit host
- **Math:** glam
- **Serialization:** serde + RON
- **Localization:** JSON dictionaries through `raf_core::i18n::t()`
- **Testing Style:** inline `#[test]` modules across workspace crates

## License

AuraRafi Core is open source under **MIT OR Apache-2.0**, at your option.
See [LICENSE](LICENSE), [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE).

Games made with AuraRafi are separate works: their code, assets, story,
characters, music, branding and commercial terms remain with their authors
unless those authors explicitly publish them under another license.
