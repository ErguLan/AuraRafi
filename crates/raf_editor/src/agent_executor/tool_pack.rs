//! Contextual Agent tool pack assembly, allowlists, and capability routing.

use std::collections::HashMap;

use raf_ai::agent_runtime::{AgentToolKind, AgentToolResult, ToolExecutionMode};
use raf_ai::openai_client::OpenAiTool;
use raf_ai::provider::AgentMode;
use raf_core::project::ProjectType;
use raf_core::Language;
use serde_json::{Map, Value};

use crate::commands::catalog::{CommandCatalog, CommandDefinition};

use super::intent::{catalog_tool_kind, classify_prompt, order_contextual_tools, PromptIntent};
use super::schemas::{
    boolean_schema, command_to_openai_tool, enum_schema, expected_scene_state_schema,
    integer_schema, localized_native_tool_description, number_schema, object_schema, openai_tool,
    paginated_schema, sanitize_tool_name, semantic_tags_schema, string_schema,
};
use super::scripting::add_game_scripting_tools;
use super::world_build::{
    add_game_mutation_tools, add_game_program_tools, normalize_scene_arguments,
};
use super::AgentToolExecutor;
#[derive(Debug, Clone)]
pub struct AgentToolRoute {
    pub command_name: Option<String>,
    pub kind: AgentToolKind,
}

/// Hard bound for the contextual pack. Provider quality degrades sharply when
/// every command is advertised, so the pack stays deterministic and bounded.
const MAX_CONTEXTUAL_TOOLS: usize = 76;

#[derive(Debug, Clone, Default)]
pub struct AgentToolPack {
    pub tools: Vec<OpenAiTool>,
    pub routes: HashMap<String, AgentToolRoute>,
    /// Tool names withheld by the per-turn contextual budget, in the same
    /// deterministic order they had in the pack. Empty when nothing was cut.
    pub dropped_tools: Vec<String>,
    language: Language,
}

impl AgentToolPack {
    fn has_tool(&self, name: &str) -> bool {
        self.routes.contains_key(name)
    }

    /// Compact model-facing note listing the tools withheld by the budget.
    /// The pack is rebuilt per turn, so the note is always current.
    pub fn dropped_tools_note(&self) -> Option<String> {
        if self.dropped_tools.is_empty() {
            return None;
        }
        Some(format!(
            "Per-turn contextual budget note: {} tool(s) were withheld from this request because the pack is limited to {} tools: {}. They still exist in the engine; do not call them in this turn, do not guess their schemas, and do not report them as permanently unavailable. Use the advertised tools. If you need a specific command, call capabilities_search and then capabilities_call with its exact catalog name; withheld tools return when the turn's pack includes them.",
            self.dropped_tools.len(),
            MAX_CONTEXTUAL_TOOLS,
            self.dropped_tools.join(", "),
        ))
    }

    /// Attach the withheld list to the capability search tool, which is the
    /// tool a model re-reads before asking for anything outside the pack.
    fn annotate_dropped_tools(&mut self) {
        let Some(note) = self.dropped_tools_note() else {
            return;
        };
        let Some(tool) = self
            .tools
            .iter_mut()
            .find(|tool| tool.function.name == "capabilities_search")
        else {
            return;
        };
        if let Some(description) = tool.function.description.as_mut() {
            if !description.contains("Per-turn contextual budget note:") {
                description.push(' ');
                description.push_str(&note);
            }
        }
    }

    pub(super) fn push_native(
        &mut self,
        name: &str,
        description: &str,
        parameters: Value,
        kind: AgentToolKind,
        command_name: Option<&str>,
    ) {
        if self.has_tool(name) {
            return;
        }
        let description = localized_native_tool_description(name, description, self.language);
        self.tools.push(openai_tool(name, &description, parameters));
        self.routes.insert(
            name.to_string(),
            AgentToolRoute {
                command_name: command_name.map(str::to_string),
                kind,
            },
        );
    }

    pub(super) fn push_catalog(
        &mut self,
        command: &CommandDefinition,
        language: Language,
        kind: AgentToolKind,
    ) {
        let name = sanitize_tool_name(&command.name);
        if self.has_tool(&name) {
            return;
        }
        self.tools
            .push(command_to_openai_tool(&name, command, language));
        self.routes.insert(
            name,
            AgentToolRoute {
                command_name: Some(command.name.clone()),
                kind,
            },
        );
    }
}

pub(super) fn build_tool_pack(
    catalog: &CommandCatalog,
    language: Language,
    project_type: Option<ProjectType>,
    mode: AgentMode,
    prompt: &str,
) -> AgentToolPack {
    let intent = classify_prompt(prompt);
    let mut pack = AgentToolPack {
        language,
        ..AgentToolPack::default()
    };
    add_project_read_tools(&mut pack, intent, project_type);
    add_agent_question_tool(&mut pack);
    if project_type.is_some() {
        pack.push_native(
            "image_open",
            "Read a project-relative PNG, JPEG or WebP and attach its pixels as evidence. Use this for saved captures, assets and other images inside the active project.",
            object_schema(
                Map::from_iter([("path".to_string(), string_schema("Project-relative image path"))]),
                &["path"],
            ),
            AgentToolKind::Read,
            None,
        );
    }
    if project_type.is_some() && mode != AgentMode::Inspect {
        pack.push_native(
            "project_rename",
            "Rename the project display name stored in project.ron. This never renames the project folder; use it after asking the user for a name.",
            object_schema(
                Map::from_iter([(
                    "name".to_string(),
                    string_schema("New project display name."),
                )]),
                &["name"],
            ),
            AgentToolKind::Mutation,
            None,
        );
    }
    if project_type == Some(ProjectType::Game) {
        add_performance_tools(&mut pack);
        add_build_contract_tools(&mut pack, catalog, language, mode);
    }
    if project_type.is_some() && mode != AgentMode::Inspect && intent.assets {
        add_asset_generation_tools(&mut pack);
    }

    match project_type {
        Some(ProjectType::Game) => {
            super::modeling::add_tools(&mut pack, mode);
            if intent.game_ui {
                for name in [
                    "ui.document.read",
                    "ui.document.create",
                    "ui.document.apply",
                    "ui.document.undo",
                ] {
                    let kind = if name == "ui.document.read" {
                        AgentToolKind::Read
                    } else {
                        AgentToolKind::Mutation
                    };
                    if kind == AgentToolKind::Read || mode != AgentMode::Inspect {
                        if let Some(command) = catalog.find(name) {
                            pack.push_catalog(command, language, kind);
                        }
                    }
                }
            }
            for &name in &["lighting.inspect", "lighting.set", "lighting.reset"][..] {
                let kind = if name == "lighting.inspect" {
                    AgentToolKind::Read
                } else {
                    AgentToolKind::Mutation
                };
                if kind == AgentToolKind::Read || mode != AgentMode::Inspect {
                    if let Some(command) = catalog.find(name) {
                        pack.push_catalog(command, language, kind);
                    }
                }
            }
            // A prompt such as "un supermercado" has no explicit authoring
            // verb, but it still needs the construction surface. The core
            // pack is therefore mode-gated, not keyword-gated.
            if mode != AgentMode::Inspect {
                add_game_mutation_tools(
                    &mut pack,
                    PromptIntent {
                        authoring: true,
                        ..intent
                    },
                );
                add_game_program_tools(&mut pack);
            }
            add_game_scripting_tools(&mut pack, catalog, language, mode);
            // Runtime evidence is read-only and must never depend on the
            // prompt spelling "runtime". Every Game turn can inspect state,
            // capture deterministic frames and probe the last report; only
            // control (play/pause/step/stop) stays intent-gated.
            add_runtime_read_tools(&mut pack);
            if intent.runtime && mode != AgentMode::Inspect {
                add_runtime_tools(&mut pack, mode);
            }
            if intent.settings && mode != AgentMode::Inspect {
                add_project_settings_tools(&mut pack);
            }
        }
        Some(ProjectType::Electronics) => {
            pack.push_native("electronics_lab_simulate",
                    "Run cancellable DC analysis of the current schematic. Returns currents and pin voltages with convergence evidence.",
                    serde_json::json!({"type":"object","properties":{},"additionalProperties":false}), AgentToolKind::Read, None);
            pack.push_native("electronics_lab_probe",
                    "Read a page of DC measurements. Optionally filter by component reference or UUID. Check stale before comparing.",
                    serde_json::json!({"type":"object","properties":{"component":{"type":"string"},"offset":{"type":"integer","minimum":0}},"additionalProperties":false}), AgentToolKind::Read, None);
            pack.push_native("electronics_lab_signals",
                    "Inspect serial status and latest measured channels for the active Electronics document.",
                    serde_json::json!({"type":"object","properties":{},"additionalProperties":false}), AgentToolKind::Read, None);
            let names: &[&str] = if mode != AgentMode::Inspect && intent.authoring {
                if intent.pcb {
                    &[
                        "pcb.describe",
                        "pcb.sync",
                        "pcb.route_airwire",
                        "pcb.set_board",
                        "pcb.move",
                        "pcb.rotate",
                    ]
                } else {
                    &[
                        "electronics.describe",
                        "electronics.add_part",
                        "electronics.wire",
                        "electronics.set_value",
                        "electronics.rotate",
                        "electronics.delete",
                        "electronics.generate_circuit",
                        "electronics.autolayout",
                    ]
                }
            } else {
                &[
                    "electronics.describe",
                    "electronics.netlist",
                    "electronics.bom",
                    "pcb.describe",
                ]
            };
            for name in names {
                if let Some(command) = catalog.find(name) {
                    pack.push_catalog(command, language, catalog_tool_kind(command));
                }
            }
        }
        None => {}
    }
    if project_type.is_some() && mode != AgentMode::Inspect {
        if intent.sessions {
            add_session_tools(&mut pack);
        }
        if intent.asset_manage {
            add_asset_admin_tools(&mut pack);
        }
    }

    // Provider quality degrades sharply when every command is advertised.
    // Keep the contextual pack bounded and deterministic.
    order_contextual_tools(&mut pack.tools);
    // Intent-critical scripting must survive the contextual tool budget.
    // Stable sorting retains the perception/scene order within each group.
    if intent.scripting
        || intent.gameplay
        || intent.authoring
        || pack.has_tool("script_api_catalog")
    {
        pack.tools.sort_by_key(|tool| {
            !(matches!(
                tool.function.name.as_str(),
                "script_write"
                    | "script_create"
                    | "script_attach"
                    | "script_detach"
                    | "script_validate"
                    | "script_run"
                    | "script_api_catalog"
                    | "behavior_attach"
                    | "behavior_detach"
                    | "behavior_parameter"
                    | "prefab_capture"
                    | "prefab_instantiate"
                    | "assembly_revert"
                    | "assembly_update"
                    | "assembly_make_unique"
                    | "game_completion_audit"
                    | "external_studio_generate"
                    | "external_studio_generate_model"
                    | "external_studio_install"
                    | "asset_generate_local_png"
                    | "asset_generate_image"
                    | "lighting_inspect"
                    | "lighting_set"
                    | "lighting_reset"
                    | "mesh_edit"
            ) || ((intent.authoring || intent.gameplay)
                && matches!(
                    tool.function.name.as_str(),
                    "scene_build"
                        | "scene_reconcile"
                        | "scene_batch"
                        | "scene_verify"
                        | "scene_create"
                        | "scene_create_group"
                        | "scene_reparent"
                        | "scene_repair"
                        | "scene_inspect"
                        | "project_health"
                )))
        });
    }
    // Perception, gameplay, lighting, and capture must coexist for a
    // complete game request. The pack has to stay bounded, and scripting,
    // the authoring core, World Program tools, runtime feedback and the
    // closure tools (light_create/update, mesh, audio and camera_activate)
    // now share the same 76-tool contract. Every priority tool is ordered
    // ahead of optional helpers; anything still withheld is recorded in
    // dropped_tools and reported to the model instead of disappearing
    // silently.
    // Mesh, Assembly and runtime tools share the same hard context safeguard.
    // Runtime/asset/session helpers are intent-gated so they cannot displace
    // the authoring core in unrelated turns.
    if pack.tools.len() > MAX_CONTEXTUAL_TOOLS {
        // Record exactly what the budget withheld before dropping it. Silent
        // truncation left the model unable to tell a missing tool from a
        // nonexistent one, which is how runtime evidence went unseen.
        let dropped = pack.tools.split_off(MAX_CONTEXTUAL_TOOLS);
        pack.dropped_tools = dropped
            .iter()
            .map(|tool| tool.function.name.clone())
            .collect();
        let visible = pack
            .tools
            .iter()
            .map(|tool| tool.function.name.as_str())
            .collect::<std::collections::HashSet<_>>();
        pack.routes
            .retain(|name, _| visible.contains(name.as_str()));
        pack.annotate_dropped_tools();
    }
    pack
}

fn add_asset_generation_tools(pack: &mut AgentToolPack) {
    let image_schema = object_schema(Map::from_iter([
        ("prompt", string_schema("Describe the image to generate.")),
        ("name", string_schema("Project image name; never a host path.")),
        ("size", enum_schema("Image proportions.", &["square", "landscape", "portrait"])),
        ("transparent", serde_json::json!({"type": "boolean"})),
        ("model", string_schema("Optional explicitly chosen native image generator ID. Omit to use the current conversation model; never invent or silently replace it.")),
    ].map(|(key, value)| (key.to_string(), value))), &["prompt", "name"]);
    pack.push_native("asset_generate_image", "Generate an image with the current conversation provider/model. Output capabilities are discovered, not guessed. Waits for real PNG output in assets/generated. If unsupported, choose local PNG or a configured external studio.", image_schema.clone(), AgentToolKind::Mutation, Some("asset.generate_image"));
    pack.push_native("external_studio_generate", "Generate a complex image in the separately installed, user-configured studio using its CLI. Waits for the result in project Assets. Does not bundle an application or change model settings.", image_schema, AgentToolKind::Mutation, None);
    pack.push_native("asset_generate_local_png", "Generate a usable local procedural PNG with the existing icon/badge/sprite/texture presets. No provider request or cost.",
        object_schema(Map::from_iter([
            ("prompt", string_schema("Local image description.")),
            ("name", string_schema("Project image name.")),
            ("size", enum_schema("Image proportions.", &["square", "landscape", "portrait"])),
            ("style", enum_schema("Existing local preset.", &["icon", "badge", "sprite", "texture"])),
            ("transparent", serde_json::json!({"type": "boolean"})),
        ].map(|(key, value)| (key.to_string(), value))), &["prompt", "name"]), AgentToolKind::Mutation, Some("asset.generate_local_png"));
    pack.push_native(
        "particles_generate",
        "Create a data-driven .rafparticle asset in assets/particles. Prefer a built-in template for common effects, or pass a complete ParticleSystemAsset definition with emitters, curves and budgets. Validates and clamps values; never overwrites an existing asset. Use a project-relative texture such as particles/textures/soft.png.",
        object_schema(
            Map::from_iter([
                (
                    "name",
                    string_schema("Project particle asset name; never a host path."),
                ),
                (
                    "template",
                    enum_schema(
                        "Built-in template used when `definition` is omitted.",
                        &["blank", "fire", "smoke", "sparks", "rain", "dust", "magic"],
                    ),
                ),
                (
                    "definition",
                    serde_json::json!({
                        "type": "object",
                        "description": "Complete ParticleSystemAsset JSON. Takes precedence over `template`."
                    }),
                ),
            ]
            .map(|(key, value)| (key.to_string(), value))),
            &["name"],
        ),
        AgentToolKind::Mutation,
        Some("particles.generate"),
    );
    pack.push_native("external_studio_install", "Download the public Git repository configured by the user in AI Providers into its separate installation directory. Never overwrites a directory or installs dependencies/runs package hooks. Use before external generation when not installed.", object_schema(Map::new(), &[]), AgentToolKind::Mutation, None);
}

fn add_project_read_tools(
    pack: &mut AgentToolPack,
    intent: PromptIntent,
    project_type: Option<ProjectType>,
) {
    pack.push_native(
        "project_summary",
        "Read a compact snapshot of the open project, active session, selection, scene, assets, scripts, revision, and warnings.",
        object_schema(Map::new(), &[]),
        AgentToolKind::Read,
        None,
    );
    if project_type == Some(ProjectType::Game) {
        pack.push_native(
            "scene_outline",
            "Read the native scene hierarchy with stable IDs, UUIDs, names, paths, parent/child counts, local transforms, world positions, assets, and scripts. Paginated.",
            paginated_schema(&[
                ("root", string_schema("Optional root ID, UUID, name, or path.")),
                ("depth", integer_schema("Maximum hierarchy depth.", 1, 16)),
            ]),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_digest",
            "Read one compact but complete scene snapshot: counts, hierarchy roots, world bounds, cameras, component coverage, top semantic roles/tags, optional overlaps and a cursor for large scopes. Use this before planning a world instead of chaining many read calls.",
            paginated_schema(&[
                ("root", string_schema("Optional root ID, UUID, name, or path.")),
                (
                    "check_collisions",
                    boolean_schema("Include a bounded overlap summary; defaults to false."),
                ),
            ]),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_query",
            "Find scene entities by name, path, kind, semantic role, exact tags, source asset, or current selection without scanning files.",
            paginated_schema(&[
                ("query", string_schema("Name, path, or asset query.")),
                ("kind", string_schema("Optional primitive or folder kind.")),
                ("semantic_role", string_schema("Exact semantic role or parent role prefix.")),
                ("tags", semantic_tags_schema()),
                ("match_all_tags", boolean_schema("Require every tag; defaults to true.")),
                ("selected", boolean_schema("Only search the current selection.")),
            ]),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_spatial_map",
            "Read world-space bounds, overall extents, visible renderable entities, and conservative overlaps for a bounded scene scope. Use it before arranging real spaces.",
            paginated_schema(&[
                (
                    "root",
                    string_schema("Optional root ID, UUID, name, or path to scope the map."),
                ),
                (
                    "include_hidden",
                    boolean_schema("Include hidden renderable entities; defaults to false."),
                ),
                (
                    "check_collisions",
                    boolean_schema("Check conservative world-space AABB overlaps; defaults to true."),
                ),
            ]),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_check_overlaps",
            "Check a bounded scene scope for conservative world-space overlaps. Returns penetration depth and a suggested scene_snap repair for every pair.",
            object_schema(
                Map::from_iter([
                    ("root".to_string(), string_schema("Optional root ID, UUID, name, or path.")),
                    ("include_hidden".to_string(), boolean_schema("Include hidden renderable entities.")),
                    ("margin".to_string(), number_schema("Extra separation after repair.", 0.0, 100.0)),
                    ("max_pairs".to_string(), integer_schema("Maximum overlap pairs returned.", 1, 256)),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_navigation_audit",
            "Static walkability and reachability audit. Samples authored AABBs into a bounded grid, expands obstacles by an agent radius and BFS-checks spawn-to-goal reachability without starting Play or Runtime.",
            object_schema(
                Map::from_iter([
                    ("root".to_string(), string_schema("Optional root ID, UUID, name, or path.")),
                    ("spawn".to_string(), string_schema("Spawn entity target; inferred from spawn-tagged nodes when omitted.")),
                    ("goals".to_string(), serde_json::json!({"type":"array","items":{"type":"string"},"maxItems":32,"description":"Goal entities; inferred from goal/checkpoint/exit tags when omitted."})),
                    ("resolution".to_string(), number_schema("Grid resolution in metres.", 0.1, 8.0)),
                    ("agent_radius".to_string(), number_schema("Agent clearance radius in metres.", 0.0, 8.0)),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_diff",
            "Read retained semantic scene changes since an Agent revision, including created, updated and deleted UUIDs.",
            object_schema(
                Map::from_iter([(
                    "from_revision".to_string(),
                    integer_schema("Known revision to compare from.", 0, i32::MAX as i64),
                )]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        if intent.assets || intent.prefab || intent.gameplay {
            pack.push_native(
                "mesh_asset_inspect",
                "Inspect a static .glb or .gltf mesh asset before placement: decoded node count, mesh/material summary, local bounds and unit scale. The path is relative to the project assets directory. This is not the generic asset catalog.",
                object_schema(
                    Map::from_iter([(
                        "path".to_string(),
                        string_schema("Mesh path under assets, for example models/shelf.glb."),
                    )]),
                    &["path"],
                ),
                AgentToolKind::Read,
                Some("game.mesh_asset"),
            );
        }
        pack.push_native(
            "scene_design_audit",
            "Audit whether a bounded scene scope reads as an intentional real-world place: floor, enclosure, entrance, circulation, primary modules, details, imported 3D assets, authored point/spot lights, an active camera and meaningful 3D extent. This is read-only evidence for the next repair step.",
            object_schema(
                Map::from_iter([
                    (
                        "root".to_string(),
                        string_schema("Optional root ID, UUID, name, or path to scope the audit."),
                    ),
                    (
                        "required_features".to_string(),
                        serde_json::json!({
                            "type": "array",
                            "items": {"type": "string", "enum": ["floor", "enclosure", "entrance", "circulation", "roof", "primary_modules", "details"]},
                            "maxItems": 7
                        }),
                    ),
                    (
                        "design_profile".to_string(),
                        serde_json::json!({
                            "type": "string",
                            "description": "Optional place contract used to choose the required design envelope.",
                            "enum": ["generic", "real_world", "building", "store", "supermarket", "parking", "outdoor"]
                        }),
                    ),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_inspect",
            "Inspect exact entities using stable IDs, UUIDs, names, or paths. Returns local/world transforms, hierarchy, primitive, color, asset, script, visibility, and variables.",
            object_schema(
                Map::from_iter([
                    ("target".to_string(), string_schema("One entity target.")),
                    (
                        "targets".to_string(),
                        serde_json::json!({
                            "type": "array",
                            "items": {"type": "string"},
                            "maxItems": 32
                        }),
                    ),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "selection_get",
            "Read the current scene selection with stable IDs, UUIDs, names, paths, and compact entity details.",
            object_schema(Map::new(), &[]),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "viewport_capture",
            "Capture the Game scene as a PNG artifact for visual inspection. Use view=current for the last editor frame or front/back/left/right/top/bottom/isometric/custom to render a framed angle. preset=contact_sheet renders four angles into one bounded image. preset=top_down_map renders a metric XZ schematic with world bounds, collider outlines, grid and labels, and returns structured map metadata. Targets default to the current selection; frame=scene fits the whole scene. Images are automatically attached to your next model turn when the model accepts images. This never starts Play mode or changes the scene.",
            object_schema(
                Map::from_iter([
                    (
                        "refresh".to_string(),
                        boolean_schema("Request a fresh live frame before the capture."),
                    ),
                    (
                        "preset".to_string(),
                        enum_schema(
                            "Capture preset. contact_sheet renders four angles into one bounded image; top_down_map renders a metric XZ schematic with bounds, colliders, grid and labels.",
                            &["single", "contact_sheet", "top_down_map"],
                        ),
                    ),
                    (
                        "contact_sheet".to_string(),
                        boolean_schema("Shortcut for preset=contact_sheet."),
                    ),
                    (
                        "top_down".to_string(),
                        boolean_schema("Shortcut for preset=top_down_map."),
                    ),
                    (
                        "overlays".to_string(),
                        serde_json::json!({
                            "type":"array",
                            "items":{"type":"string","enum":["all","bounds","colliders","grid","labels"]},
                            "maxItems":5,
                            "description":"Top-down overlays. Defaults to all."
                        }),
                    ),
                    (
                        "grid".to_string(),
                        number_schema("Top-down world grid spacing in metres; omitted uses an automatic metric step.", 0.05, 10_000.0),
                    ),
                    (
                        "view".to_string(),
                        enum_schema(
                            "Capture angle. current preserves the last editor frame; other values frame the target or selection offscreen.",
                            &[
                                "current", "front", "back", "left", "right", "top", "bottom",
                                "isometric", "custom",
                            ],
                        ),
                    ),
                    (
                        "frame".to_string(),
                        enum_schema("Capture scope.", &["selection", "scene"]),
                    ),
                    (
                        "target".to_string(),
                        string_schema("Entity, group, UUID, path, or stable key to frame."),
                    ),
                    (
                        "targets".to_string(),
                        serde_json::json!({
                            "type": "array",
                            "items": {"type": "string"},
                            "maxItems": 64,
                            "description": "Entities or groups to frame together. Omit to use the selection."
                        }),
                    ),
                    (
                        "yaw_deg".to_string(),
                        number_schema("Custom horizontal angle in degrees.", -360.0, 360.0),
                    ),
                    (
                        "pitch_deg".to_string(),
                        number_schema("Custom vertical angle in degrees.", -89.0, 89.0),
                    ),
                    (
                        "distance".to_string(),
                        number_schema("Optional explicit camera distance in metres.", 0.1, 100_000.0),
                    ),
                    (
                        "padding".to_string(),
                        number_schema("Framing padding multiplier.", 1.0, 3.0),
                    ),
                    (
                        "width".to_string(),
                        integer_schema("Image width in pixels.", 128, 1_024),
                    ),
                    (
                        "height".to_string(),
                        integer_schema("Image height in pixels.", 128, 1_024),
                    ),
                    (
                        "highlight_selection".to_string(),
                        boolean_schema("Outline the framed selection in the capture."),
                    ),
                    (
                        "label".to_string(),
                        string_schema("Optional human-readable evidence label."),
                    ),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "scene_visual_review",
            "Ask the configured vision-capable reviewer model to inspect one to four project capture artifacts and return structured scores, findings and fixes. Use this when the active Agent model is text-only or when a second visual opinion is useful. If no vision model is available it returns a structured `vision_unavailable` fallback and never blocks the task.",
            object_schema(
                Map::from_iter([
                    (
                        "images".to_string(),
                        serde_json::json!({
                            "type":"array",
                            "items":{"type":"string"},
                            "maxItems":4,
                            "description":"Project-relative PNG capture paths, for example .aura_rafi/agent_artifacts/viewport-....png."
                        }),
                    ),
                    (
                        "image".to_string(),
                        string_schema("Optional single project-relative PNG capture path."),
                    ),
                    (
                        "focus".to_string(),
                        string_schema("Optional review focus such as entrance readability, aisle width or lighting."),
                    ),
                    (
                        "brief".to_string(),
                        serde_json::json!({"type":"object","description":"Optional world brief; the active project brief is used when omitted."}),
                    ),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
    }
    pack.push_native(
        "assets_catalog",
        "Read the worker-backed imported asset catalog, including type, usage, and entities using each asset. Does not scan internal Agent files.",
        paginated_schema(&[
            ("query", string_schema("Optional asset name or path query.")),
            (
                "usage",
                enum_schema("Usage filter.", &["all", "used", "unused"]),
            ),
            (
                "kind",
                enum_schema(
                    "Asset type filter.",
                    &["image", "model", "audio", "script", "data", "file"],
                ),
            ),
        ]),
        AgentToolKind::Read,
        None,
    );
    if project_type == Some(ProjectType::Game) && (intent.authoring || intent.assets) {
        pack.push_native(
            "assets_recommend",
            "Rank imported assets using available authored dimensions, semantic roles, style, material names, triangle budgets and name/type evidence. Missing metadata stays unknown; inspect candidates before placement.",
            object_schema(
                Map::from_iter([
                    ("intent".to_string(), string_schema("What is needed, such as supermarket shelf or checkout counter.")),
                    ("kind".to_string(), enum_schema("Optional preferred asset kind.", &["image", "model", "audio", "script", "data", "file"])),
                    ("dimensions".to_string(), serde_json::json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","exclusiveMinimum":0},"description":"Desired local X/Y/Z size in meters."})),
                    ("style".to_string(), string_schema("Desired authored style, not inferred from pixels.")),
                    ("max_triangles".to_string(), integer_schema("Preferred per-asset triangle budget.",1,1_000_000)),
                    ("up".into(), serde_json::json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("forward".into(), serde_json::json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("surface_normal".into(), serde_json::json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
                    ("with_previews".into(), boolean_schema("Attach available bounded PNG previews for visual comparison.")),
                    ("limit".to_string(), integer_schema("Maximum recommendations.", 1, 24)),
                ]),
                &["intent"],
            ),
            AgentToolKind::Read,
            None,
        );
    }
    if !intent.authoring || intent.prefab || intent.assets {
        pack.push_native(
            "asset_inspect",
            "Inspect one imported asset by path and report its type, usage, and scene references.",
            object_schema(
                Map::from_iter([("target".to_string(), string_schema("Imported asset path."))]),
                &["target"],
            ),
            AgentToolKind::Read,
            None,
        );
    }
    if intent.scripting || intent.gameplay || !intent.authoring {
        pack.push_native(
            "scripts_catalog",
            "List project scripts and the scene entities that reference each script.",
            paginated_schema(&[("query", string_schema("Optional script query."))]),
            AgentToolKind::Read,
            None,
        );
    }
    if project_type == Some(ProjectType::Game) {
        pack.push_native(
            "project_health",
            "Check the requested scene scope for duplicate names, broken hierarchy links, invalid display names, missing imported assets, and missing attached scripts. Use root for a focused audit.",
            object_schema(
                Map::from_iter([
                    ("root".to_string(), string_schema("Optional root ID, UUID, name, or path to scope the audit.")),
                    ("strict".to_string(), boolean_schema("Also enforce unique names within the scope.")),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
        pack.push_native(
            "game_completion_audit",
            "Audit whether the Game foundation is actually playable rather than geometry alone. Reports renderable geometry, imported 3D mesh assets, entity point/spot lights, the active look-through camera and startup camera, authored world lighting, attached scripts, gameplay signals, enabled systems, missing pieces, and the next required actions. Call this after a gameplay build and before claiming completion.",
            object_schema(Map::new(), &[]),
            AgentToolKind::Read,
            None,
        );
    }
    if project_type == Some(ProjectType::Game) {
        pack.push_native(
            "scene_verify",
            "Verify exact scene targets, scope counts, hierarchy links, finite transforms, primitive types, transforms, colors, and optional AABB collisions after an operation.",
            object_schema(
                Map::from_iter([
                    (
                        "root".to_string(),
                        string_schema("Optional root ID, UUID, name, or path to scope the verification."),
                    ),
                    (
                        "targets".to_string(),
                        serde_json::json!({"type": "array", "items": {"type": "string"}, "maxItems": 64}),
                    ),
                    (
                        "expected_count".to_string(),
                        integer_schema("Expected number of matching targets.", 0, 10000),
                    ),
                    (
                        "expected".to_string(),
                        expected_scene_state_schema(),
                    ),
                    (
                        "expected_names".to_string(),
                        serde_json::json!({"type": "array", "items": {"type": "string"}, "maxItems": 128}),
                    ),
                    (
                        "check_collisions".to_string(),
                        boolean_schema("Check conservative world-space AABB overlaps."),
                    ),
                    (
                        "strict".to_string(),
                        boolean_schema("Require unique names within the requested scope."),
                    ),
                ]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
    }
    if intent.capabilities || project_type.is_some() {
        pack.push_native(
            "capabilities_search",
            "Search the Agent tools currently available for this project, intent, and permission mode.",
            object_schema(
                Map::from_iter([(
                    "query".to_string(),
                    string_schema("Capability or command query."),
                )]),
                &[],
            ),
            AgentToolKind::Read,
            None,
        );
    }
}
impl AgentToolExecutor<'_> {
    pub(super) fn execute_capabilities_call(
        &mut self,
        call_id: &str,
        arguments: &Value,
        mode: ToolExecutionMode,
    ) -> Result<AgentToolResult, String> {
        let command_name = arguments
            .get("name")
            .or_else(|| arguments.get("command"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "capabilities_call requires a catalog command name.".to_string())?
            .trim_start_matches('/')
            .to_ascii_lowercase();
        let mut params = arguments
            .get("params")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        if !params.is_object() {
            return Err("capabilities_call.params must be a JSON object.".to_string());
        }
        match command_name.as_str() {
            "project.settings.set" => {
                return self.execute_project_settings_set(&params, mode);
            }
            "assets.delete" | "assets.refresh" => {
                if let Some(object) = params.as_object_mut() {
                    object.insert(
                        "action".to_string(),
                        serde_json::json!(if command_name == "assets.delete" {
                            "delete"
                        } else {
                            "refresh"
                        }),
                    );
                }
                return self.execute_assets_manage(&params, mode);
            }
            "session.create" | "session.rename" | "session.duplicate" | "session.mount_ui" => {
                let action = command_name.trim_start_matches("session.");
                if let Some(object) = params.as_object_mut() {
                    object.insert("action".to_string(), serde_json::json!(action));
                }
                return self.execute_session_manage(&params, mode);
            }
            "runtime.capture" => {
                return self.execute_runtime_capture(call_id, params);
            }
            "runtime.state" => {
                return Ok(self.execute_runtime_state());
            }
            "runtime.probe" => {
                return Ok(self.execute_runtime_probe(&params));
            }
            "runtime.play" | "runtime.resume" | "runtime.pause" | "runtime.step"
            | "runtime.stop" => {
                // resume is the alias of play; execute_runtime_control only
                // accepts play, pause, step and stop.
                let action = if command_name == "runtime.resume" {
                    "play"
                } else {
                    command_name.trim_start_matches("runtime.")
                };
                if let Some(object) = params.as_object_mut() {
                    object.insert("action".to_string(), serde_json::json!(action));
                }
                return self.execute_runtime_control(call_id, &params, mode);
            }
            _ => {}
        }
        // One truth: only the runtime commands handled above are reachable
        // through this escape hatch. Every other runtime.* name is rejected
        // instead of falling through to the authoring gateway.
        if command_name.starts_with("runtime.") {
            return Err(
                "Unsupported runtime capability. Use runtime.capture, runtime.state, runtime.probe, runtime.play, runtime.resume, runtime.pause, runtime.step or runtime.stop."
                    .to_string(),
            );
        }
        let command = self
            .catalog
            .find(&command_name)
            .ok_or_else(|| {
                format!(
                    "Unknown capability '{command_name}'. Call capabilities_search first; no command was executed."
                )
            })?
            .clone();
        let kind = catalog_tool_kind(&command);
        if kind == AgentToolKind::Mutation && mode == ToolExecutionMode::Inspect {
            return Err(format!(
                "Capability '{command_name}' is unavailable in Inspect mode."
            ));
        }
        if matches!(command.name.as_str(), "game.add" | "game.update") {
            normalize_scene_arguments(&mut params)?;
        }
        let routed_name = agent_routed_command_name(&command.name);
        self.execute_gateway(call_id, routed_name, params, kind, mode)
    }

    pub(super) fn execute_capabilities_search(
        &self,
        arguments: &Value,
        mode: ToolExecutionMode,
    ) -> AgentToolResult {
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let domain = self
            .project
            .as_ref()
            .map(|project| match project.project_type {
                ProjectType::Game => "game",
                ProjectType::Electronics => "electronics",
            });
        let mut items = Vec::new();
        let mut matches = self
            .catalog
            .commands
            .iter()
            .filter(|command| command.domain == "shared" || Some(command.domain.as_str()) == domain)
            .filter(|command| {
                query.is_empty()
                    || command.name.to_ascii_lowercase().contains(&query)
                    || command
                        .aliases
                        .iter()
                        .any(|alias| alias.to_ascii_lowercase().contains(&query))
                    || command.category.to_ascii_lowercase().contains(&query)
                    || command.domain.to_ascii_lowercase().contains(&query)
                    || command
                        .description_key
                        .to_ascii_lowercase()
                        .contains(&query)
                    || command
                        .examples
                        .iter()
                        .any(|example| example.to_ascii_lowercase().contains(&query))
            })
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| left.name.cmp(&right.name));
        for command in matches {
            if command.name.starts_with("runtime.")
                && !matches!(
                    command.name.as_str(),
                    "runtime.capture"
                        | "runtime.state"
                        | "runtime.probe"
                        | "runtime.play"
                        | "runtime.resume"
                        | "runtime.pause"
                        | "runtime.step"
                        | "runtime.stop"
                )
            {
                continue;
            }
            if command.domain != "shared" && Some(command.domain.as_str()) != domain {
                continue;
            }
            let routed_name = agent_routed_command_name(&command.name);
            let enabled = self.routes.iter().find_map(|(tool, route)| {
                (route.command_name.as_deref() == Some(routed_name)).then_some(tool)
            });
            let kind = catalog_tool_kind(command);
            items.push(serde_json::json!({
                "tool": enabled,
                "command": command.name,
                "domain": command.domain,
                "category": command.category,
                "kind": match kind {
                    AgentToolKind::Read => "read",
                    AgentToolKind::Mutation => "mutation"
                },
                "enabled_in_pack": enabled.is_some(),
                "execution": if enabled.is_some() {
                    "direct_tool"
                } else if kind == AgentToolKind::Read || mode != ToolExecutionMode::Inspect {
                    "capabilities_call"
                } else {
                    "unavailable_in_inspect"
                },
            }));
            if items.len() >= 96 {
                break;
            }
        }
        let enabled_count = items
            .iter()
            .filter(|item| item.get("enabled_in_pack").and_then(Value::as_bool) == Some(true))
            .count();
        AgentToolResult::success(
            format!(
                "Found {} capability(ies); {} are already exposed as typed tools and the rest can be called through capabilities_call.",
                items.len(),
                enabled_count
            ),
            serde_json::json!({
                "query": query,
                "items": items,
                "enabled_count": enabled_count,
                "next": "Use capabilities_call with an exact command name and params for a capability not exposed as a typed tool.",
            }),
        )
    }
}

#[cfg(test)]
mod api_catalog_tool_tests {
    use super::build_tool_pack;
    use crate::commands::catalog::CommandCatalog;
    use raf_ai::agent_runtime::AgentToolKind;
    use raf_ai::provider::AgentMode;
    use raf_core::project::ProjectType;
    use raf_core::Language;

    #[test]
    fn game_pack_advertises_the_catalog_in_inspect_mode() {
        let pack = build_tool_pack(
            &CommandCatalog::builtin(),
            Language::English,
            Some(ProjectType::Game),
            AgentMode::Inspect,
            "Rhai API catalog",
        );
        let route = pack
            .routes
            .get("script_api_catalog")
            .expect("script API catalog route");
        assert_eq!(route.command_name.as_deref(), Some("script.api.catalog"));
        assert_eq!(route.kind, AgentToolKind::Read);
    }
}

fn add_runtime_read_tools(pack: &mut AgentToolPack) {
    pack.push_native(
        "runtime_capture",
        "Run the real aurarafi-player headless path for 1..=N deterministic frames and return PNG artifacts plus the report (fixed ticks, camera readiness, backend, timings, content hash, gameplay entities and variables). Pass an input tape when the run must accept input: a JSON array of frame objects with frame (zero-based), keys, mouse_dx, mouse_dy, buttons and wheel; keys are held only on the frames that list them, so repeat a key for a long hold. Use it to verify authored runtime behavior without opening a window or saving runtime changes back into the scene.",
        object_schema(
            Map::from_iter([
                ("frames", integer_schema("Deterministic frames to capture.", 1, 100_000)),
                ("width", integer_schema("Capture width in pixels.", 1, 3_840)),
                ("height", integer_schema("Capture height in pixels.", 1, 2_160)),
                ("size", string_schema("Optional WIDTHxHEIGHT shortcut.")),
                ("fixed_hz", integer_schema("Fixed simulation frequency.", 15, 120)),
                ("label", string_schema("Optional evidence label.")),
                ("expect", serde_json::json!({
                    "type": "array", "minItems": 1, "maxItems": 16,
                    "description": "Exact checks against the runtime report. Example: [{\"path\":\"/camera_ready\",\"equals\":true}]. Read assertions.passed; a missing field fails.",
                    "items": {
                        "type": "object", "required": ["path", "equals"], "additionalProperties": false,
                        "properties": {"path": {"type": "string"}, "equals": {}}
                    }
                })),
                (
                    "input",
                    serde_json::json!({"description":"Inline frame array, an object with frames, or a project-relative JSON tape path. Each entry is the complete key/button state for that frame, not a delta: keys apply only to the listed frames, so repeat a key to hold it. Fields: frame, keys, mouse_dx, mouse_dy, buttons, wheel."}),
                ),
                (
                    "input_file",
                    string_schema("Project-relative headless input script path."),
                ),
                (
                    "out",
                    string_schema("Optional project-relative parent for an isolated capture directory."),
                ),
            ]
            .map(|(key, value)| (key.to_string(), value))),
            &[],
        ),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "runtime_state",
        "Read the compact runtime snapshot: fixed ticks, entity count, active camera, script errors, budget, camera readiness, gameplay entities/variables and the last headless report. Never starts Play. Use runtime_probe for a filtered projection of the existing report; it never starts a process and reports available=false with a reason when no report exists.",
        object_schema(Map::new(), &[]),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "runtime_probe",
        "Read the last bounded headless runtime report with filters. Returns fixed_ticks, entity_count, camera_ready, phase, diagnostics, script_errors, last_frame_hash, backend, report_path and gameplay (entities and variables); add gameplay to fields to force it. Reports available=false plus a reason when no report exists. Read-only; never starts a process. Use it after runtime_capture or runtime_control.",
        object_schema(
            Map::from_iter([
                (
                    "query",
                    string_schema("Optional case-insensitive filter for diagnostics and script errors."),
                ),
                (
                    "max_diagnostics",
                    integer_schema("Maximum diagnostics to return.", 1, 64),
                ),
                (
                    "fields",
                    serde_json::json!({"type":"array","items":{"type":"string"},"description":"Optional subset of fields to return."}),
                ),
            ]
            .map(|(key, value)| (key.to_string(), value))),
            &[],
        ),
        AgentToolKind::Read,
        None,
    );
}

fn add_runtime_tools(pack: &mut AgentToolPack, mode: AgentMode) {
    add_runtime_read_tools(pack);
    if mode == AgentMode::Inspect {
        return;
    }
    pack.push_native(
        "runtime_control",
        "Confirm-gated runtime control. play and step run the player with bounded frames; pause and stop control a live editor runtime when headless=false. Headless capture remains the default and never requires editor chrome. This tool never edits the scene.",
        object_schema(
            Map::from_iter([
                (
                    "action",
                    enum_schema("Runtime action.", &["play", "pause", "step", "stop"]),
                ),
                (
                    "confirm",
                    boolean_schema("Must be true; starting or controlling runtime is an explicit side effect."),
                ),
                (
                    "headless",
                    boolean_schema("Use a bounded headless player run. Defaults to true."),
                ),
                ("frames", integer_schema("Frames for headless play or step.", 1, 100_000)),
                ("width", integer_schema("Capture width in pixels.", 1, 3_840)),
                ("height", integer_schema("Capture height in pixels.", 1, 2_160)),
                ("size", string_schema("Optional WIDTHxHEIGHT shortcut.")),
                ("label", string_schema("Optional evidence label.")),
            ]
            .map(|(key, value)| (key.to_string(), value))),
            &["action", "confirm"],
        ),
        AgentToolKind::Mutation,
        None,
    );
}

fn add_project_settings_tools(pack: &mut AgentToolPack) {
    pack.push_native(
        "project_settings_set",
        "Persist a whitelisted project setting. Allowed keys: fixed_hz, enable_physics, enable_audio, active_camera, world_streaming_enabled, particle_runtime and render_profile. Invalid values are rejected before project.ron is written.",
        object_schema(
            Map::from_iter([(
                "settings".to_string(),
                serde_json::json!({
                    "type": "object",
                    "description": "Whitelisted project settings.",
                    "properties": {
                        "fixed_hz": {"type":"integer","minimum":15,"maximum":120},
                        "enable_physics": {"type":"boolean"},
                        "enable_audio": {"type":"boolean"},
                        "active_camera": {"type":["string","null"],"description":"Camera entity target, or null to clear."},
                        "world_streaming_enabled": {"type":"boolean"},
                        "particle_runtime": {"type":["boolean","object"],"description":"Boolean enable flag or an object with enabled, quality, max_particles, time_scale and wind."},
                        "render_profile": {"type":"string","enum":["efficient","adaptive","detailed"]}
                    },
                    "additionalProperties": false
                }),
            )]),
            &["settings"],
        ),
        AgentToolKind::Mutation,
        None,
    );
}

fn add_session_tools(pack: &mut AgentToolPack) {
    pack.push_native(
        "session_manage",
        "Create, rename or duplicate a project session, or mount a validated RafUI document into the session-owned ui.ron. Mutations persist the session registry immediately.",
        object_schema(
            Map::from_iter([
                (
                    "action",
                    enum_schema(
                        "Session action.",
                        &["create", "rename", "duplicate", "mount_ui"],
                    ),
                ),
                ("name", string_schema("New session or duplicate name.")),
                ("session", string_schema("Existing session id or exact name.")),
                ("source", string_schema("Source session for duplicate.")),
                (
                    "kind",
                    enum_schema("Session kind for create.", &["world", "interface", "electronics"]),
                ),
                (
                    "path",
                    string_schema("Project-relative UI document to mount; omit to use the session ui.ron."),
                ),
            ]
            .map(|(key, value)| (key.to_string(), value))),
            &["action"],
        ),
        AgentToolKind::Mutation,
        None,
    );
}

fn add_asset_admin_tools(pack: &mut AgentToolPack) {
    pack.push_native(
        "assets_manage",
        "Refresh the worker-backed asset catalog or delete one project asset. Deletion requires an existing file, refuses still-referenced assets unless force=true, and normalizes a leading assets/ prefix exactly once.",
        object_schema(
            Map::from_iter([
                (
                    "action",
                    enum_schema("Asset action.", &["refresh", "delete"]),
                ),
                (
                    "path",
                    string_schema("Project-relative asset path for delete."),
                ),
                (
                    "force",
                    boolean_schema("Delete even when scene entities still reference the asset."),
                ),
            ]
            .map(|(key, value)| (key.to_string(), value))),
            &["action"],
        ),
        AgentToolKind::Mutation,
        None,
    );
}

fn add_build_contract_tools(
    pack: &mut AgentToolPack,
    catalog: &CommandCatalog,
    language: Language,
    mode: AgentMode,
) {
    if mode == AgentMode::Inspect {
        return;
    }
    for name in [
        "script.write",
        "script.attach",
        "script.validate",
        "game.camera",
        "lighting.set",
    ] {
        if let Some(command) = catalog.find(name) {
            pack.push_catalog(command, language, catalog_tool_kind(command));
        }
    }
    pack.push_native(
        "terrain_configure",
        "Configure the project terrain/world-streaming settings even when no terrain mesh exists yet. Use world_streaming_enabled plus optional region size and LOD bias.",
        object_schema(
            Map::from_iter([
                ("enabled".to_string(), boolean_schema("Enable world-streaming terrain.")),
                (
                    "region_size".to_string(),
                    number_schema("Terrain streaming region size in metres.", 8.0, 4096.0),
                ),
                (
                    "lod_bias".to_string(),
                    number_schema("Terrain LOD bias; lower is more detailed.", -4.0, 4.0),
                ),
            ]),
            &[],
        ),
        AgentToolKind::Mutation,
        None,
    );
    pack.push_native(
        "particles_generate",
        "Create a data-driven .rafparticle asset in assets/particles. Use a built-in template or a complete definition; then call particles_add to place it in the scene.",
        object_schema(
            Map::from_iter([
                ("name".to_string(), string_schema("Project particle asset name.")),
                (
                    "template".to_string(),
                    enum_schema(
                        "Built-in particle template.",
                        &["blank", "fire", "smoke", "sparks", "rain", "dust", "magic"],
                    ),
                ),
                (
                    "definition".to_string(),
                    serde_json::json!({"type":"object","description":"Complete ParticleSystemAsset JSON."}),
                ),
            ]),
            &["name"],
        ),
        AgentToolKind::Mutation,
        None,
    );
    pack.push_native(
        "particles_add",
        "Create a scene entity that plays an existing project .rafparticle asset. Call particles_generate first, then pass its asset path here.",
        object_schema(
            Map::from_iter([(
                "asset".to_string(),
                string_schema("Project-relative .rafparticle path, for example particles/fire.rafparticle."),
            )]),
            &["asset"],
        ),
        AgentToolKind::Mutation,
        None,
    );
    pack.push_native(
        "billboard_create",
        "Create a data-driven .rafbillboard asset under assets/billboards from a project texture or the bundled starter texture. Validates size, pivot, tint, alpha and facing; never overwrites unless overwrite=true. Then call billboard_add to place it in the scene.",
        object_schema(
            Map::from_iter([
                ("name".to_string(), string_schema("Billboard asset display name.")),
                ("texture".to_string(), string_schema("Project-relative image under assets; omit to copy the starter texture.")),
                ("facing".to_string(), enum_schema("Camera-facing mode.", &["camera", "camera_yaw"])),
                ("width".to_string(), number_schema("Card width in metres.", 0.001, 1000.0)),
                ("height".to_string(), number_schema("Card height in metres.", 0.001, 1000.0)),
                ("pivot".to_string(), serde_json::json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Normalized anchor [u, v]; [0.5, 0] is bottom-center."})),
                ("tint".to_string(), serde_json::json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4,"description":"Linear RGBA tint in 0..1."})),
                ("alpha_mode".to_string(), enum_schema("Alpha handling.", &["opaque", "mask", "blend"])),
                ("alpha_cutoff".to_string(), number_schema("Mask discard threshold.", 0.0, 1.0)),
                ("double_sided".to_string(), boolean_schema("Disable back-face culling.")),
                ("lit".to_string(), boolean_schema("Apply scene lighting; false keeps the texture unlit.")),
                ("path".to_string(), string_schema("Optional project-relative .rafbillboard destination.")),
                ("overwrite".to_string(), boolean_schema("Replace an existing document.")),
            ]),
            &["name"],
        ),
        AgentToolKind::Mutation,
        Some("billboard.create"),
    );
    pack.push_native(
        "billboard_update",
        "Update an existing .rafbillboard document with a complete definition or field patches. Requires expected_revision and confirmation outside preview; dry_run previews without writing.",
        object_schema(
            Map::from_iter([
                ("asset".to_string(), string_schema("Project-relative .rafbillboard path.")),
                ("definition".to_string(), serde_json::json!({"type":"object","description":"Complete BillboardAsset JSON."})),
                ("texture".to_string(), string_schema("Replacement project-relative texture.")),
                ("facing".to_string(), enum_schema("Camera-facing mode.", &["camera", "camera_yaw"])),
                ("width".to_string(), number_schema("Card width in metres.", 0.001, 1000.0)),
                ("height".to_string(), number_schema("Card height in metres.", 0.001, 1000.0)),
                ("pivot".to_string(), serde_json::json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2})),
                ("tint".to_string(), serde_json::json!({"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4})),
                ("alpha_mode".to_string(), enum_schema("Alpha handling.", &["opaque", "mask", "blend"])),
                ("alpha_cutoff".to_string(), number_schema("Mask discard threshold.", 0.0, 1.0)),
                ("double_sided".to_string(), boolean_schema("Disable back-face culling.")),
                ("lit".to_string(), boolean_schema("Apply scene lighting.")),
            ]),
            &["asset"],
        ),
        AgentToolKind::Mutation,
        Some("billboard.update"),
    );
    pack.push_native(
        "billboard_add",
        "Create a scene entity from an existing project .rafbillboard asset. Call billboard_create first when the asset does not exist yet; the instance stores a resolved snapshot plus optional visibility and tint overrides.",
        object_schema(
            Map::from_iter([
                ("asset".to_string(), string_schema("Project-relative .rafbillboard path, for example billboards/shop_sign.rafbillboard.")),
                ("name".to_string(), string_schema("Optional entity name.")),
                ("parent".to_string(), string_schema("Optional parent id, UUID, name or path.")),
                ("position".to_string(), serde_json::json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3})),
                ("color_tint".to_string(), serde_json::json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":255},"minItems":4,"maxItems":4})),
                ("visible".to_string(), boolean_schema("Instance visibility; defaults to true.")),
            ]),
            &["asset"],
        ),
        AgentToolKind::Mutation,
        Some("billboard.attach"),
    );

    pack.push_native(
        "billboard_detach",
        "Remove the billboard component from an existing entity without deleting the entity or its shared asset.",
        object_schema(
            Map::from_iter([("target".to_string(), string_schema("Entity id, UUID, name, path or selected."))]),
            &["target"],
        ),
        AgentToolKind::Mutation,
        Some("billboard.detach"),
    );
    pack.push_native(
        "material_create_block",
        "Create a primitive block entity (cube by default) with an existing project .rafmat material. Supports transform, position, rotation, scale and optional name; returns root ids, uuid and material.",
        object_schema(
            Map::from_iter([
                (
                    "material".to_string(),
                    string_schema("Project-relative .rafmat path under assets, for example materials/steel.rafmat."),
                ),
                (
                    "reference".to_string(),
                    string_schema("Optional alias for material."),
                ),
                (
                    "primitive".to_string(),
                    enum_schema(
                        "Primitive to create.",
                        &["cube", "plane", "sphere", "capsule", "cylinder"],
                    ),
                ),
                ("name".to_string(), string_schema("Optional entity name.")),
                (
                    "transform".to_string(),
                    serde_json::json!({
                        "type": "object",
                        "description": "Local transform with optional position, rotation/rotation_deg and scale arrays.",
                        "properties": {
                            "position": {"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                            "rotation": {"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                            "rotation_deg": {"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                            "scale": {"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}
                        }
                    }),
                ),
                (
                    "position".to_string(),
                    serde_json::json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}),
                ),
                (
                    "rotation".to_string(),
                    serde_json::json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}),
                ),
                (
                    "rotation_deg".to_string(),
                    serde_json::json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}),
                ),
                (
                    "scale".to_string(),
                    serde_json::json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}),
                ),
            ]),
            &["material"],
        ),
        AgentToolKind::Mutation,
        Some("game.material.create_block"),
    );
}

/// Agent command routing name for catalog commands whose canonical authoring
/// name does not begin with "game."; the game executor accepts both aliases.
fn agent_routed_command_name(name: &str) -> &str {
    match name {
        "material.create_block" | "block.create" => "game.material.create_block",
        other => other,
    }
}

fn add_agent_question_tool(pack: &mut AgentToolPack) {
    pack.push_native(
        "ask_user",
        "Ask the user one focused question with 2-4 concrete options when a decision blocks progress. The run pauses until the user answers; use this instead of guessing a genre, view, controls or visual direction. Prefer a custom answer when options do not fit. Do not spam questions; ask only when the answer changes the build.",
        object_schema(
            Map::from_iter([
                (
                    "question".to_string(),
                    string_schema("One clear question for the user."),
                ),
                (
                    "reason".to_string(),
                    string_schema("Short reason why this answer changes the build."),
                ),
                (
                    "options".to_string(),
                    serde_json::json!({
                        "type": "array",
                        "minItems": 2,
                        "maxItems": 4,
                        "items": {
                            "type": "object",
                            "properties": {
                                "label": {"type": "string"},
                                "value": {"type": "string"}
                            },
                            "required": ["label", "value"]
                        }
                    }),
                ),
            ]),
            &["question", "options"],
        ),
        AgentToolKind::Read,
        None,
    );
}

fn add_performance_tools(pack: &mut AgentToolPack) {
    pack.push_native(
        "performance_stats",
        "Read windowed engine performance: presented FPS (avg/min/max/p50/p95), frame/CPU/GPU milliseconds, draw calls, uploads, memory, hitches, bottleneck diagnosis and suggestions. Requires a live editor viewport.",
        object_schema(
            Map::from_iter([(
                "window_seconds".to_string(),
                number_schema("Window size in seconds.", 0.5, 600.0),
            )]),
            &[],
        ),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "performance_benchmark_start",
        "Start a reproducible performance benchmark: warmup, then measured seconds. The report is saved under .aura_rafi/benchmarks. Keep the viewport active and poll status.",
        object_schema(
            Map::from_iter([
                (
                    "seconds".to_string(),
                    number_schema("Measured seconds.", 1.0, 600.0),
                ),
                (
                    "warmup_seconds".to_string(),
                    number_schema("Warmup seconds before measuring.", 0.0, 60.0),
                ),
                (
                    "label".to_string(),
                    string_schema("Optional human label for the report."),
                ),
            ]),
            &[],
        ),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "performance_benchmark_status",
        "Read the active benchmark phase, elapsed/remaining seconds and partial FPS. When the run completes it finalizes and saves the report.",
        object_schema(
            Map::from_iter([(
                "id".to_string(),
                string_schema("Optional benchmark id to verify."),
            )]),
            &[],
        ),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "performance_benchmark_stop",
        "Stop the active benchmark early and save its report.",
        object_schema(Map::new(), &[]),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "performance_benchmark_cancel",
        "Cancel the active benchmark without saving a report.",
        object_schema(Map::new(), &[]),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "performance_benchmark_list",
        "List saved benchmark reports for the open project, newest first.",
        object_schema(Map::new(), &[]),
        AgentToolKind::Read,
        None,
    );
    pack.push_native(
        "performance_benchmark_compare",
        "Compare two saved benchmarks: FPS, p95 frame time, CPU, GPU and draw-call deltas, with warnings when the scene, resolution, target FPS or backend changed.",
        object_schema(
            Map::from_iter([
                ("a".to_string(), string_schema("Left benchmark id.")),
                ("b".to_string(), string_schema("Right benchmark id.")),
            ]),
            &["a", "b"],
        ),
        AgentToolKind::Read,
        None,
    );
}
