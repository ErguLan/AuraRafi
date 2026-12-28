//! Native editor orchestration without a widget-toolkit dependency.
//!
//! Winit feeds an `InputSnapshot`; RafUI surfaces and the active canvas share
//! this router, while ApiGraphicBasic owns frame pacing and composition.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use raf_core::config::EngineSettings;
use raf_core::project::{EditorViewMode, ProjectSettings, ProjectType, ViewportResolutionMode};
use raf_core::scene::SceneGraph;
use raf_core::{InputRouter, InputSnapshot, Revision, UndoToken};
use raf_render::api_graphic_basic::{
    DynamicResolutionController, EditorCanvasLayer, FrameActivity, FrameInvalidation,
    FramePacingProfile, FramePermit, FrameSchedulerMetrics, SceneFrameCapture,
};
use raf_render::bridge::{GraphicsSurfaceKind, RenderRuntime, ViewportInputRect};

use crate::editor_command_registry::{EditorCommandAvailability, EditorCommandRegistry};
use crate::editor_layout::{
    EditorFrameLayout, EditorLayoutRequest, EDITOR_DOCK_MAX_HEIGHT, EDITOR_DOCK_MIN_HEIGHT,
};
use crate::lighting_bake_authoring::EditorLightingBake;
use crate::navigation::EditorNavigation;
use crate::nodes_history::NodeGraphHistory;
use crate::panels::viewport_controller::{NativeGameViewportController, NativeViewportUpdate};
use crate::scene_history::SceneHistory;
use crate::terrain_authoring::EditorTerrainAuthoring;

fn canvas_requires_render(reasons: FrameInvalidation) -> bool {
    reasons.intersects(
        FrameInvalidation::WINDOW
            | FrameInvalidation::DOCUMENT
            | FrameInvalidation::CAMERA
            | FrameInvalidation::SIMULATION
            | FrameInvalidation::ASSET_UPLOAD
            | FrameInvalidation::EXPLICIT,
    )
}

pub struct NativeEditorRuntime {
    input_router: InputRouter,
    game_viewport: NativeGameViewportController,
    graphics: RenderRuntime,
    layout_request: EditorLayoutRequest,
    layout: EditorFrameLayout,
    electronics_library_width: f32,
    scale_factor: f32,
    target_size: [u32; 2],
    dynamic_resolution: DynamicResolutionController,
    project_type: ProjectType,
    pub(crate) ui_language: raf_core::Language,
    active_frame: Option<FramePermit>,
    cached_game_canvas: Option<CachedGameCanvas>,
    /// Last editor particle draft override forwarded to the viewport bridge.
    last_particle_preview_key: Option<(String, u64)>,
    canvas_renders: u64,
    canvas_cache_hits: u64,
    scene_rendered_this_frame: bool,
    viewport_fps: f32,
    last_viewport_present_seconds: f64,
    /// Set when the retained compositor rejects the current frame. Consumers
    /// report zero effective FPS instead of the scheduler cadence while no
    /// pixels are being presented.
    composition_error: Option<String>,
    frame_started_at: Option<Instant>,
    last_frame_cpu_ms: f32,
    command_registry: EditorCommandRegistry,
    history: SceneHistory,
    attached_undo: Option<AttachedSceneUndo>,
    environment_gesture_active: bool,
    environment_gesture_recorded: bool,
    clipboard: Vec<raf_core::scene::SceneNodeId>,
    node_graph: raf_nodes::NodeGraph,
    node_graph_revision: u64,
    selected_graph_node: Option<raf_nodes::NodeId>,
    node_drag: Option<(raf_nodes::NodeId, [f32; 2], [f32; 2])>,
    node_drag_before: Option<raf_nodes::NodeGraph>,
    node_graph_history: NodeGraphHistory,
    node_validation: Option<NodeGraphValidation>,
    /// Session-local navigation graph and transient debug flags. Never saved
    /// into the scene document.
    navigation: EditorNavigation,
    /// Terrain authoring drafts, cached page stats and bake worker.
    terrain: EditorTerrainAuthoring,
    /// Baked-lighting worker, last output summary and renderer diagnostics.
    lighting_bake: EditorLightingBake,
}

#[derive(Clone)]
struct CachedGameCanvas {
    device_generation: u64,
    animation_preview: Option<u64>,
    layer: EditorCanvasLayer,
}

struct AttachedSceneUndo {
    token: UndoToken,
    revision_after: Revision,
    before: std::sync::Arc<SceneGraph>,
    /// Cheap document token captured after the command. It replaces a full
    /// scene serialization on every undo validation.
    after_document_revision: u64,
}

/// Last authoring validation report shown by the Nodes surface.
///
/// It contains diagnostics only. Keeping it in the editor runtime makes the
/// result available to the retained surface without enabling node execution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeGraphValidation {
    pub errors: Vec<raf_nodes::graph::GraphDiagnostic>,
    pub warnings: Vec<raf_nodes::graph::GraphDiagnostic>,
}

impl NativeEditorRuntime {
    pub fn new(layout_request: EditorLayoutRequest) -> Self {
        let layout = EditorFrameLayout::compute(layout_request);
        Self {
            input_router: InputRouter::default(),
            game_viewport: NativeGameViewportController::default(),
            graphics: RenderRuntime::default(),
            layout_request,
            layout,
            electronics_library_width: 260.0,
            scale_factor: 1.0,
            target_size: [
                layout_request.logical_size[0].round().max(1.0) as u32,
                layout_request.logical_size[1].round().max(1.0) as u32,
            ],
            dynamic_resolution: DynamicResolutionController::default(),
            project_type: ProjectType::Game,
            ui_language: raf_core::Language::English,
            active_frame: None,
            cached_game_canvas: None,
            last_particle_preview_key: None,
            canvas_renders: 0,
            canvas_cache_hits: 0,
            scene_rendered_this_frame: false,
            viewport_fps: 0.0,
            last_viewport_present_seconds: 0.0,
            composition_error: None,
            frame_started_at: None,
            last_frame_cpu_ms: 0.0,
            command_registry: EditorCommandRegistry::default(),
            history: SceneHistory::default(),
            attached_undo: None,
            environment_gesture_active: false,
            environment_gesture_recorded: false,
            clipboard: Vec::new(),
            node_graph: raf_nodes::NodeGraph::new("Main"),
            node_graph_revision: 1,
            selected_graph_node: None,
            node_drag: None,
            node_drag_before: None,
            node_graph_history: NodeGraphHistory::default(),
            node_validation: None,
            navigation: EditorNavigation::default(),
            terrain: EditorTerrainAuthoring::default(),
            lighting_bake: EditorLightingBake::default(),
        }
    }

    pub fn node_graph(&self) -> &raf_nodes::NodeGraph {
        &self.node_graph
    }

    pub fn navigation(&self) -> &EditorNavigation {
        &self.navigation
    }

    pub fn navigation_mut(&mut self) -> &mut EditorNavigation {
        &mut self.navigation
    }

    pub fn terrain(&self) -> &EditorTerrainAuthoring {
        &self.terrain
    }

    pub fn terrain_mut(&mut self) -> &mut EditorTerrainAuthoring {
        &mut self.terrain
    }

    pub fn lighting_bake(&self) -> &EditorLightingBake {
        &self.lighting_bake
    }

    pub fn lighting_bake_mut(&mut self) -> &mut EditorLightingBake {
        &mut self.lighting_bake
    }

    pub(crate) fn take_agent_node_graph(&mut self) -> raf_nodes::NodeGraph {
        std::mem::replace(&mut self.node_graph, raf_nodes::NodeGraph::new("Main"))
    }

    pub(crate) fn take_agent_history(&mut self) -> SceneHistory {
        std::mem::take(&mut self.history)
    }
    pub(crate) fn install_agent_history(&mut self, history: SceneHistory) {
        self.history = history;
    }

    pub fn selected_graph_node(&self) -> Option<raf_nodes::NodeId> {
        self.selected_graph_node
    }

    pub fn node_graph_revision(&self) -> u64 {
        self.node_graph_revision
    }

    pub fn node_validation(&self) -> Option<&NodeGraphValidation> {
        self.node_validation.as_ref()
    }

    pub fn can_undo_node_graph(&self) -> bool {
        self.node_graph_history.can_undo()
    }

    pub fn can_redo_node_graph(&self) -> bool {
        self.node_graph_history.can_redo()
    }

    fn advance_node_graph_revision(&mut self) {
        self.node_graph_revision = self.node_graph_revision.wrapping_add(1).max(1);
    }

    pub fn set_node_graph(&mut self, graph: raf_nodes::NodeGraph) {
        self.node_graph = graph;
        self.selected_graph_node = None;
        self.node_drag = None;
        self.node_drag_before = None;
        self.node_graph_history.clear();
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
    }

    pub fn select_graph_node(&mut self, id: raf_nodes::NodeId) {
        if self.node_graph.nodes.iter().any(|node| node.id == id) {
            if self.selected_graph_node != Some(id) {
                self.selected_graph_node = Some(id);
                self.advance_node_graph_revision();
                self.request_ui_frame();
            }
        }
    }

    pub fn add_graph_node(&mut self, node: raf_nodes::Node) {
        let before = self.node_graph.clone();
        let id = self.node_graph.add_node(node);
        self.selected_graph_node = Some(id);
        self.node_graph_history
            .checkpoint(&before, &self.node_graph);
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
    }

    pub fn delete_graph_node(&mut self, id: raf_nodes::NodeId) {
        if self.node_graph.node(id).is_none() {
            return;
        }
        let before = self.node_graph.clone();
        self.node_graph.remove_node(id);
        self.node_drag = None;
        self.node_drag_before = None;
        if self.selected_graph_node == Some(id) {
            self.selected_graph_node = None;
        }
        self.node_graph_history
            .checkpoint(&before, &self.node_graph);
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
    }

    pub fn reset_graph(&mut self) {
        let before = self.node_graph.clone();
        self.node_graph = raf_nodes::NodeGraph::new("Main");
        self.selected_graph_node = None;
        self.node_drag = None;
        self.node_drag_before = None;
        self.node_graph_history
            .checkpoint(&before, &self.node_graph);
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
    }

    pub fn begin_graph_node_drag(&mut self, id: raf_nodes::NodeId, pointer: [f32; 2]) {
        let Some(origin_position) = self
            .node_graph
            .nodes
            .iter()
            .find(|node| node.id == id)
            .map(|node| node.position)
        else {
            return;
        };
        if self.selected_graph_node != Some(id) {
            self.selected_graph_node = Some(id);
            self.advance_node_graph_revision();
        }
        self.node_drag_before = Some(self.node_graph.clone());
        self.node_drag = Some((id, pointer, origin_position));
        self.request_ui_frame();
    }

    pub fn move_graph_node_drag(&mut self, id: raf_nodes::NodeId, pointer: [f32; 2]) {
        let Some((drag_id, origin_pointer, origin_position)) = self.node_drag else {
            return;
        };
        if drag_id != id {
            return;
        }
        if let Some(node) = self.node_graph.nodes.iter_mut().find(|node| node.id == id) {
            node.position = [
                origin_position[0] + pointer[0] - origin_pointer[0],
                origin_position[1] + pointer[1] - origin_pointer[1],
            ];
            self.advance_node_graph_revision();
            self.request_document_frame();
        }
    }

    pub fn end_graph_node_drag(&mut self) {
        self.node_drag = None;
        if let Some(before) = self.node_drag_before.take() {
            let changed = before != self.node_graph;
            self.node_graph_history
                .checkpoint(&before, &self.node_graph);
            if changed {
                self.node_validation = None;
                self.request_document_frame();
                return;
            }
        }
        self.request_ui_frame();
    }

    pub fn connect_graph_pins(
        &mut self,
        first_node: raf_nodes::NodeId,
        first_pin: uuid::Uuid,
        second_node: raf_nodes::NodeId,
        second_pin: uuid::Uuid,
    ) -> Result<(), String> {
        let before = self.node_graph.clone();
        match self
            .node_graph
            .try_connect(first_node, first_pin, second_node, second_pin)
        {
            Ok(_connection_id) => {
                self.node_graph_history
                    .checkpoint(&before, &self.node_graph);
                self.node_validation = None;
                self.advance_node_graph_revision();
                self.request_document_frame();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    pub fn disconnect_graph_connection(&mut self, connection_id: uuid::Uuid) {
        if !self
            .node_graph
            .connections
            .iter()
            .any(|connection| connection.id == connection_id)
        {
            return;
        }
        let before = self.node_graph.clone();
        self.node_graph.disconnect(connection_id);
        self.node_graph_history
            .checkpoint(&before, &self.node_graph);
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
    }

    pub fn update_graph_node_property(
        &mut self,
        node_id: raf_nodes::NodeId,
        key: &str,
        value: &str,
    ) {
        let before = self.node_graph.clone();
        if !self.node_graph.set_node_property(node_id, key, value) {
            return;
        }
        self.node_graph_history
            .checkpoint(&before, &self.node_graph);
        self.selected_graph_node = Some(node_id);
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
    }

    pub fn clear_graph_selection(&mut self) {
        if self.selected_graph_node.take().is_some() {
            self.node_drag = None;
            self.node_drag_before = None;
            self.advance_node_graph_revision();
            self.request_ui_frame();
        }
    }

    pub fn undo_node_graph(&mut self) -> bool {
        let Some(previous) = self.node_graph_history.undo(&self.node_graph) else {
            return false;
        };
        self.node_graph = previous;
        self.selected_graph_node = None;
        self.node_drag = None;
        self.node_drag_before = None;
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
        true
    }

    pub fn redo_node_graph(&mut self) -> bool {
        let Some(next) = self.node_graph_history.redo(&self.node_graph) else {
            return false;
        };
        self.node_graph = next;
        self.selected_graph_node = None;
        self.node_drag = None;
        self.node_drag_before = None;
        self.node_validation = None;
        self.advance_node_graph_revision();
        self.request_document_frame();
        true
    }

    pub fn validate_node_graph(&mut self) -> bool {
        let result = raf_nodes::compiler::compile(&self.node_graph);
        let success = result.success;
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        for diagnostic in result.diagnostics {
            match diagnostic.severity {
                raf_nodes::graph::GraphDiagnosticSeverity::Error => errors.push(diagnostic),
                raf_nodes::graph::GraphDiagnosticSeverity::Warning => warnings.push(diagnostic),
            }
        }
        self.node_validation = Some(NodeGraphValidation { errors, warnings });
        self.advance_node_graph_revision();
        self.request_ui_frame();
        success
    }

    pub fn input_router(&self) -> &InputRouter {
        &self.input_router
    }

    pub fn input_router_mut(&mut self) -> &mut InputRouter {
        &mut self.input_router
    }

    pub fn game_viewport(&self) -> &NativeGameViewportController {
        &self.game_viewport
    }

    pub fn game_viewport_mut(&mut self) -> &mut NativeGameViewportController {
        &mut self.game_viewport
    }

    pub fn history(&self) -> &SceneHistory {
        &self.history
    }

    /// Record the snapshot owned by an attached Game command after the
    /// command gateway has confirmed that the scene changed. The normal
    /// editor history also receives the snapshot, so Ctrl+Z remains useful;
    /// the extra token is only for the exact external transaction.
    pub fn record_attached_scene_change(
        &mut self,
        before: SceneGraph,
        scene: &SceneGraph,
        revision_after: Revision,
        changed: bool,
    ) -> Option<UndoToken> {
        if !changed {
            return None;
        }
        // The gateway already confirmed the mutation. Share one snapshot
        // between the editor history and the attached undo token instead of
        // cloning the whole graph a second time and re-serializing it twice.
        let snapshot = std::sync::Arc::new(before);
        self.history.record_shared(std::sync::Arc::clone(&snapshot));
        let token = UndoToken::new();
        self.attached_undo = Some(AttachedSceneUndo {
            token,
            revision_after,
            before: snapshot,
            after_document_revision: scene.document_revision(),
        });
        Some(token)
    }

    pub fn can_undo_attached_scene(
        &self,
        scene: &SceneGraph,
        token: UndoToken,
        current_revision: Revision,
    ) -> bool {
        self.attached_undo.as_ref().is_some_and(|undo| {
            undo.token == token
                && undo.revision_after == current_revision
                && undo.after_document_revision == scene.document_revision()
        })
    }

    pub fn undo_attached_scene(
        &mut self,
        scene: &mut SceneGraph,
        token: UndoToken,
        current_revision: Revision,
    ) -> bool {
        let Some(undo) = self.attached_undo.take() else {
            return false;
        };
        let valid = undo.token == token
            && undo.revision_after == current_revision
            && undo.after_document_revision == scene.document_revision();
        if !valid {
            self.attached_undo = Some(undo);
            return false;
        }
        *scene = (*undo.before).clone();
        self.retain_valid_selection(scene);
        self.request_document_frame();
        true
    }

    pub fn select_node(&mut self, scene: &SceneGraph, id: raf_core::scene::SceneNodeId) {
        if scene.is_valid_node(id) {
            self.game_viewport.selected = vec![id];
            self.request_overlay_frame();
        }
    }

    pub fn select_node_with_modifier(
        &mut self,
        scene: &SceneGraph,
        id: raf_core::scene::SceneNodeId,
        additive: bool,
    ) {
        if !scene.is_valid_node(id) {
            return;
        }
        if additive {
            if let Some(index) = self
                .game_viewport
                .selected
                .iter()
                .position(|selected| *selected == id)
            {
                self.game_viewport.selected.remove(index);
            } else {
                self.game_viewport.selected.push(id);
            }
        } else {
            self.game_viewport.selected = vec![id];
        }
        self.request_overlay_frame();
    }

    pub fn select_node_range(
        &mut self,
        scene: &SceneGraph,
        ordered: &[raf_core::scene::SceneNodeId],
        anchor: raf_core::scene::SceneNodeId,
        target: raf_core::scene::SceneNodeId,
    ) {
        if !scene.is_valid_node(anchor) || !scene.is_valid_node(target) {
            return;
        }
        let Some(anchor_index) = ordered.iter().position(|id| *id == anchor) else {
            return;
        };
        let Some(target_index) = ordered.iter().position(|id| *id == target) else {
            return;
        };
        let start = anchor_index.min(target_index);
        let end = anchor_index.max(target_index);
        self.game_viewport.selected = ordered[start..=end]
            .iter()
            .copied()
            .filter(|id| scene.is_valid_node(*id))
            .collect();
        self.request_overlay_frame();
    }

    pub fn focus_selection(&mut self, scene: &SceneGraph) {
        self.game_viewport.focus_selection(scene);
        self.graphics.request_frame(FrameInvalidation::CAMERA);
    }

    pub fn create_primitive(
        &mut self,
        scene: &mut SceneGraph,
        primitive: raf_core::scene::Primitive,
    ) {
        let before = scene.clone();
        let id = scene.add_root_with_primitive(
            &format!("{} {}", primitive.label(), scene.len() + 1),
            primitive,
        );
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    pub fn create_primitive_under(
        &mut self,
        scene: &mut SceneGraph,
        parent: raf_core::scene::SceneNodeId,
        primitive: raf_core::scene::Primitive,
    ) {
        if !scene.is_valid_node(parent) {
            return;
        }
        let before = scene.clone();
        let child_count = scene
            .get(parent)
            .map(|node| node.children.len())
            .unwrap_or_default();
        let id = scene.add_child_with_primitive(
            parent,
            &format!("{} {}", primitive.label(), child_count + 1),
            primitive,
        );
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    pub fn create_entity(&mut self, scene: &mut SceneGraph) {
        let before = scene.clone();
        let id = scene.add_root(&format!("Entity {}", scene.len() + 1));
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    pub fn create_entity_under(
        &mut self,
        scene: &mut SceneGraph,
        parent: raf_core::scene::SceneNodeId,
    ) {
        if !scene.is_valid_node(parent) {
            return;
        }
        let before = scene.clone();
        let child_count = scene
            .get(parent)
            .map(|node| node.children.len())
            .unwrap_or_default();
        let id = scene.add_child(parent, &format!("Entity {}", child_count + 1));
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    /// Creates a root entity that plays a data-driven particle asset.
    pub fn create_particle_system(&mut self, scene: &mut SceneGraph, asset: &str) {
        let before = scene.clone();
        let name = particle_display_name(asset);
        let id = scene.add_root(&name);
        if let Some(node) = scene.get_mut(id) {
            node.particle_system = Some(raf_core::scene::ParticleSystemComponent::new(asset));
        }
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    /// Creates a particle entity under `parent`.
    pub fn create_particle_system_under(
        &mut self,
        scene: &mut SceneGraph,
        parent: raf_core::scene::SceneNodeId,
        asset: &str,
    ) {
        if !scene.is_valid_node(parent) {
            return;
        }
        let before = scene.clone();
        let child_count = scene
            .get(parent)
            .map(|node| node.children.len())
            .unwrap_or_default();
        let name = particle_display_name(asset);
        let id = scene.add_child(parent, &format!("{name} {}", child_count + 1));
        if let Some(node) = scene.get_mut(id) {
            node.particle_system = Some(raf_core::scene::ParticleSystemComponent::new(asset));
        }
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    /// Attaches or retargets a data-driven particle asset on an existing
    /// entity. Uses the same snapshot history as hierarchy mutations.
    pub fn attach_particle_system(
        &mut self,
        scene: &mut SceneGraph,
        target: raf_core::scene::SceneNodeId,
        asset: &str,
    ) -> bool {
        let before = scene.clone();
        {
            let Some(node) = scene.get_mut(target) else {
                return false;
            };
            let mut component = node
                .particle_system
                .clone()
                .unwrap_or_else(|| raf_core::scene::ParticleSystemComponent::new(asset));
            component.asset = asset.to_string();
            node.particle_system = Some(component);
        }
        let changed = self.history.record_if_changed(before, scene);
        if changed {
            self.game_viewport.selected = vec![target];
            self.request_document_frame();
        }
        changed
    }

    pub fn create_folder(&mut self, scene: &mut SceneGraph) {
        let before = scene.clone();
        let id = scene.add_root_folder(&format!("Folder {}", scene.len() + 1));
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    pub fn create_folder_under(
        &mut self,
        scene: &mut SceneGraph,
        parent: raf_core::scene::SceneNodeId,
    ) {
        if !scene.is_valid_node(parent) {
            return;
        }
        let before = scene.clone();
        let child_count = scene
            .get(parent)
            .map(|node| node.children.len())
            .unwrap_or_default();
        let id = scene.add_child_folder(parent, &format!("Folder {}", child_count + 1));
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = vec![id];
        self.request_document_frame();
    }

    pub fn mutate_scene<F>(&mut self, scene: &mut SceneGraph, mutate: F) -> bool
    where
        F: FnOnce(&mut SceneGraph),
    {
        let before = scene.clone();
        mutate(scene);
        let changed = self.history.record_if_changed(before, scene);
        if changed {
            self.request_document_frame();
        }
        changed
    }

    /// Record an already validated command-kernel mutation as one undo action.
    pub(crate) fn record_scene_change(&mut self, before: SceneGraph, scene: &SceneGraph) {
        if self.history.record_if_changed(before, scene) {
            self.request_document_frame();
        }
    }

    pub(crate) fn set_environment_gesture(&mut self, active: bool) {
        if !active {
            self.environment_gesture_active = false;
            self.environment_gesture_recorded = false;
        } else {
            // A new begin always owns a fresh undo baseline. Duplicate begins
            // on the same pointer gesture are guarded by the workbench.
            self.environment_gesture_active = true;
            self.environment_gesture_recorded = false;
        }
    }

    pub(crate) fn environment_gesture_active(&self) -> bool {
        self.environment_gesture_active
    }

    /// Keep one snapshot for a continuous slider, dial, scrub or typed edit.
    pub(crate) fn record_environment_scene_change(
        &mut self,
        before: SceneGraph,
        scene: &SceneGraph,
    ) {
        let coalesce = self.environment_gesture_active && self.environment_gesture_recorded;
        if self
            .history
            .record_if_changed_grouped(before, scene, coalesce)
        {
            if self.environment_gesture_active {
                self.environment_gesture_recorded = true;
            }
            self.request_document_frame();
        }
    }

    pub fn duplicate_selected(&mut self, scene: &mut SceneGraph) {
        self.duplicate_selection(scene);
    }

    pub fn delete_selected(&mut self, scene: &mut SceneGraph) {
        self.delete_selection(scene);
    }

    pub fn undo(&mut self, scene: &mut SceneGraph) {
        if self.history.undo(scene) {
            self.retain_valid_selection(scene);
            self.request_document_frame();
        }
    }

    pub fn redo(&mut self, scene: &mut SceneGraph) {
        if self.history.redo(scene) {
            self.retain_valid_selection(scene);
            self.request_document_frame();
        }
    }

    /// Undo the active terrain journal when it has a record, otherwise the
    /// scene history. Terrain pages live outside `SceneGraph`, so the normal
    /// scene undo cannot restore a sculpt stroke.
    pub(crate) fn undo_prefer_terrain(&mut self, scene: &mut SceneGraph) {
        if !self.apply_terrain_history(scene, false) {
            self.undo(scene);
        }
    }

    /// Redo the active terrain journal when it has a record, otherwise the
    /// scene history.
    pub(crate) fn redo_prefer_terrain(&mut self, scene: &mut SceneGraph) {
        if !self.apply_terrain_history(scene, true) {
            self.redo(scene);
        }
    }

    fn apply_terrain_history(&mut self, scene: &mut SceneGraph, forward: bool) -> bool {
        let Some(root) = self.terrain().project_root().map(std::path::Path::to_path_buf) else {
            return false;
        };
        let reference = self.terrain().reference().trim().to_string();
        if reference.is_empty() {
            return false;
        }
        let Ok(manifest_path) =
            crate::terrain_authoring::manifest_path_for(root.as_path(), &reference)
        else {
            return false;
        };
        let available = if forward {
            crate::commands::terrain::history_can_redo(Some(manifest_path.as_path()))
        } else {
            crate::commands::terrain::history_can_undo(Some(manifest_path.as_path()))
        };
        if !available {
            return false;
        }
        let command = crate::commands::parser::ParsedCommand {
            raw: format!("/terrain.{}", if forward { "redo" } else { "undo" }),
            name: if forward { "terrain.redo" } else { "terrain.undo" }.to_string(),
            args: std::collections::BTreeMap::from([(
                "path".to_string(),
                reference.clone(),
            )]),
            positional: Vec::new(),
            structured_args: Some(serde_json::json!({"path": reference})),
        };
        let output = crate::commands::terrain::execute_with_scene(
            &command,
            Some(root.as_path()),
            scene,
        );
        if !output.changed {
            return false;
        }
        self.terrain_mut().set_reference(command.args["path"].clone());
        let _ = self.terrain_mut().refresh();
        crate::native_workbench::invalidate_terrain_hover_cache();
        self.game_viewport_mut().invalidate_terrain_preview();
        self.request_canvas_frame();
        true
    }

    pub fn copy_selected(&mut self) {
        self.clipboard = self.game_viewport.selected.clone();
    }

    pub fn copy_node(&mut self, id: raf_core::scene::SceneNodeId) {
        self.clipboard = vec![id];
    }

    pub fn has_clipboard(&self) -> bool {
        !self.clipboard.is_empty()
    }

    pub fn paste_selected(&mut self, scene: &mut SceneGraph) {
        self.paste_clipboard(scene);
    }

    pub fn paste_into(
        &mut self,
        scene: &mut SceneGraph,
        parent: Option<raf_core::scene::SceneNodeId>,
    ) {
        let before = scene.clone();
        let duplicated = self
            .clipboard
            .iter()
            .filter_map(|id| scene.duplicate_node_into(*id, parent))
            .collect::<Vec<_>>();
        if duplicated.is_empty() {
            return;
        }
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = duplicated;
        self.request_document_frame();
    }

    pub fn select_children(&mut self, scene: &SceneGraph, parent: raf_core::scene::SceneNodeId) {
        let Some(node) = scene.get(parent) else {
            return;
        };
        let mut selected = Vec::new();
        let mut stack = node.children.clone();
        while let Some(id) = stack.pop() {
            if let Some(child) = scene.get(id) {
                if !child.name.is_empty() && child.visible {
                    selected.push(id);
                }
                stack.extend(child.children.iter().copied());
            }
        }
        self.game_viewport.selected = selected;
        self.request_overlay_frame();
    }

    pub fn reparent_to_root(&mut self, scene: &mut SceneGraph, id: raf_core::scene::SceneNodeId) {
        let before = scene.clone();
        if scene.reparent_node(id, None) {
            self.history.record_if_changed(before, scene);
            self.game_viewport.selected = vec![id];
            self.request_document_frame();
        }
    }

    pub fn reparent_nodes(
        &mut self,
        scene: &mut SceneGraph,
        ids: &[raf_core::scene::SceneNodeId],
        parent: Option<raf_core::scene::SceneNodeId>,
    ) -> bool {
        let before = scene.clone();
        if !scene.reparent_nodes_before(ids, parent, None) {
            return false;
        }
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = ids
            .iter()
            .copied()
            .filter(|id| scene.is_valid_node(*id))
            .collect();
        self.request_document_frame();
        true
    }

    pub fn ungroup(&mut self, scene: &mut SceneGraph, id: raf_core::scene::SceneNodeId) {
        let before = scene.clone();
        if scene.ungroup_node(id) {
            self.history.record_if_changed(before, scene);
            self.game_viewport
                .selected
                .retain(|selected| scene.is_valid_node(*selected));
            self.request_document_frame();
        }
    }

    pub fn select_all(&mut self, scene: &SceneGraph) {
        self.game_viewport.selected = scene
            .roots()
            .iter()
            .copied()
            .filter(|id| scene.is_valid_node(*id))
            .collect();
        self.request_overlay_frame();
    }

    /// Dispatches application shortcuts through the same registry used by
    /// menus, RafUI and automation. Text focus is supplied by the retained
    /// surface host; passive cursor hover never disables viewport shortcuts.
    pub fn dispatch_shortcuts(
        &mut self,
        input: &InputSnapshot,
        scene: &mut SceneGraph,
        text_input_focused: bool,
        project_open: bool,
    ) -> Vec<String> {
        let state = EditorCommandAvailability {
            project_open,
            project_type: Some(self.project_type),
            has_selection: !self.game_viewport.selected.is_empty(),
            text_input_focused,
            modal_open: false,
            viewport_active: true,
        };
        if !self.command_registry.enqueue_shortcut(input, state) {
            return Vec::new();
        }

        let envelopes = self.command_registry.drain().collect::<Vec<_>>();
        let mut dispatched = Vec::new();
        for envelope in envelopes {
            dispatched.push(envelope.id.clone());
            match envelope.id.as_str() {
                crate::application_menu::command::EDIT_UNDO => {
                    self.undo_prefer_terrain(scene);
                }
                crate::application_menu::command::EDIT_REDO => {
                    self.redo_prefer_terrain(scene);
                }
                crate::application_menu::command::EDIT_DUPLICATE => {
                    self.duplicate_selection(scene);
                }
                crate::application_menu::command::EDIT_COPY => {
                    self.copy_selected();
                }
                crate::application_menu::command::EDIT_PASTE => {
                    self.paste_clipboard(scene);
                }
                crate::application_menu::command::EDIT_DELETE => {
                    self.delete_selection(scene);
                }
                crate::application_menu::command::EDIT_SELECT_ALL => {
                    self.select_all(scene);
                }
                crate::application_menu::command::PROJECT_SAVE => {
                    self.request_ui_frame();
                }
                crate::application_menu::command::SEARCH_OPEN => {
                    self.request_ui_frame();
                }
                "navigation.bake" | "navigation.info" | "navigation.debug" => {
                    let command = crate::commands::parser::ParsedCommand {
                        raw: format!("/{}", envelope.id),
                        name: envelope.id.clone(),
                        args: std::collections::BTreeMap::new(),
                        positional: Vec::new(),
                        structured_args: None,
                    };
                    let _ = crate::navigation::execute_editor_command(self, scene, &command);
                }
                _ => {}
            }
        }
        dispatched
    }

    pub fn graphics(&self) -> &RenderRuntime {
        &self.graphics
    }

    pub fn project_type(&self) -> ProjectType {
        self.project_type
    }

    pub fn set_project_type(&mut self, project_type: ProjectType) {
        if self.project_type == project_type {
            return;
        }
        self.project_type = project_type;
        self.cached_game_canvas = None;
        self.graphics.request_frame(FrameInvalidation::UI);
    }

    pub fn reset_document(&mut self) {
        self.cached_game_canvas = None;
        self.game_viewport.selected.clear();
        self.game_viewport.bridge_mut().reset_isometric_view();
        self.history = SceneHistory::default();
        self.attached_undo = None;
        self.clipboard.clear();
        self.navigation.clear();
        self.terrain = EditorTerrainAuthoring::default();
        self.lighting_bake = EditorLightingBake::default();
        self.graphics.request_frame(
            FrameInvalidation::DOCUMENT | FrameInvalidation::UI | FrameInvalidation::CAMERA,
        );
    }

    pub fn graphics_mut(&mut self) -> &mut RenderRuntime {
        &mut self.graphics
    }

    /// Split the two native Game viewport resources for one Agent frame. The
    /// borrow is explicit so capture and scene commands cannot accidentally
    /// create a second renderer or a parallel viewport state.
    pub fn game_viewport_and_graphics_mut(
        &mut self,
    ) -> (&mut NativeGameViewportController, &mut RenderRuntime) {
        (&mut self.game_viewport, &mut self.graphics)
    }

    pub(crate) fn agent_document_ports_mut(
        &mut self,
    ) -> (
        &mut NativeGameViewportController,
        &mut RenderRuntime,
        &mut SceneHistory,
        &raf_nodes::NodeGraph,
    ) {
        (
            &mut self.game_viewport,
            &mut self.graphics,
            &mut self.history,
            &self.node_graph,
        )
    }

    pub fn capture_last_viewport_rgba(&self) -> Result<SceneFrameCapture, String> {
        self.graphics.capture_last_scene_rgba()
    }

    pub fn layout(&self) -> EditorFrameLayout {
        self.layout
    }

    pub fn bottom_dock_is_collapsed(&self) -> bool {
        !self.layout_request.bottom_expanded
    }

    pub fn requested_bottom_dock_height(&self) -> f32 {
        self.layout_request.bottom_height
    }

    pub fn set_layout_request(&mut self, mut request: EditorLayoutRequest) {
        if request.kind == crate::editor_layout::EditorWorkbenchKind::Electronics {
            if self.layout_request.kind == request.kind {
                request.right_width = self.layout_request.right_width;
            } else {
                self.electronics_library_width = request.left_width.max(224.0);
            }
        }
        self.layout_request = request;
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics.request_frame(FrameInvalidation::WINDOW);
    }

    /// Panel policy is transient presentation state; authored widths survive
    /// switching between the compact rail and the full library.
    pub fn configure_electronics_workspace(&mut self, library_open: bool, inspector_open: bool) {
        if self.layout_request.kind != crate::editor_layout::EditorWorkbenchKind::Electronics {
            return;
        }
        let library_open =
            library_open && (!inspector_open || self.layout_request.logical_size[0] >= 980.0);
        let inspector_open = inspector_open && self.layout_request.logical_size[0] >= 720.0;
        let width = if library_open {
            self.electronics_library_width
        } else {
            crate::editor_layout::ELECTRONICS_RAIL_WIDTH
        };
        if self.layout_request.left_width == width
            && self.layout_request.right_visible == inspector_open
            && self.layout_request.left_visible
        {
            return;
        }
        self.layout_request.left_width = width;
        self.layout_request.left_visible = true;
        self.layout_request.right_visible = inspector_open;
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    /// Updates the authored width of the left workbench panel while keeping
    /// the canvas and right panel under the same layout solver.
    pub fn resize_left_panel(&mut self, width: f32) {
        self.layout_request.left_width = width.clamp(224.0, 760.0);
        if self.layout_request.kind == crate::editor_layout::EditorWorkbenchKind::Electronics {
            self.electronics_library_width = self.layout_request.left_width;
        }
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    /// Updates the authored width of the right workbench panel while keeping
    /// the canvas and left panel under the same layout solver.
    pub fn resize_right_panel(&mut self, width: f32) {
        self.layout_request.right_width = width.clamp(260.0, 760.0);
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    /// Updates the expanded utility dock height without allowing it to erase
    /// the authoring canvas on small windows.
    pub fn resize_bottom_dock(&mut self, height: f32) {
        self.layout_request.bottom_height =
            height.clamp(EDITOR_DOCK_MIN_HEIGHT, EDITOR_DOCK_MAX_HEIGHT);
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    pub fn set_bottom_dock_collapsed(&mut self, collapsed: bool) {
        let expanded = !collapsed;
        if self.layout_request.bottom_expanded == expanded {
            return;
        }
        self.layout_request.bottom_expanded = expanded;
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    pub fn toggle_bottom_dock(&mut self) {
        self.layout_request.bottom_expanded = !self.layout_request.bottom_expanded;
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    pub fn toggle_left_panel(&mut self) {
        self.layout_request.left_visible = !self.layout_request.left_visible;
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    pub fn toggle_right_panel(&mut self) {
        self.layout_request.right_visible = !self.layout_request.right_visible;
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::WINDOW | FrameInvalidation::UI);
    }

    pub fn resize(&mut self, target_size: [u32; 2], scale_factor: f32) {
        if target_size.contains(&0) {
            return;
        }
        if self.target_size == target_size && self.scale_factor == scale_factor.max(0.25) {
            return;
        }
        self.target_size = target_size;
        self.scale_factor = scale_factor.max(0.25);
        self.layout_request.logical_size = [
            self.target_size[0] as f32 / self.scale_factor,
            self.target_size[1] as f32 / self.scale_factor,
        ];
        self.layout = EditorFrameLayout::compute(self.layout_request);
        self.cached_game_canvas = None;
        self.graphics.request_frame(FrameInvalidation::WINDOW);
    }

    pub fn set_pacing_profile(&mut self, profile: FramePacingProfile) {
        self.graphics.set_frame_pacing_profile(profile);
        self.dynamic_resolution
            .reset(self.graphics.scheduler().budget());
    }

    /// Switches the editor camera between the authored 3D perspective and the
    /// fixed orthographic 2D authoring view of the same 3D world.
    pub fn set_editor_view_mode(&mut self, mode: EditorViewMode) {
        self.game_viewport.set_editor_view_mode(mode);
        self.request_canvas_frame();
    }

    pub fn editor_view_mode(&self) -> EditorViewMode {
        self.game_viewport.editor_view_mode()
    }

    /// Applies project-local viewport options on top of the global engine policy.
    pub fn apply_project_settings(&mut self, settings: &ProjectSettings) {
        self.game_viewport.apply_project_settings(settings);
        let (min_scale, max_scale) = settings.viewport_resolution.resolution_range();
        if self.dynamic_resolution.set_resolution_limits(
            min_scale,
            max_scale,
            settings.viewport_resolution == ViewportResolutionMode::Efficient,
        ) {
            self.dynamic_resolution
                .reset(self.graphics.scheduler().budget());
            self.graphics.request_frame(FrameInvalidation::EXPLICIT);
        }
    }

    pub fn set_project_asset_root(&mut self, project_root: Option<&Path>) {
        self.game_viewport.set_project_asset_root(project_root);
        self.navigation.set_project_root(project_root);
        self.terrain.set_project_root(project_root);
        self.lighting_bake.set_project_root(project_root);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::ASSET_UPLOAD | FrameInvalidation::EXPLICIT);
    }

    /// Decode visible project textures before the first textured viewport frame.
    pub fn prewarm_scene_textures(
        &mut self,
        scene: &raf_core::scene::graph::SceneGraph,
        quality: raf_core::project::TextureQualityMode,
    ) {
        self.game_viewport.prewarm_scene_textures(scene, quality);
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::ASSET_UPLOAD | FrameInvalidation::EXPLICIT);
    }

    pub fn apply_engine_settings(
        &mut self,
        settings: &EngineSettings,
        advanced_gpu_features_allowed: bool,
    ) {
        self.ui_language = settings.language;
        self.game_viewport.apply_engine_settings(settings);
        self.cached_game_canvas = None;
        self.graphics.configure(
            settings.render_execution_policy,
            advanced_gpu_features_allowed,
        );
        self.graphics.set_frame_limit(settings.fps_limit);
        self.graphics.request_frame(
            FrameInvalidation::WINDOW | FrameInvalidation::DOCUMENT | FrameInvalidation::UI,
        );
    }

    pub fn set_frame_limit(&mut self, fps_limit: u32) {
        self.graphics.set_frame_limit(fps_limit);
    }

    pub fn set_present_refresh_hz(&mut self, refresh_hz: Option<u16>) {
        self.graphics.set_present_refresh_hz(refresh_hz);
    }

    pub fn update_game_input(
        &mut self,
        input: &InputSnapshot,
        scene: &mut SceneGraph,
    ) -> NativeViewportUpdate {
        self.update_scene_input_in(input, scene, self.layout.canvas, true)
    }

    /// Feeds viewport input for a scene hosted in `canvas`. Electronics PCB 3D
    /// uses this without writing Game scene history.
    pub fn update_scene_input_in(
        &mut self,
        input: &InputSnapshot,
        scene: &mut SceneGraph,
        canvas: crate::editor_layout::EditorRect,
        record_game_history: bool,
    ) -> NativeViewportUpdate {
        let update = self.game_viewport.process_input(
            input,
            &mut self.input_router,
            ViewportInputRect::new(canvas.x, canvas.y, canvas.width, canvas.height),
            scene,
        );
        if record_game_history {
            if let Some(before) = self.game_viewport.take_completed_scene_edit_snapshot() {
                self.history.record_if_changed(before, scene);
            }
        } else {
            let _ = self.game_viewport.take_completed_scene_edit_snapshot();
        }
        if update.scene_changed {
            self.cached_game_canvas = None;
            self.graphics.request_frame(FrameInvalidation::DOCUMENT);
        }
        if update.selection_changed {
            self.graphics
                .request_frame(FrameInvalidation::OVERLAY | FrameInvalidation::UI);
        }
        if update.needs_redraw {
            self.cached_game_canvas = None;
            self.graphics.request_frame(FrameInvalidation::CAMERA);
        }
        self.graphics.set_continuous_frame_reason(
            FrameInvalidation::POINTER_CAPTURE,
            self.input_router.has_pointer_capture(),
        );
        self.graphics
            .set_continuous_frame_reason(FrameInvalidation::CAMERA, update.camera_motion);
        update
    }

    pub(crate) fn request_document_frame(&mut self) {
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::DOCUMENT | FrameInvalidation::UI);
    }

    fn retain_valid_selection(&mut self, scene: &SceneGraph) {
        self.game_viewport
            .selected
            .retain(|id| scene.is_valid_node(*id));
    }

    fn duplicate_selection(&mut self, scene: &mut SceneGraph) {
        let selected = self.game_viewport.selected.clone();
        if selected.is_empty() {
            return;
        }
        let before = scene.clone();
        let mut duplicated = Vec::new();
        for id in selected {
            if let Some(new_id) = scene.duplicate_node(id) {
                duplicated.push(new_id);
            }
        }
        if duplicated.is_empty() {
            return;
        }
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = duplicated;
        self.request_document_frame();
    }

    fn paste_clipboard(&mut self, scene: &mut SceneGraph) {
        let before = scene.clone();
        let duplicated = self
            .clipboard
            .iter()
            .filter_map(|id| scene.duplicate_node(*id))
            .collect::<Vec<_>>();
        if duplicated.is_empty() {
            return;
        }
        self.history.record_if_changed(before, scene);
        self.game_viewport.selected = duplicated;
        self.request_document_frame();
    }

    fn delete_selection(&mut self, scene: &mut SceneGraph) {
        let selected = self.game_viewport.selected.clone();
        if selected.is_empty() {
            return;
        }
        // Terrain roots and regions are only removable through their dedicated
        // terrain commands. The generic delete explains where to go instead of
        // failing silently.
        if let Some(id) = selected
            .iter()
            .find(|id| scene.terrain_deletion_block_reason(**id).is_some())
        {
            if let Some(reason) = scene.terrain_deletion_block_reason(*id) {
                self.terrain_mut().set_error(reason);
                self.request_ui_frame();
                return;
            }
        }
        let before = scene.clone();
        let mut removed = false;
        for id in selected {
            removed |= scene.remove_node(id);
        }
        if !removed {
            return;
        }
        self.history.record_if_changed(before, scene);
        self.retain_valid_selection(scene);
        self.request_document_frame();
    }

    /// Must run after every RafUI and canvas consumer has processed the same
    /// immutable snapshot. It releases captures only after owners saw mouse-up.
    pub fn finish_input_frame(&mut self, input: &InputSnapshot) {
        self.input_router.finish_frame(input);
        self.graphics.set_continuous_frame_reason(
            FrameInvalidation::POINTER_CAPTURE,
            self.input_router.has_pointer_capture(),
        );
    }

    pub fn request_ui_frame(&mut self) {
        self.graphics.request_frame(FrameInvalidation::UI);
    }

    pub fn request_canvas_frame(&mut self) {
        self.cached_game_canvas = None;
        self.graphics
            .request_frame(FrameInvalidation::DOCUMENT | FrameInvalidation::UI);
    }

    pub fn request_overlay_frame(&mut self) {
        self.graphics
            .request_frame(FrameInvalidation::OVERLAY | FrameInvalidation::UI);
    }

    pub fn request_animation_frame(&mut self) {
        self.graphics
            .request_frame(FrameInvalidation::ANIMATION | FrameInvalidation::UI);
    }

    /// Requests one render to pump the texture ingress while a visible decode
    /// is pending. The editor is event-driven, so the frame loop polls the
    /// admission state instead of waiting for unrelated input to reveal the
    /// texture that lands on the worker thread.
    pub fn request_texture_admission_frame(&mut self) {
        self.graphics
            .request_frame(FrameInvalidation::ASSET_UPLOAD | FrameInvalidation::UI);
    }

    pub fn set_window_focused(&mut self, focused: bool) {
        self.graphics.scheduler_mut().set_window_focused(focused);
        self.request_ui_frame();
    }

    /// Window-focus state last applied to the frame scheduler.
    pub fn window_focused(&self) -> bool {
        self.graphics.window_focused()
    }

    /// Stops scheduling frames while the window is minimized and requests a
    /// fresh frame when it is restored.
    pub fn set_suspended(&mut self, suspended: bool) {
        if self.window_suspended() == suspended {
            return;
        }
        self.graphics.set_suspended(suspended);
        tracing::debug!(suspended, "Editor presentation suspension changed");
        if !suspended {
            self.request_ui_frame();
        }
    }

    pub fn window_suspended(&self) -> bool {
        self.graphics.suspended()
    }

    pub fn set_continuous_ui_motion(&mut self, active: bool) {
        self.graphics
            .set_continuous_frame_reason(FrameInvalidation::ANIMATION, active);
    }

    /// Keeps the editable viewport refreshing while particle previews animate.
    pub fn set_continuous_particle_preview(&mut self, active: bool) {
        self.graphics
            .set_continuous_frame_reason(FrameInvalidation::DOCUMENT, active);
        if active {
            self.cached_game_canvas = None;
        }
    }

    /// Installs the editor draft snapshot without mutating the scene or file.
    pub fn set_particle_preview_override(
        &mut self,
        preview: Option<raf_render::particles::ParticlePreviewOverride>,
    ) {
        let key = preview
            .as_ref()
            .map(|preview| (preview.asset_path.clone(), preview.revision));
        if self.last_particle_preview_key == key {
            return;
        }
        self.last_particle_preview_key = key;
        self.game_viewport
            .set_particle_preview_override(preview);
        self.cached_game_canvas = None;
        self.request_canvas_frame();
    }

    pub fn particle_preview_override_key(&self) -> Option<(String, u64)> {
        self.last_particle_preview_key.clone()
    }

    pub fn set_continuous_text_input(&mut self, active: bool) {
        self.graphics
            .set_continuous_frame_reason(FrameInvalidation::UI, active);
    }

    /// Keeps the native frame loop active while a performance benchmark is
    /// sampling. Without this an idle editor stops presenting frames and the
    /// benchmark would only capture a handful of samples.
    pub fn set_benchmark_sampling(&mut self, active: bool) {
        let reasons =
            FrameInvalidation::DOCUMENT | FrameInvalidation::WINDOW | FrameInvalidation::UI;
        self.graphics.set_continuous_frame_reason(reasons, active);
        if active {
            self.cached_game_canvas = None;
            self.graphics.request_frame(reasons);
        }
    }

    /// Returns the measured presentation rate of the completed editor frames.
    /// This is not the configured FPS ceiling from EngineSettings.
    pub fn presented_fps(&self) -> f32 {
        if self.composition_error.is_some() {
            return 0.0;
        }
        self.graphics.snapshot().scheduler_metrics.presented_fps
    }

    /// Records that the retained compositor could not produce a frame. While
    /// this is set, FPS readouts report zero instead of the retry cadence.
    pub fn note_composition_failure(&mut self, error: String) {
        self.composition_error = Some(error);
        self.viewport_fps = 0.0;
    }

    /// Clears the failure state after a frame was presented again.
    pub fn note_composition_success(&mut self) {
        self.composition_error = None;
    }

    pub fn composition_failed(&self) -> bool {
        self.composition_error.is_some()
    }

    pub fn composition_error(&self) -> Option<&str> {
        self.composition_error.as_deref()
    }

    /// Actual render target size in physical pixels.
    pub fn target_size(&self) -> [u32; 2] {
        self.target_size
    }

    /// Returns the refresh rate of the 3D viewport layer, not the final
    /// window presentation rate. UI-only frames and cached canvas reuse are
    /// deliberately excluded so the editor can reveal whether the viewport
    /// itself is refreshing or merely being composited again.
    pub fn viewport_fps(&self, now_seconds: f64) -> f32 {
        if self.composition_error.is_some()
            || self.last_viewport_present_seconds <= 0.0
            || !now_seconds.is_finite()
            || now_seconds - self.last_viewport_present_seconds > 0.75
        {
            0.0
        } else {
            self.viewport_fps
        }
    }

    pub fn performance_metrics(&self) -> FrameSchedulerMetrics {
        self.graphics.snapshot().scheduler_metrics
    }

    pub fn active_frame_activity(&self) -> FrameActivity {
        self.active_frame
            .map(|permit| permit.activity)
            .unwrap_or(FrameActivity::Idle)
    }

    pub fn active_frame_reason_label(&self) -> &'static str {
        self.active_frame
            .map(|permit| permit.reasons.primary_label())
            .unwrap_or("Idle")
    }

    /// Describes whether the next composition will refresh the 3D canvas or
    /// reuse its retained layer. This is a diagnostic state, not a second
    /// renderer: the viewport and RafUI still share one final presentation.
    pub fn canvas_status_label(&self) -> &'static str {
        let Some(permit) = self.active_frame else {
            return "Idle";
        };
        if !canvas_requires_render(permit.reasons) && self.cached_game_canvas.is_some() {
            "Cached"
        } else if self.project_type == ProjectType::Game {
            "Render"
        } else {
            "CAD"
        }
    }

    pub fn begin_frame(&mut self, now_seconds: f64) -> bool {
        // One bounded, non-blocking poll per frame. Installing a finished
        // worker snapshot never waits for the bake itself.
        if self.navigation.poll_panel_job() {
            self.request_canvas_frame();
        }
        if self.terrain.poll_job().is_some() {
            self.game_viewport_mut().invalidate_terrain_preview();
            self.request_canvas_frame();
        }
        if let Some(finished) = self.lighting_bake.poll_job() {
            if let Ok(summary) = &finished.outcome {
                self.game_viewport_mut()
                    .set_baked_reference(Some(summary.reference.clone()));
                self.game_viewport_mut()
                    .set_baked_scene_name(Some(summary.scene.clone()));
            }
            self.request_canvas_frame();
        }
        if self.active_frame.is_some() {
            return true;
        }
        self.active_frame = self.graphics.next_frame(now_seconds);
        if self.active_frame.is_some() {
            self.frame_started_at = Some(Instant::now());
            self.scene_rendered_this_frame = false;
        }
        self.active_frame.is_some()
    }

    pub(crate) fn preview_graphics(&mut self, env: Option<&raf_core::environment::EnvironmentSettings>) {
        if self.game_viewport.studio_environment.as_ref() != env {
            self.game_viewport.studio_environment=env.cloned();
            self.cached_game_canvas=None;
            self.graphics.request_frame(FrameInvalidation::EXPLICIT);
        }
    }

    pub fn render_game_canvas(
        &mut self,
        scene: &SceneGraph,
        preview: Option<&SceneGraph>,
    ) -> Option<EditorCanvasLayer> {
        self.active_frame?;
        self.graphics
            .activate_surface(GraphicsSurfaceKind::SceneViewport);
        self.render_scene_canvas_in(scene, preview, self.layout.canvas)
    }

    /// Renders a scene into an arbitrary editor rectangle. Electronics reuses
    /// this path for the PCB 3D viewport without changing the Game canvas.
    pub fn render_scene_canvas_in(
        &mut self,
        scene: &SceneGraph,
        preview: Option<&SceneGraph>,
        canvas: crate::editor_layout::EditorRect,
    ) -> Option<EditorCanvasLayer> {
        self.active_frame?;
        self.graphics
            .activate_surface(GraphicsSurfaceKind::SceneViewport);
        let canvas_target = canvas.to_physical(self.scale_factor, self.target_size);
        if canvas_target.width == 0 || canvas_target.height == 0 {
            return None;
        }
        let scale = self.dynamic_resolution.scale().clamp(
            self.graphics.scheduler().budget().min_resolution_scale,
            self.graphics.scheduler().budget().max_resolution_scale,
        );
        let source_size = [
            ((canvas_target.width as f32) * scale).round().max(1.0) as u32,
            ((canvas_target.height as f32) * scale).round().max(1.0) as u32,
        ];
        let device_generation = self.graphics.snapshot().device_generation;
        let animation_preview = preview.map(SceneGraph::render_fingerprint);
        let must_render = self
            .active_frame
            .is_none_or(|permit| canvas_requires_render(permit.reasons));
        if !must_render {
            if let Some(cached) = self.cached_game_canvas.as_ref().filter(|cached| {
                cached.device_generation == device_generation
                    && cached.animation_preview == animation_preview
                    && cached.layer.source_size == source_size
                    && cached.layer.target_rect == canvas_target
            }) {
                self.canvas_cache_hits = self.canvas_cache_hits.saturating_add(1);
                return Some(cached.layer.clone());
            }
        }
        self.canvas_renders = self.canvas_renders.saturating_add(1);
        self.scene_rendered_this_frame = true;
        self.game_viewport.set_camera_helper_pixel_scale(
            source_size[0] as f32 / canvas.width.max(1.0),
        );
        let (navigation_static, navigation_agents) = self.navigation.overlay_lines();
        self.game_viewport
            .set_navigation_debug_lines(navigation_static, navigation_agents);
        let output =
            self.game_viewport
                .render(&mut self.graphics, preview.unwrap_or(scene), source_size);
        let layer = EditorCanvasLayer {
            output: Arc::new(output),
            source_size,
            target_rect: canvas_target,
        };
        self.cached_game_canvas = Some(CachedGameCanvas {
            device_generation,
            animation_preview,
            layer: layer.clone(),
        });
        Some(layer)
    }

    pub fn scene_rendered_this_frame(&self) -> bool {
        self.scene_rendered_this_frame
    }

    pub fn finish_frame(
        &mut self,
        presented_at_seconds: f64,
        frame_cpu_ms: f32,
        frame_gpu_ms: f32,
        total_cpu_ms: f32,
    ) {
        self.finish_composed_frame(presented_at_seconds, frame_cpu_ms, frame_gpu_ms, total_cpu_ms, None);
    }

    pub(crate) fn finish_composed_frame(
        &mut self,
        presented_at_seconds: f64,
        frame_cpu_ms: f32,
        frame_gpu_ms: f32,
        total_cpu_ms: f32,
        composed: Option<raf_render::api_graphic_basic::EditorCompositorMetrics>,
    ) {
        let Some(permit) = self.active_frame.take() else {
            return;
        };
        let measured_frame_cpu_ms = self
            .frame_started_at
            .take()
            .map(|started_at| started_at.elapsed().as_secs_f32() * 1000.0)
            .filter(|value| value.is_finite())
            .unwrap_or(frame_cpu_ms.max(0.0));
        self.last_frame_cpu_ms = measured_frame_cpu_ms;
        if measured_frame_cpu_ms > 100.0 {
            let snapshot = self.graphics.snapshot();
            let metrics = snapshot.last_frame_metrics;
            tracing::debug!(
                cpu_ms = measured_frame_cpu_ms,
                scene_rendered = self.scene_rendered_this_frame,
                packet_rebuilds = metrics.product_packet_rebuilds,
                upload_bytes = metrics.total_upload_bytes(),
                draw_calls = metrics.total_draw_calls(),
                product_revision = metrics.product_packet_revision,
                "editor frame exceeded 100 ms"
            );
        }
        if self.scene_rendered_this_frame {
            let presented_at_seconds = presented_at_seconds
                .max(self.last_viewport_present_seconds)
                .max(0.0);
            let interval = presented_at_seconds - self.last_viewport_present_seconds;
            if self.last_viewport_present_seconds > 0.0
                && interval.is_finite()
                && interval > 0.0001
                && interval <= 0.5
            {
                let sample_fps = (1.0 / interval).clamp(0.0, 10_000.0) as f32;
                self.viewport_fps = if self.viewport_fps <= f32::EPSILON {
                    sample_fps
                } else {
                    self.viewport_fps * 0.85 + sample_fps * 0.15
                };
            } else if interval > 0.5 {
                self.viewport_fps = 0.0;
            }
            self.last_viewport_present_seconds = presented_at_seconds;
        }
        let resolution_cpu_ms =
            if self.graphics.snapshot().is_gpu_active() && frame_gpu_ms <= f32::EPSILON {
                // CPU frame time cannot tell whether lowering GPU resolution will
                // help. Hold quality until ApiGraphicBasic has a real GPU sample
                // instead of degrading the viewport in response to UI/CPU work.
                0.0
            } else {
                measured_frame_cpu_ms
            };
        self.dynamic_resolution.update(
            self.graphics.scheduler().budget(),
            permit.activity,
            resolution_cpu_ms,
            frame_gpu_ms,
        );
        self.graphics.finish_frame(
            permit,
            presented_at_seconds,
            measured_frame_cpu_ms,
            frame_gpu_ms,
            total_cpu_ms,
        );
        crate::performance_telemetry::record_frame(
            measured_frame_cpu_ms,
            frame_gpu_ms,
            total_cpu_ms,
            self.target_size,
            &self.graphics.snapshot(),
            composed,
        );
    }

    pub fn cancel_frame(&mut self) {
        if let Some(permit) = self.active_frame.take() {
            self.frame_started_at = None;
            self.graphics.request_frame(permit.reasons);
        }
    }

    pub fn seconds_until_next_frame(&self, now_seconds: f64) -> Option<f64> {
        self.graphics
            .scheduler()
            .seconds_until_next_frame(now_seconds)
    }
}

/// Human-readable entity name for a `.rafparticle` reference.
fn particle_display_name(asset: &str) -> String {
    let normalized = asset.replace('\\', "/");
    let stem = normalized
        .rsplit('/')
        .next()
        .unwrap_or(asset)
        .trim_end_matches(".rafparticle");
    let spaced: String = stem
        .chars()
        .map(|character| if character == '_' { ' ' } else { character })
        .collect();
    let trimmed = spaced.trim();
    if trimmed.is_empty() {
        "Particle System".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::{InputKey, InputSnapshot};

    #[test]
    fn electronics_workspace_preserves_manual_width_across_rail_toggles() {
        let mut runtime =
            NativeEditorRuntime::new(EditorLayoutRequest::electronics([1600.0, 900.0]));
        runtime.resize_left_panel(312.0);
        runtime.configure_electronics_workspace(false, true);
        assert_eq!(
            runtime.layout().left_panel.unwrap().width,
            crate::editor_layout::ELECTRONICS_RAIL_WIDTH
        );
        assert!(runtime.layout().right_panel.is_some());
        runtime.configure_electronics_workspace(true, false);
        assert_eq!(runtime.layout().left_panel.unwrap().width, 312.0);
        assert!(runtime.layout().right_panel.is_none());
        runtime.configure_electronics_workspace(false, false);
        runtime.resize_right_panel(340.0);
        runtime.configure_electronics_workspace(false, true);
        assert_eq!(runtime.layout().right_panel.unwrap().width, 340.0);
        runtime.set_layout_request(EditorLayoutRequest::electronics([1600.0, 900.0]));
        runtime.configure_electronics_workspace(true, true);
        assert_eq!(runtime.layout().left_panel.unwrap().width, 312.0);
        assert_eq!(runtime.layout().right_panel.unwrap().width, 340.0);
        runtime.resize([900, 600], 1.0);
        runtime.configure_electronics_workspace(true, true);
        assert_eq!(
            runtime.layout().left_panel.unwrap().width,
            crate::editor_layout::ELECTRONICS_RAIL_WIDTH
        );
        assert_eq!(runtime.layout().right_panel.unwrap().width, 340.0);
        let mut game = NativeEditorRuntime::new(EditorLayoutRequest::game([1600.0, 900.0]));
        let before = game.layout();
        game.configure_electronics_workspace(false, false);
        assert_eq!(game.layout(), before);
    }

    #[test]
    fn overlay_frame_reuses_the_scene_canvas() {
        assert!(!canvas_requires_render(
            FrameInvalidation::OVERLAY | FrameInvalidation::UI
        ));
        assert!(canvas_requires_render(
            FrameInvalidation::DOCUMENT | FrameInvalidation::UI
        ));
        assert!(canvas_requires_render(FrameInvalidation::EXPLICIT));
    }

    #[test]
    fn held_wasd_keeps_camera_frames_continuous() {
        let mut runtime = NativeEditorRuntime::new(EditorLayoutRequest::game([1440.0, 900.0]));
        let mut scene = SceneGraph::default();
        let mut input = InputSnapshot::default();
        runtime.game_viewport_mut().wasd_speed = 0.5;
        input.keys_down.insert(InputKey::W);
        input.delta_seconds = 1.0 / 60.0;
        let target_before = runtime.game_viewport().bridge().camera_target();

        let update = runtime.update_game_input(&input, &mut scene);
        let target_after = runtime.game_viewport().bridge().camera_target();

        assert!(update.camera_motion);
        assert!(
            target_before.distance(target_after) > 0.05,
            "a sub-unit WASD multiplier must still produce visible movement per frame"
        );
        assert!(runtime
            .graphics()
            .scheduler()
            .pending()
            .contains(FrameInvalidation::CAMERA));

        assert!(runtime.begin_frame(0.0));
        runtime.finish_input_frame(&input);
        runtime.finish_frame(0.0, 0.0, 0.0, 0.0);
        assert!(runtime
            .graphics()
            .scheduler()
            .pending()
            .contains(FrameInvalidation::CAMERA));
    }

    #[test]
    fn environment_gesture_coalesces_a_drag_into_one_undo_step() {
        let mut runtime = NativeEditorRuntime::new(EditorLayoutRequest::game([1280.0, 720.0]));
        let mut scene = SceneGraph::default();
        let before = scene.clone();
        runtime.set_environment_gesture(true);
        for exposure in [1.1_f32, 1.2, 1.3] {
            let mut patch = serde_json::Map::new();
            patch.insert("exposure".to_string(), serde_json::json!(exposure));
            let next = scene.environment().patched(&patch).unwrap();
            scene.set_environment(next);
            runtime.record_environment_scene_change(before.clone(), &scene);
        }
        runtime.set_environment_gesture(false);

        assert!((scene.environment().exposure - 1.3).abs() < 1e-5);
        assert!(runtime.history.can_undo());
        runtime.undo(&mut scene);
        assert!((scene.environment().exposure - 1.0).abs() < 1e-5);
        assert!(!runtime.history.can_undo());
    }

    #[test]
    fn consecutive_environment_gestures_keep_separate_undo_steps() {
        let mut runtime = NativeEditorRuntime::new(EditorLayoutRequest::game([1280.0, 720.0]));
        let mut scene = SceneGraph::default();
        for exposure in [1.2_f32, 1.6] {
            let before = scene.clone();
            runtime.set_environment_gesture(true);
            let mut patch = serde_json::Map::new();
            patch.insert("exposure".to_string(), serde_json::json!(exposure));
            scene.set_environment(scene.environment().patched(&patch).unwrap());
            runtime.record_environment_scene_change(before, &scene);
            runtime.set_environment_gesture(false);
        }
        assert!((scene.environment().exposure - 1.6).abs() < 1e-5);
        runtime.undo(&mut scene);
        assert!((scene.environment().exposure - 1.2).abs() < 1e-5);
        runtime.undo(&mut scene);
        assert!((scene.environment().exposure - 1.0).abs() < 1e-5);
        assert!(!runtime.history.can_undo());
    }
}
