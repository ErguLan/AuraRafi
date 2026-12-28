# Modding and Extension Boundaries

This document consolidates the former C++ FFI modding guide and the Complements
API guide, and states clearly what is active today versus what is a prepared
contract. It must not be read as a promise that a dropped file, DLL, or
complement is mounted automatically.

## Status summary

| Extension path | Status | Where it lives | What it can do today |
| :--- | :--- | :--- | :--- |
| Data-driven electrical components | **Active** | `.ron` files under project `ElectricalAssets/` loaded by `ComponentLibrary::load_external_assets()` | Add components without compiling code. |
| Rust electrical extensions | **Active** | `raf_electronics::extensions` (`register_component_template`, `register_drc_rule`) | Register component templates and external DRC/ERC rules; merged by `ComponentLibrary::default_library()` and `run_drc`. |
| Gameplay scripts | **Active** | Attached `.rhai` files on `SceneNode.scripts`; shared Host API in `raf_script` | Author entity behavior with the documented lifecycle and Host API. See [SCRIPTING_GUIDE.md](SCRIPTING_GUIDE.md) and [SCRIPTING_INTERNALS.md](SCRIPTING_INTERNALS.md). |
| Complements (`EngineComplement`) | **Prepared** | `crates/raf_core/src/complement.rs` (`EngineComplement`, `ComplementRegistry`, `ComplementContext`, `ComplementDomain`, `ComplementPresentation`) | Contract for UI/domain/lifecycle extension. The native application does not automatically mount a live registry; a host must explicitly own, register, and route it. |
| C++ native DLL plugins | **Not active in Play** | Historical design in git history; no current loader | Previously sketched an `extern "C"` DLL with a JSON command-bus callback. It is not an executable path in this workspace. |
| WASM compiled-language modules | **Prepared seam** | `crates/raf_script/src/backends/{wasm_contract.rs,wasm_backend.rs,wasm_host.rs}` | Typed `HostOperation` bridge and provider traits exist. No compiler or executor provider is installed; Play accepts Rhai only. |
| Agent JSON tool registry | **Not part of Complements** | Shared command kernel and Agent tool packs in `raf_editor`/`raf_ai` | Do not bind `ComplementContext` directly to Agent tools. Future macro tools must use the shared command protocol, explicit permissions, and the native host lifecycle. |

## 1. Complements (prepared UI/lifecycle contract)

`EngineComplement` separates domain, presentation, and lifecycle for an
optional extension:

- `id`, `name`, `domain()` (`Universal`, `Games`, `Electronics`),
  `presentation()` (`BottomTab`, `Headless`, etc.), `draw_ui(...)`,
  `on_update(...)` (as applicable by the host contract).
- Domain isolation: a complement declaring a domain only appears in projects of
  that domain; `Universal` is explicit.
- The contract exposes domain state only. A retained RafUI surface should bind
  typed actions to that state through the host; do not build a second visual
  stack inside `draw_ui`.
- A host that owns a `ComplementRegistry` must register complements at its
  composition boundary. The current native application does not do this
  automatically. Do not paste registration into an arbitrary panel or assume a
  dropped source file mounts UI.

Minimal shape (illustrative; compiles only where a host mounts the registry):

```rust
use raf_core::complement::{
    ComplementContext, ComplementDomain, ComplementPresentation, EngineComplement,
};

pub struct WeatherComplement {
    intensity: f32,
}

impl EngineComplement for WeatherComplement {
    fn id(&self) -> &str { "weather_mod" }
    fn name(&self) -> &str { "Weather Control" }
    fn domain(&self) -> ComplementDomain { ComplementDomain::Games }
    fn presentation(&self) -> ComplementPresentation { ComplementPresentation::BottomTab }
    fn draw_ui(&mut self, context: &mut ComplementContext) {
        // Bind state to a retained RafUI surface through the host;
        // this hook is not a second domain/UI ownership path.
        let _ = context;
    }
}
```

A host mounting the registry would explicitly create `ComplementRegistry::new()`
and register the boxed complement inside the workbench lifecycle. That mounting
integration is required work, not existing automatic behavior.

## 2. Electronics extension hooks (active)

Electronics has an active extension layer independent of the prepared UI
complement registry.

### Component templates

```rust
use raf_electronics::{
    register_component_template, ComponentTemplate, ElectronicComponent,
};

register_component_template(ComponentTemplate {
    name: "Thermistor NTC".to_string(),
    category: "Sensors".to_string(),
    description: "Added by a Rust extension".to_string(),
    template: ElectronicComponent::resistor("10k"),
});
```

Registered templates are merged into the component library when the schematic
editor boots its library. Data-only components should ship `.ron` files under
`ElectricalAssets/` instead of adding code.

### External DRC/ERC rules

```rust
use raf_electronics::{register_drc_rule, DrcIssue, DrcSeverity, ElectricalRule, Schematic};

struct SchoolRule;

impl ElectricalRule for SchoolRule {
    fn id(&self) -> &str { "school_voltage_limit" }
    fn check(&self, schematic: &Schematic) -> Vec<DrcIssue> {
        let _ = schematic;
        vec![DrcIssue {
            severity: DrcSeverity::Info,
            rule: self.id().to_string(),
            message: "Example external rule".to_string(),
            components: vec![],
            location: None,
        }]
    }
}

register_drc_rule(Box::new(SchoolRule));
```

`run_drc` executes built-in checks first, then registered external rules.
Electrical hooks are designed first for Rust/source extensions inside the
workspace; they are not yet a stable dynamic-library ABI. See
[ELECTRONICS.md](ELECTRONICS.md) for the domain contract.

## 3. C++/DLL native plugins (historical boundary, not active)

An earlier design proposed loading `.dll`/`.so` plugins that export functions
such as plugin name/domain/init/update and submit JSON commands through a
`CApiCommandBus` callback (`submit_json_command`). That design is retained in
git history only as historical context:

- No active loader mounts arbitrary DLLs for Play or editor execution.
- It had no sandbox; a bad native module can crash the engine. It had ABI
  fragility and no hot-reload story.
- It only proposed command submission; it could not register electrical
  components or DRC rules directly.
- Do not present a C++ example as runnable gameplay support. Native runtime
  behavior today is Rhai through the shared Host API; compiled-language support
  is the prepared WASM seam below.

## 4. WASM compiled-language seam (prepared, no provider installed)

`SCRIPTING_INTERNALS.md` documents the exact contracts. Summary:

- Play accepts Rhai attachments only. Attaching `.rs`, `.cpp`, `.wasm`, or
  changing an "Allow WASM" style setting does not install a compiler/executor
  or make the source executable.
- `wasm_contract.rs` defines bounded build/compile/execute contracts;
  `wasm_backend.rs` owns provider injection and attachment lifecycle wrappers;
  `wasm_host.rs` exposes typed `HostOperation` requests through the shared Host
  API.
- Installing a provider requires explicit engine integration: choose/implement a
  `WasmToolchain`/`WasmExecutor`, validate modules/imports/memory/fuel/deadlines,
  wire module bindings into the single runtime scheduler, and preserve the
  existing lifecycle/contact/event/preparation boundary. Do not create a second
  simulation loop.
- Historical raw-slot Host ABI sketches are not stable serialization contracts;
  final import/export signatures and memory encoding must be specified with the
  chosen provider.

## 5. Choosing a path

| Need | Use |
| :--- | :--- |
| Add schematic components without code | `.ron` assets in `ElectricalAssets/` |
| Add a new electrical part or DRC/ERC rule for workspace extensions | `raf_electronics::register_component_template` / `register_drc_rule` |
| Author gameplay behavior in a project | Attached Rhai with the shared Host API |
| Add editor UI or lifecycle extension | Prepared `EngineComplement` contract; requires host mounting first |
| Ship a compiled high-performance guest | Prepared WASM seam; requires provider integration first |
| Call engine features from automation | Shared command kernel (Console, Agent, CLI, MCP), not a plugin-local mutation path |
| Patch behavior in a game project | Rhai source/parameters and project commands; never edit engine internals for game-specific content |

## References

- [ELECTRONICS.md](ELECTRONICS.md) — active electrical model and extension hooks.
- [SCRIPTING_GUIDE.md](SCRIPTING_GUIDE.md) — executable Rhai workflow.
- [SCRIPTING_INTERNALS.md](SCRIPTING_INTERNALS.md) — Host API, lifecycle, WASM
  seams and limits.
- [AGENT_CLI_MCP_EXPANSION.md](AGENT_CLI_MCP_EXPANSION.md) — shared command
  kernel and tool boundary.