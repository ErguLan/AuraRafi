//! Native workbench compositor.
//!
//! The shell state and input lifecycle stay in `native_workbench.rs`; this
//! module owns only retained surface composition so the compositor does not
//! become a second state/controller implementation.

use super::*;
use crate::panels::agent_surface::build_dock_agent_surface;
use crate::panels::electronics_context_menu_surface::{
    build_electronics_context_menu_surface, ELECTRONICS_CONTEXT_MENU_HEIGHT,
    ELECTRONICS_CONTEXT_MENU_WIDTH,
};
use crate::panels::electronics_surface::{
    build_electronics_analysis_surface, build_electronics_delete_backdrop_surface,
    build_electronics_delete_modal_surface, ElectronicsAnalysisMotion,
    ELECTRONICS_DELETE_MODAL_HEIGHT, ELECTRONICS_DELETE_MODAL_WIDTH,
};
use crate::panels::nodes_surface::{
    build_nodes_context_menu_surface, build_nodes_palette_popup_surface,
    build_nodes_surface_with_host, NODES_CONTEXT_MENU_HEIGHT, NODES_CONTEXT_MENU_WIDTH,
    NODES_PALETTE_POPUP_HEIGHT, NODES_PALETTE_POPUP_WIDTH,
};
use crate::panels::project_surface::build_project_surface;
use crate::panels::viewport_toolbar_surface::build_viewport_toolbar_surface_measured;
use raf_render::api_graphic_basic::ui_surface::UiTextAtlasRequest;
use raf_ui::{UiTextOverflow, UiTextStyle};

const ASSETS_MENU_LAYER_Z: i16 = 800;
const ASSETS_BACKDROP_LAYER_Z: i16 = 900;
const ASSETS_MODAL_LAYER_Z: i16 = 1000;

impl NativeGameWorkbench {
    pub(super) fn build_surface(
        &mut self,
        layout: EditorFrameLayout,
        scene: &SceneGraph,
        selected: &[SceneNodeId],
        can_undo: bool,
        can_redo: bool,
        can_paste: bool,
        node_graph: &NodeGraph,
        selected_graph_node: Option<NodeId>,
        node_can_undo: bool,
        node_can_redo: bool,
        node_validation: Option<&crate::native_editor_runtime::NodeGraphValidation>,
        project: Option<&Project>,
        electronics: Option<&NativeElectronicsEditor>,
    ) -> UiSurface {
        let mut roots = Vec::new();
        let mut rules = Vec::new();
        self.agent_panel_rect = None;
        let search_results = self.project_catalog.search_results(&self.hierarchy_query);
        let hierarchy_menu_target = self.hierarchy_menu_target;
        let hierarchy_menu_label = hierarchy_menu_target
            .and_then(|(id, _)| scene.get(id))
            .map(|node| node.name.as_str());

        let mut append = |surface: UiSurface, rect: EditorRect| {
            let width = rect.width.max(0.0);
            let height = rect.height.max(0.0);
            let root_id = format!("{}.host", surface.id);
            let wrapper = UiNode::new(root_id, UiNodeKind::Root)
                .with_layout(raf_ui::UiLayout {
                    overflow: raf_ui::UiOverflow::Clip,
                    ..UiLayout::absolute(UiRect::new(rect.x, rect.y, width, height))
                })
                .with_style(UiStyle::transparent())
                .with_child(surface.root);
            roots.push(wrapper);
            rules.extend(surface.style_sheet.rules);
        };

        let mut application_bar = build_application_bar_surface(
            self.palette,
            &self.project_name,
            self.project_type,
            self.open_menu.as_deref(),
        );
        if let Some(index) = application_bar
            .root
            .children
            .iter()
            .position(|node| node.id == "application-bar.drag-region")
        {
            application_bar.root.children.insert(
                index,
                crate::agent_workspace_surface::button(
                    "application-bar.agents",
                    "agent_workspace.title",
                    "agent.workspace",
                    &self.palette.tokens(),
                )
                .with_icon(raf_ui::UiIcon::new(UiIconId::ChevronRight))
                .with_tooltip_key("agent_workspace.go_forward"),
            );
        }
        if self.project_type == ProjectType::Game {
            let children = &mut application_bar.root.children;
            let index = children
                .iter()
                .position(|node| node.id == "application-bar.drag-region")
                .unwrap_or(children.len());
            children.insert(
                index,
                raf_player::surface::runtime_controls(self.palette, &self.runtime_toolbar),
            );
            if layout.window.width < 1600.0 {
                children.retain(|node| {
                    node.id != "application-bar.context"
                        && !node.id.starts_with("application-bar.saved")
                });
            }
            if layout.window.width < 1300.0 {
                children.retain(|node| !node.id.starts_with("application-bar.command-search"));
            }
            if layout.window.width < 1100.0 {
                if let Some(project) = children
                    .iter_mut()
                    .find(|node| node.id == "application-bar.project")
                {
                    project.layout.basis[0] = 108.0;
                }
            }
        }
        if self.project_type == ProjectType::Electronics {
            application_bar =
                electronics_layout::compact_application_bar(application_bar, layout.window.width);
        }
        let electronics_menu_anchor = self
            .open_menu
            .as_deref()
            .and_then(|menu| electronics_layout::menu_anchor(&application_bar, menu));
        append(application_bar, layout.application_bar);

        let menu = build_application_menu(ApplicationMenuState {
            project_type: self.project_type,
            active_view: if self.project_type == ProjectType::Electronics {
                if electronics
                    .is_some_and(|e| e.active_surface() == raf_electronics::CadSurfaceKind::Pcb)
                {
                    ApplicationView::Pcb
                } else {
                    ApplicationView::Schematic
                }
            } else {
                ApplicationView::Scene
            },
            grid_visible: electronics.map_or(
                self.toolbar_state.grid_visible,
                NativeElectronicsEditor::grid_visible,
            ),
            hierarchy_visible: layout.left_panel.is_some_and(|left| {
                self.project_type != ProjectType::Electronics
                    || left.width > crate::editor_layout::ELECTRONICS_RAIL_WIDTH + 0.5
            }),
            inspector_visible: layout.right_panel.is_some(),
            undo_available: electronics.map_or(can_undo, NativeElectronicsEditor::can_undo),
            redo_available: electronics.map_or(can_redo, NativeElectronicsEditor::can_redo),
            selection_available: electronics
                .map_or(!selected.is_empty(), |e| e.selection().is_some()),
            select_all_available: electronics
                .map_or(!scene.roots().is_empty(), |e| !e.scene().objects.is_empty()),
            copy_available: electronics.map_or(!selected.is_empty(), |e| e.selection().is_some()),
            paste_available: can_paste,
        });
        if let Some(open_menu) = self.open_menu.as_deref() {
            if let Some(menu) = menu.menus.iter().find(|menu| menu.id == open_menu) {
                let menu_x = if self.project_type == ProjectType::Electronics {
                    electronics_menu_anchor.unwrap_or(8.0)
                } else {
                    (match open_menu {
                        "file" => 238.0,
                        "edit" => 294.0,
                        "view" => 350.0,
                        "project" => 410.0,
                        "help" => 486.0,
                        _ => 238.0,
                    }) - if self.project_type == ProjectType::Game && layout.window.width < 1100.0 {
                        40.0
                    } else {
                        0.0
                    }
                };
                append(
                    build_application_menu_popup_surface_with_submenu(
                        self.palette,
                        menu,
                        self.open_submenu.as_deref(),
                    ),
                    EditorRect::new(
                        menu_x,
                        layout.application_bar.height - (1.0 - self.menu_motion.value()) * 8.0,
                        APPLICATION_MENU_POPUP_WIDTH,
                        application_menu_popup_height(menu),
                    ),
                );
                if open_menu == "help" {
                    if let Some(submenu) = menu.items.iter().find_map(|item| match item {
                        raf_ui::UiMenuItem::Submenu(submenu)
                            if self.open_submenu.as_deref() == Some(submenu.id.as_str()) =>
                        {
                            Some(submenu)
                        }
                        _ => None,
                    }) {
                        append(
                            build_application_menu_popup_surface(self.palette, submenu),
                            EditorRect::new(
                                menu_x + APPLICATION_MENU_POPUP_WIDTH - 1.0,
                                layout.application_bar.height
                                    - (1.0 - self.menu_motion.value()) * 8.0,
                                APPLICATION_MENU_POPUP_WIDTH,
                                application_menu_popup_height(submenu),
                            ),
                        );
                    }
                }
            }
        }

        if let Some(left) = layout.left_panel {
            if self.project_type == ProjectType::Electronics {
                let data = electronics_model::ElectronicsWorkbenchData::from_editor(electronics);
                append(
                    if left.width <= crate::editor_layout::ELECTRONICS_RAIL_WIDTH + 0.5 {
                        self.build_electronics_rail()
                    } else {
                        crate::panels::electronics_navigator_surface::build_electronics_navigator_surface_with_state(
                        self.palette,
                        &self.electronics_navigator_tab,
                        &self.electronics_library_query,
                        &data.schematic_name,
                        data.counts,
                        &data.components,
                        &data.wires,
                        &data.library,
                        electronics.map_or(
                            raf_electronics::CadSurfaceKind::Schematic,
                            NativeElectronicsEditor::active_surface,
                        ),
                        data.layer_visibility,
                        crate::panels::electronics_navigator_surface::NavigatorDesktopState {
                            collapsed: Some(&self.electronics_workspace.collapsed_categories),
                            footprints_open: self.footprint_chooser.is_open(),
                            footprints: self
                                .footprint_chooser
                                .is_open()
                                .then_some(&self.footprint_chooser.model),
                        },
                    )
                    },
                    left,
                );
            } else {
                let hierarchy_row_height = self.agent_settings.hierarchy_row_height.max(1.0);
                let hierarchy_tree_height = self.hierarchy_tree_viewport_height(left);
                let view = self.hierarchy_model.refresh(
                    scene,
                    &self.hierarchy_query,
                    self.agent_settings.hierarchy_show_hidden,
                    self.hierarchy_scroll_offset,
                    hierarchy_tree_height,
                    hierarchy_row_height,
                );
                let max_scroll = (view.total_rows as f32 * hierarchy_row_height
                    - hierarchy_tree_height)
                    .max(0.0);
                let requested_scroll = self.hierarchy_scroll_offset;
                sync_hierarchy_scroll_state(
                    &mut self.host.session_mut().interaction.controls,
                    &mut self.hierarchy_scroll_offset,
                    requested_scroll,
                    max_scroll,
                );
                append(
                    if self.hierarchy_active_tab == "world" {
                        crate::panels::world_navigator_surface::build_world_navigator_surface(
                            self.palette,
                            self.world_system,
                            &self.lighting_section,
                            left.width < 300.0,
                        )
                    } else if self.hierarchy_active_tab == "interfaces"
                        && self.interface.workspace.active()
                    {
                        crate::panels::interface_surface::build_interface_hierarchy(
                            self.palette,
                            &self.interface,
                            [left.width, left.height],
                        )
                    } else if self.hierarchy_active_tab == "project-settings" {
                        crate::project_settings_surface::build_project_settings_navigation_surface(
                            self.palette,
                            self.project_settings_category,
                            left.width < 300.0,
                        )
                    } else {
                        self.build_hierarchy_document(
                            &view,
                            selected,
                            scene,
                            left,
                            can_paste,
                            &search_results,
                        )
                    },
                    left,
                );
                append(
                    build_hierarchy_context_overlay_surface(
                        self.palette,
                        hierarchy_menu_target,
                        self.hierarchy_empty_menu_open,
                        self.hierarchy_primitive_menu_open,
                        hierarchy_menu_label,
                        self.hierarchy_menu_position,
                        [layout.window.width, layout.window.height],
                        can_paste,
                    ),
                    layout.window,
                );
            }
        }

        if self.project_type == ProjectType::Game
            && !self.interface.workspace.active()
            && self.interface_overlay_visible()
        {
            append(
                crate::panels::interface_surface::build_interface_canvas(
                    self.palette,
                    &self.interface,
                    [layout.canvas.width, layout.canvas.height],
                ),
                layout.canvas,
            );
        }
        let canvas_chrome = if self.project_type == ProjectType::Electronics {
            Some((
                build_electronics_toolbar_surface(
                    self.palette,
                    electronics.map_or(
                        raf_electronics::CadSurfaceKind::Schematic,
                        NativeElectronicsEditor::active_surface,
                    ),
                    electronics.map_or(ElectronicsTool::Select, NativeElectronicsEditor::tool),
                    electronics.is_none_or(NativeElectronicsEditor::grid_visible),
                    electronics.is_none_or(NativeElectronicsEditor::labels_visible),
                    electronics.is_none_or(NativeElectronicsEditor::snap_enabled),
                    electronics.is_some_and(NativeElectronicsEditor::can_undo),
                    electronics.is_some_and(NativeElectronicsEditor::can_redo),
                    electronics.is_some_and(|editor| editor.selection().is_some()),
                    electronics.is_some_and(NativeElectronicsEditor::can_rotate_selection),
                    electronics.is_some_and(NativeElectronicsEditor::pcb_view_3d),
                    layout.window.width,
                ),
                layout.electronics_toolbar_rect(),
            ))
        } else if self.interface.workspace.active() {
            Some((
                crate::panels::interface_surface::build_interface_canvas(
                    self.palette,
                    &self.interface,
                    [layout.canvas.width, layout.canvas.height],
                ),
                layout.canvas,
            ))
        } else {
            let compact = self.toolbar_state.compact || layout.canvas.width < 232.0;
            let toolbar_state = crate::panels::viewport_toolbar_surface::ViewportToolbarState {
                compact,
                ..self.toolbar_state
            };
            let toolbar_width =
                (if compact { 196.0_f32 } else { 232.0_f32 }).min(layout.canvas.width.max(0.0));
            let theme = self.host.surface().theme.metrics;
            let text_scale = self.host.session().text_scale();
            let text_style =
                UiTextStyle::button(self.palette.tokens().text_muted).scaled_for_ui(text_scale);
            let atlas = &self.host.session().text_atlas;
            let measure_text = |text: &str| {
                let request = UiTextAtlasRequest::new(
                    "viewport.toolbar.measure",
                    text,
                    text_style,
                    1024.0,
                )
                .with_overflow(UiTextOverflow::Clip)
                .with_single_line(true);
                atlas.measure_prefix_width(&request, text, text.chars().count())
            };
            let mut toolbar = build_viewport_toolbar_surface_measured(
                self.palette,
                toolbar_state,
                toolbar_width,
                self.agent_settings.language,
                theme,
                measure_text,
                toolbar_state.actions_menu_open,
            )
            .0;
            if !selected.is_empty() {
                toolbar.root = toolbar.root.with_child(
                    crate::panels::viewport_toolbar_surface::agent_selection_button(
                        self.palette,
                    ),
                );
            }
            Some((toolbar, layout.canvas))
        };
        if let Some((chrome, rect)) = canvas_chrome {
            append(chrome, rect);
        }
        if self.project_type == ProjectType::Game && !self.interface.workspace.active() {
            let overlay = self.terrain_overlay_state(layout.canvas.width, layout.canvas.height);
            if overlay.is_visible() {
                append(
                    crate::panels::terrain_overlay::build_terrain_overlay_surface(
                        self.palette,
                        &overlay,
                    ),
                    layout.canvas,
                );
            }
        }
        if self.project_type == ProjectType::Game && !self.interface.workspace.active() {
            let mut view = self.pilot.bar_view(std::time::Instant::now());
            view.compact = layout.canvas.width < 760.0;
            if let Some((surface, rect)) =
                crate::panels::pilot_surface::build_pilot_bar_surface(self.palette, &view, layout.canvas)
            {
                append(surface, rect);
            }
        }
        if self.project_type == ProjectType::Electronics {
            {
                if let Some(editor) = electronics {
                    append(crate::panels::electronics_desktop_surface::build_electronics_document_chrome(self.palette, editor, layout.canvas), layout.canvas);
                }
                if let Some(editor) = electronics
                    .filter(|e| e.active_surface() == raf_electronics::CadSurfaceKind::Pcb)
                {
                    let width = (layout.canvas.width
                        - crate::panels::electronics_desktop_surface::TOOL_RAIL_WIDTH)
                        .max(0.0);
                    let height =
                        crate::panels::pcb_tool_options_surface::pcb_tool_options_height(width);
                    let rules = &editor.pcb().rules;
                    append(
                        crate::panels::pcb_tool_options_surface::pcb_tool_options(
                            self.palette,
                            editor.pcb_route_layer(),
                            editor.pcb_route_width(),
                            editor.grid_step(),
                            editor.camera().zoom * 25.4 / 96.0 * 100.0,
                            width,
                            self.agent_settings.language,
                            self.electronics_workspace.pcb_menu.as_deref(),
                            Some((rules.via_diameter, rules.via_drill)),
                        ),
                        EditorRect::new(
                            layout.canvas.x + crate::panels::electronics_desktop_surface::TOOL_RAIL_WIDTH,
                            layout.canvas.y + crate::panels::electronics_desktop_surface::DOCUMENT_HEIGHT,
                            width,
                            height,
                        ),
                    );
                    if editor.removed_trace_count() > 0 {
                        append(crate::panels::pcb_tool_options_surface::build_pcb_parked_traces_surface(self.palette,editor.removed_trace_count(),width,self.agent_settings.language),
                            crate::editor_layout::EditorRect{x:layout.electronics_canvas_for_pcb(true).x+10.0,y:layout.electronics_canvas_for_pcb(true).y+24.0,width:width.min(if width<340.0 {184.0}else{340.0}),height:if width<340.0 {64.0}else{36.0}});
                    }
                }
            }
            if let Some(position) =
                electronics.and_then(NativeElectronicsEditor::context_menu_position)
            {
                let has_selection = electronics.is_some_and(|editor| editor.selection().is_some());
                let can_duplicate = electronics.is_some_and(|editor| {
                    editor.selection().is_some_and(|selection| {
                        matches!(
                            selection.kind,
                            crate::electronics_controller::ElectronicsSelectionKind::Component
                                | crate::electronics_controller::ElectronicsSelectionKind::Pin
                        )
                    })
                });
                let can_route = electronics.is_some_and(|editor| {
                    editor.active_surface() == raf_electronics::CadSurfaceKind::Pcb
                        && editor
                            .interaction()
                            .selected
                            .as_ref()
                            .is_some_and(|selected| selected.object_id.starts_with("airwire:"))
                });
                let entrance = self.electronics_menu_entrance();
                append(
                    build_electronics_context_menu_surface(
                        self.palette,
                        has_selection,
                        can_duplicate,
                        can_route,
                    ),
                    clamp_rect_to_window(
                        EditorRect::new(
                            position[0],
                            position[1] - (1.0 - entrance) * 6.0,
                            ELECTRONICS_CONTEXT_MENU_WIDTH,
                            ELECTRONICS_CONTEXT_MENU_HEIGHT,
                        ),
                        layout.window,
                    ),
                );
            }
        }

        // Destructive confirmation is a blocking, window-space overlay: the scrim
        // covers the whole window so it cannot be mistaken for a panel, and the
        // modal itself is centred and clamped so it stays fully readable.
        if let Some(editor) = electronics.filter(|editor| editor.delete_confirm_pending()) {
            let item_count = editor.selection().map_or(0, |selection| {
                usize::from(
                    selection.kind
                        != crate::electronics_controller::ElectronicsSelectionKind::Other,
                )
            });
            append(
                build_electronics_delete_backdrop_surface(self.palette),
                layout.window,
            );
            let modal = EditorRect::new(
                layout.window.x + (layout.window.width - ELECTRONICS_DELETE_MODAL_WIDTH) * 0.5,
                layout.window.y + (layout.window.height - ELECTRONICS_DELETE_MODAL_HEIGHT) * 0.5,
                ELECTRONICS_DELETE_MODAL_WIDTH,
                ELECTRONICS_DELETE_MODAL_HEIGHT,
            );
            append(
                build_electronics_delete_modal_surface(
                    self.palette,
                    UiRect::new(modal.x, modal.y, modal.width, modal.height),
                    item_count,
                    self.electronics_menu_entrance(),
                ),
                modal,
            );
        }

        // The component creator is a second window-space modal. It never nests
        // inside a panel clip and only exists while the live editor reports it
        // open.
        if let Some(editor) = electronics {
            let window = UiRect::new(
                layout.window.x,
                layout.window.y,
                layout.window.width,
                layout.window.height,
            );
            if let Some((backdrop, modal)) =
                crate::panels::electronics_component_creator_surface::build_electronics_component_creator_from_editor(
                    self.palette,
                    window,
                    editor,
                    crate::panels::electronics_component_creator_surface::ElectronicsComponentCreatorMotion::new(
                        self.electronics_menu_entrance(),
                        1.0,
                    ),
                )
            {
                append(backdrop, layout.window);
                let rect = crate::panels::electronics_component_creator_surface::electronics_component_creator_rect(window);
                append(
                    modal,
                    EditorRect::new(rect.x, rect.y, rect.width, rect.height),
                );
            }
        }

        if let Some(right) = layout.right_panel {
            if self.project_type == ProjectType::Electronics {
                if self.electronics_workspace.pcb_menu.as_deref() == Some("rules") {
                    if let Some(editor) = electronics {
                        append(
                            crate::panels::electronics_rules_surface::build_rules_surface(
                                self.palette,
                                editor.pcb(),
                                editor.pcb_rule_net().as_deref(),
                            ),
                            right,
                        );
                    }
                } else if self.footprint_chooser.is_open() {
                    append(
                        crate::panels::electronics_footprint_surface::build_footprint_inspector_surface(
                            self.palette,
                            &self.footprint_chooser.model,
                            right.width,
                        ),
                        right,
                    );
                } else {
                    let data = electronics
                        .and_then(electronics_model::inspector_data)
                        .unwrap_or(electronics_model::ElectronicsInspectorData {
                            title: raf_core::i18n::t(
                                "app.electronics_no_selection",
                                self.agent_panel.borrow_mut().language,
                            ),
                            fields: Vec::new(),
                            pins: Vec::new(),
                        });
                    append(
                    crate::panels::electronics_inspector_surface::build_electronics_inspector_surface_with_page(
                        self.palette,
                        &data.title,
                        &data.fields,
                        &data.pins,
                        &self.inspector_sessions,
                        &self.electronics_workspace.inspector_page,
                        electronics.and_then(|editor| editor.fabrication_status()),
                        self.inspector_footprint_presentation.as_ref(),
                    ),
                    right,
                );
                }
            } else {
                let language = self.agent_panel.borrow().language;
                let right_surface = if self.project_type == ProjectType::Game
                    && self.particle_editor.is_some()
                {
                    let host = self.particle_editor.as_ref().expect("particle editor checked");
                    let asset_path = host.asset_path().trim().replace('\\', "/");
                    let preview_node = selected
                        .iter()
                        .filter_map(|id| scene.get(*id))
                        .find(|node| {
                            node.particle_system.as_ref().is_some_and(|component| {
                                component.asset.trim().replace('\\', "/") == asset_path
                            })
                        })
                        .or_else(|| {
                            scene.iter().find_map(|(_, node)| {
                                node.particle_system
                                    .as_ref()
                                    .filter(|component| {
                                        component.asset.trim().replace('\\', "/") == asset_path
                                    })
                                    .map(|_| node)
                            })
                        });
                    let preview_name = preview_node.map(|node| node.name.clone());
                    let ui = host.ui_state();
                    crate::panels::particle_system_surface::contextual_editor_surface(
                        self.palette,
                        host.asset(),
                        host.asset_path(),
                        &ui,
                        host.texture_options(),
                        preview_name.as_deref(),
                    )
                } else if self.hierarchy_active_tab == "world" {
                    match self.world_system {
                        WorldSystem::Environment | WorldSystem::Lighting => {
                            let lighting_ui = crate::panels::lighting_surface::LightingUiState {
                                phase: self.lighting_phase,
                                open_color: self.lighting_color_editor.as_deref(),
                                eyedropper: self.lighting_eyedropper.as_deref(),
                                recent_colors: &self.lighting_recent_colors,
                            };
                            crate::panels::lighting_surface::inspector_with_state(
                                self.palette,
                                scene.environment(),
                                &self.lighting_section,
                                self.lighting_preview_neutral,
                                self.lighting_error,
                                &lighting_ui,
                                &self.lighting_bake_panel,
                                language,
                            )
                        }
                        WorldSystem::Terrain => {
                            let view = crate::panels::terrain_surface::TerrainPanelView {
                                host: &self.terrain_panel,
                                tool: self.terrain_workspace.tool(),
                                thumbnails: self.terrain_workspace.thumbnails(),
                                region_points: self.terrain_workspace.region().points(),
                                measure: self.terrain_workspace.measure(),
                                sculpt: self.terrain_workspace.sculpt_settings(),
                                brush: self.terrain_workspace.brush().clone(),
                                language,
                            };
                            crate::panels::terrain_surface::build_terrain_surface(
                                self.palette,
                                &view,
                                right.width,
                                right.height,
                            )
                        }
                        WorldSystem::Navigation => {
                            crate::panels::navigation_surface::build_navigation_surface(
                                self.palette,
                                &self.navigation_panel,
                                right.width,
                                right.height,
                                language,
                            )
                        }
                        _ => {
                            if let Some(project) = project {
                                crate::project_settings_surface::build_world_system_panel(
                                    self.palette,
                                    self.world_system,
                                    project,
                                    scene,
                                    language,
                                )
                            } else {
                                build_inspector_surface_with_assets(
                                    self.palette,
                                    scene,
                                    selected.first().copied(),
                                    &self.inspector_sessions,
                                    1.0,
                                    self.inspector_view,
                                    self.agent_settings.display_unit,
                                    self.project_catalog.assets(),
                                    self.assets_project_root.as_deref(),
                                )
                            }
                        }
                    }
                } else if self.hierarchy_active_tab == "project-settings" {
                    if let Some(project) = project {
                        let terrain =
                            crate::project_settings_surface::ProjectSettingsTerrainState {
                                root_name: self.terrain_root.as_ref().map(|root| root.name.clone()),
                                asset_path: self
                                    .terrain_root
                                    .as_ref()
                                    .map(|root| root.asset.clone())
                                    .filter(|asset| !asset.is_empty()),
                                pending: self.terrain_remove_pending,
                                confirm_text: self.terrain_remove_confirm.clone(),
                            };
                        let cameras =
                            crate::project_settings_surface::project_camera_options(scene);
                        crate::project_settings_surface::build_project_settings_category_panel(
                            self.palette,
                            project,
                            self.agent_settings.command_console_enabled,
                            &terrain,
                            &cameras,
                            self.project_settings_category,
                        )
                    } else {
                        build_inspector_surface_with_assets(
                            self.palette,
                            scene,
                            selected.first().copied(),
                            &self.inspector_sessions,
                            1.0,
                            self.inspector_view,
                            self.agent_settings.display_unit,
                            self.project_catalog.assets(),
                            self.assets_project_root.as_deref(),
                        )
                    }
                } else if self.hierarchy_active_tab == "interfaces"
                    && self.interface.workspace.active()
                    && self.inspector_view.tab
                        == crate::panels::inspector_surface::InspectorTab::Properties
                {
                    let properties =
                        crate::panels::interface_surface::build_interface_inspector(
                            self.palette,
                            &self.interface,
                            [(right.width - 12.0).max(1.0), right.height],
                        );
                    let mut inspector =
                        crate::panels::inspector_surface::build_inspector_with_content(
                            self.palette,
                            1.0,
                            self.inspector_view,
                            properties.root,
                        );
                    inspector
                        .style_sheet
                        .rules
                        .extend(properties.style_sheet.rules);
                    inspector
                } else {
                    build_inspector_surface_with_assets(
                        self.palette,
                        scene,
                        selected.first().copied(),
                        &self.inspector_sessions,
                        1.0,
                        self.inspector_view,
                        self.agent_settings.display_unit,
                        self.project_catalog.assets(),
                        self.assets_project_root.as_deref(),
                    )
                };
                append(right_surface, right);
                if self.project_type == ProjectType::Game {
                    let popover = self.particle_editor.as_ref().and_then(|host| {
                        let ui = host.ui_state();
                        let path = ui.open_color.clone()?;
                        let surface =
                            crate::panels::particle_system_surface::color_popover_surface(
                                self.palette,
                                host.asset(),
                                &ui,
                            )?;
                        let trigger = self
                            .host
                            .layout_rect(&format!("particle_editor.field.{path}.trigger"))
                            .unwrap_or(UiRect::new(
                                (right.x - raf_ui::COLOR_PICKER_POPOVER_WIDTH + 8.0)
                                    .max(layout.window.x + 8.0),
                                right.y + 70.0,
                                1.0,
                                1.0,
                            ));
                        Some((surface, trigger))
                    });
                    if let Some((surface, trigger)) = popover {
                        let placement = raf_ui::overlays::place_overlay(
                            trigger,
                            [
                                raf_ui::COLOR_PICKER_POPOVER_WIDTH,
                                raf_ui::COLOR_PICKER_POPOVER_HEIGHT,
                            ],
                            UiRect::new(
                                layout.window.x,
                                layout.window.y,
                                layout.window.width,
                                layout.window.height,
                            ),
                            raf_ui::overlays::UiPlacement::BottomStart,
                            4.0,
                        );
                        append(
                            surface,
                            EditorRect::new(
                                placement.rect.x,
                                placement.rect.y,
                                placement.rect.width,
                                placement.rect.height,
                            ),
                        );
                    }
                }
            }
        }

        if layout.left_panel.is_some_and(|left| {
            self.project_type != ProjectType::Electronics
                || left.width > crate::editor_layout::ELECTRONICS_RAIL_WIDTH + 0.5
        }) {
            append(
                build_editor_splitter_surface(self.palette, EditorSplitterKind::LeftPanel),
                EditorRect::new(
                    layout.canvas.x - 4.0,
                    layout.workspace.y,
                    8.0,
                    layout.workspace.height,
                ),
            );
        }
        if layout.right_panel.is_some() {
            append(
                build_editor_splitter_surface(self.palette, EditorSplitterKind::RightPanel),
                EditorRect::new(
                    layout
                        .right_panel
                        .map_or(layout.window.width, |rect| rect.x)
                        - 4.0,
                    layout.workspace.y,
                    8.0,
                    layout.workspace.height,
                ),
            );
        }
        append(
            build_editor_splitter_surface(self.palette, EditorSplitterKind::BottomDock),
            EditorRect::new(
                layout.window.x,
                layout.bottom_dock.y - 4.0,
                layout.window.width,
                8.0,
            ),
        );

        let drag_preview = self.bottom_dock.drag().and_then(|drag| {
            self.bottom_dock
                .tab(&drag.source_group_id, &drag.source_tab_id)
                .map(|moving_tab| BottomTabDragPreview {
                    source_group_id: drag.source_group_id.clone(),
                    source_tab_id: drag.source_tab_id.clone(),
                    moving_tab: moving_tab.clone(),
                    target_group_id: drag.target_group_id.clone(),
                    insertion_index: drag.insertion_index,
                    split_before: drag.split_before,
                    pulse: ((self.last_sync_time_seconds * 2.0).sin() * 0.5 + 0.5) as f32,
                    transition: self.drag_motion.value(),
                    width: 96.0,
                })
        });
        let dock_groups = self.bottom_dock.groups().to_vec();
        let dock_group_rects = self.dock_group_rects(layout);
        let agent_scroll_offset = self.agent_scroll_projection_offset;
        let mut assets_panel_rect: Option<EditorRect> = None;
        for (group_id, group_rect) in &dock_group_rects {
            let Some(group) = dock_groups.iter().find(|group| group.id == *group_id) else {
                continue;
            };
            let tab_height = group_rect.height.min(34.0).max(1.0);
            append(
                crate::panels::editor_bottom_dock_surface::build_tab_strip_surface_sized(
                    self.palette,
                    group,
                    group_rect.height <= 34.0,
                    drag_preview.as_ref(),
                    self.console.error_count(),
                    group_rect.width,
                ),
                EditorRect::new(group_rect.x, group_rect.y, group_rect.width, tab_height),
            );
            if group_rect.height <= tab_height + 1.0 {
                continue;
            }
            let content_rect = EditorRect::new(
                group_rect.x,
                group_rect.y + tab_height,
                group_rect.width,
                (group_rect.height - tab_height).max(1.0),
            );
            let analysis_panel =
                electronics_model::ElectronicsAnalysisPanel::from_tab(&group.active_tab);
            if let Some(panel) = analysis_panel {
                self.note_electronics_tab(panel.tab_id());
            }
            // The panel swap slides a few pixels and settles through the shared
            // crossfade curve instead of hard cutting between tabs.
            let crossfade = self.electronics_tab_crossfade();
            let analysis_rect = EditorRect::new(
                content_rect.x,
                content_rect.y + (1.0 - crossfade) * 8.0,
                content_rect.width,
                content_rect.height,
            );
            match group.active_tab.as_str() {
                "animations" => append(
                    self.animations
                        .surface(self.palette, scene, selected, content_rect.width),
                    content_rect,
                ),
                "interfaces" => append(
                    crate::panels::interface_surface::build_interface_surface(
                        self.palette,
                        &self.interface,
                        [content_rect.width, content_rect.height],
                    ),
                    content_rect,
                ),
                "console" => append(
                    crate::panels::console_surface::build_console_table_surface(
                        self.palette,
                        &self.console,
                        project.map_or(self.agent_settings.command_console_enabled, |project| {
                            self.agent_settings.command_console_enabled
                                && project.settings.enable_console_commands
                        }),
                        &[],
                        None,
                    ),
                    content_rect,
                ),
                "project" => append(
                    build_project_surface(
                        self.palette,
                        &self.project_name,
                        "Main",
                        self.project_catalog.project_entries(),
                    ),
                    content_rect,
                ),
                "nodes" => append(
                    build_nodes_surface_with_host(
                        self.palette,
                        node_graph,
                        selected_graph_node,
                        self.nodes_zoom,
                        self.nodes_pan,
                        [content_rect.width, content_rect.height],
                        &self.nodes_host,
                        node_can_undo,
                        node_can_redo,
                        node_validation,
                        self.agent_panel.borrow_mut().language,
                    ),
                    content_rect,
                ),
                "agent" => {
                    self.agent_panel_rect = Some(content_rect);
                    append(
                        build_dock_agent_surface(
                            self.palette,
                            &self.agent_panel.borrow_mut(),
                            &self.agent_settings,
                            self.agent_readiness,
                            self.project_type,
                            [content_rect.width, content_rect.height],
                            agent_scroll_offset,
                            self.agent_motion.value(),
                        ),
                        content_rect,
                    )
                },
                electronics_model::ELECTRONICS_ANALYSIS_DRC_TAB => append(
                    build_electronics_analysis_surface(
                        self.palette,
                        electronics_model::ELECTRONICS_ANALYSIS_DRC_TAB,
                        &electronics_analysis_lines(
                            electronics,
                            electronics_model::ElectronicsAnalysisPanel::Drc,
                            self.agent_panel.borrow_mut().language,
                        ),
                        ElectronicsAnalysisMotion::new(
                            crossfade,
                            self.electronics_analysis_phase(),
                        ),
                    ),
                    analysis_rect,
                ),
                electronics_model::ELECTRONICS_ANALYSIS_SIMULATION_TAB => append(
                    build_electronics_analysis_surface(
                        self.palette,
                        electronics_model::ELECTRONICS_ANALYSIS_SIMULATION_TAB,
                        &electronics_analysis_lines(
                            electronics,
                            electronics_model::ElectronicsAnalysisPanel::Simulation,
                            self.agent_panel.borrow_mut().language,
                        ),
                        ElectronicsAnalysisMotion::new(
                            crossfade,
                            self.electronics_analysis_phase(),
                        ),
                    ),
                    analysis_rect,
                ),
                "assets" => {
                    let assets = asset_rows_with_builtins(self.project_catalog.assets());
                    let grid_viewport =
                        (content_rect.height - ASSET_TOOLBAR_HEIGHT - ASSET_SELECTION_BAR_HEIGHT)
                            .max(ASSET_CARD_MIN_VIEWPORT);
                    let grid_width = asset_grid_viewport_width(content_rect.width);
                    let visible_range = asset_visible_range_for_width(
                        &assets,
                        &self.assets_surface.query,
                        self.assets_surface.filter,
                        &self.assets_surface.script_extension,
                        self.assets_surface.sort,
                        self.assets_scroll_offset,
                        grid_viewport,
                        grid_width,
                        self.assets_surface.view,
                    );
                    let assets_root = self
                        .assets_project_root
                        .as_ref()
                        .map(|root| root.join("assets"));
                    let entries = raf_assets::authoring_catalog::project_assets_with_root(
                        assets_root.as_deref(),
                        &assets,
                        scene,
                    );
                    let visible = crate::panels::assets_surface::visible_asset_rows(
                        &assets,
                        &self.assets_surface.query,
                        self.assets_surface.filter,
                        &self.assets_surface.script_extension,
                        self.assets_surface.sort,
                    );
                    let visuals = visible
                        .iter()
                        .copied()
                        .skip(visible_range.0)
                        .take(visible_range.1.saturating_sub(visible_range.0))
                        .chain(self.assets_surface.selected_asset.as_ref().into_iter())
                        .filter_map(|row| {
                            entries.get(row.as_str()).map(|entry| (row.as_str(), entry))
                        })
                        .map(|(row, entry)| {
                            let preview =
                                self.asset_previews.request(entry, self.host.images_mut());
                            (
                                row.to_string(),
                                crate::panels::assets_surface::AssetVisual {
                                    entry: entry.clone(),
                                    preview,
                                    can_apply_texture: selected
                                        .iter()
                                        .filter_map(|id| scene.get(*id))
                                        .any(|node| {
                                            !node.locked
                                                && !node.is_folder
                                                && node.primitive
                                                    != raf_core::scene::Primitive::Empty
                                        }),
                                },
                            )
                        })
                        .collect::<std::collections::HashMap<_, _>>();
                    append(
                        build_assets_surface_with_width(
                            AssetsSurfaceParams {
                                palette: self.palette,
                                rows: &assets,
                                language: self.agent_panel.borrow_mut().language,
                                query: &self.assets_surface.query,
                                filter: self.assets_surface.filter,
                                script_extension: &self.assets_surface.script_extension,
                                sort: self.assets_surface.sort,
                                view: self.assets_surface.view,
                                selected: self.assets_surface.selected_asset.as_deref(),
                                highlight: self.assets_surface.highlight_asset.as_deref(),
                                status: self.assets_surface.status.as_ref(),
                                pending: self.project_catalog.is_pending(),
                                catalog_error: self.project_catalog.error(),
                                visible_range: Some(visible_range),
                                create_open: self.assets_surface.create_menu_open,
                                motion: self.assets_motion(),
                                visuals: Some(&visuals),
                            },
                            grid_width,
                        ),
                        content_rect,
                    );
                    assets_panel_rect = Some(content_rect);
                }
                "navigation" => append(
                    crate::panels::navigation_surface::build_navigation_surface(
                        self.palette,
                        &self.navigation_panel,
                        content_rect.width,
                        content_rect.height,
                        self.agent_panel.borrow().language,
                    ),
                    content_rect,
                ),
                "terrain" => append(
                    {
                        let view = crate::panels::terrain_surface::TerrainPanelView {
                            host: &self.terrain_panel,
                            tool: self.terrain_workspace.tool(),
                            thumbnails: self.terrain_workspace.thumbnails(),
                            region_points: self.terrain_workspace.region().points(),
                            measure: self.terrain_workspace.measure(),
                            sculpt: self.terrain_workspace.sculpt_settings(),
                            brush: self.terrain_workspace.brush().clone(),
                            language: self.agent_panel.borrow().language,
                        };
                        crate::panels::terrain_surface::build_terrain_surface(
                            self.palette,
                            &view,
                            content_rect.width,
                            content_rect.height,
                        )
                    },
                    content_rect,
                ),
                "project-settings" => {
                    if let Some(project) = project {
                        let terrain =
                            crate::project_settings_surface::ProjectSettingsTerrainState {
                                root_name: self.terrain_root.as_ref().map(|root| root.name.clone()),
                                asset_path: self
                                    .terrain_root
                                    .as_ref()
                                    .map(|root| root.asset.clone())
                                    .filter(|asset| !asset.is_empty()),
                                pending: self.terrain_remove_pending,
                                confirm_text: self.terrain_remove_confirm.clone(),
                            };
                        let cameras =
                            crate::project_settings_surface::project_camera_options(scene);
                        append(
                            crate::project_settings_surface::build_project_settings_surface(
                                self.palette,
                                project,
                                self.agent_settings.command_console_enabled,
                                &terrain,
                                &cameras,
                            ),
                            content_rect,
                        );
                    }
                }
                _ => append(
                    UiSurface::new(
                        "editor.bottom.empty",
                        self.palette,
                        UiNode::new("editor.bottom.empty.root", UiNodeKind::Root)
                            .with_layout(UiLayout::fill(UiFlow::None))
                            .with_style(UiStyle::transparent()),
                    ),
                    content_rect,
                ),
            }
        }

        for pair in dock_group_rects.windows(2) {
            let (left_id, left_rect) = &pair[0];
            let (right_id, _) = &pair[1];
            let splitter_x = left_rect.x + left_rect.width - 4.0;
            append(
                build_dock_splitter_surface(self.palette, left_id, right_id),
                EditorRect::new(
                    splitter_x,
                    layout.bottom_dock.y,
                    8.0,
                    layout.bottom_dock.height,
                ),
            );
        }

        if let Some(drag) = self.bottom_dock.drag() {
            if let Some(group_rect) = dock_group_rects
                .iter()
                .find(|(id, _)| id == &drag.target_group_id)
                .map(|(_, rect)| *rect)
            {
                if let Some(split_before) = drag.split_before {
                    append(
                        build_drop_preview_surface(
                            self.palette,
                            ((self.last_sync_time_seconds * 2.0).sin() * 0.5 + 0.5) as f32,
                            split_before,
                            self.drag_motion.value(),
                        ),
                        EditorRect::new(
                            if split_before {
                                group_rect.x
                            } else {
                                group_rect.x + group_rect.width * 0.5
                            },
                            group_rect.y,
                            group_rect.width * 0.5,
                            group_rect.height,
                        ),
                    );
                }
            }
        }

        if self.project_type != ProjectType::Electronics
            || self.agent_settings.electronics_show_status
        {
            append(
                build_status_surface_with_clock(
                    self.palette,
                    &status_items(self, selected, scene, electronics),
                    (self.project_type == ProjectType::Game).then(||
                        crate::panels::editor_bottom_dock_surface::build_clock_chip_surface(
                            self.palette,
                            scene.environment(),
                        )
                        .root
                    ),
                ),
                layout.status_bar,
            );
        }

        if let Some(context) = self.bottom_dock.context_menu().cloned() {
            let menu_width = 244.0;
            let menu_height = 126.0;
            append(
                build_tab_context_menu_surface(
                    self.palette,
                    &context.group_id,
                    &context.tab_id,
                    self.bottom_dock.can_split(),
                ),
                EditorRect::new(
                    context.position[0].clamp(0.0, (layout.window.width - menu_width).max(0.0)),
                    context.position[1].clamp(0.0, (layout.window.height - menu_height).max(0.0)),
                    menu_width,
                    menu_height,
                ),
            );
        }

        if let Some(menu) = self.nodes_host.context_menu() {
            if let Some(surface) = build_nodes_context_menu_surface(
                self.palette,
                node_graph,
                menu.node_id,
                self.agent_panel.borrow_mut().language,
            ) {
                // Window-level overlay: clamped against the window and nudged
                // by the entrance tween so the menu settles into place.
                let entrance = (1.0 - self.nodes_host.menu_motion()) * 6.0;
                append(
                    surface,
                    EditorRect::new(
                        menu.position[0].clamp(
                            0.0,
                            (layout.window.width - NODES_CONTEXT_MENU_WIDTH).max(0.0),
                        ),
                        menu.position[1].clamp(
                            0.0,
                            (layout.window.height - NODES_CONTEXT_MENU_HEIGHT).max(0.0),
                        ) - entrance,
                        NODES_CONTEXT_MENU_WIDTH,
                        NODES_CONTEXT_MENU_HEIGHT,
                    ),
                );
            }
        }

        // Assets menus, popovers and modals are window-level so the dock panel
        // never clips them. Anchors are clamped to the window and nudged by the
        // shared entrance tween.
        if let Some(panel) = assets_panel_rect {
            let window = layout.window;
            let slide = (1.0 - self.assets_menu_motion.value()) * 6.0;
            // The toolbar lives to the right of the category sidebar, so the
            // anchor starts after it instead of at the panel edge.
            let sidebar_width = crate::panels::assets_surface::ASSET_SIDEBAR_WIDTH;
            let toolbar_x =
                panel.x + sidebar_width + crate::panels::assets_surface::ASSET_TOOLBAR_PADDING_X;
            // The create menu belongs to its trigger, not to the panel edge.
            // Mirror the toolbar's compact breakpoint so the anchor follows the
            // button whether it shows an icon only or an icon plus label.
            let toolbar_compact =
                crate::panels::assets_surface::asset_grid_viewport_width(panel.width)
                    < crate::panels::assets_surface::ASSET_TOOLBAR_COMPACT_BREAKPOINT;
            let import_width = if toolbar_compact {
                crate::panels::assets_surface::ASSET_TOOLBAR_ICON_BUTTON_SIZE
            } else {
                crate::panels::assets_surface::ASSET_TOOLBAR_IMPORT_WIDTH
            };
            let create_anchor = [
                toolbar_x + import_width + crate::panels::assets_surface::ASSET_TOOLBAR_GAP,
                panel.y + ASSET_TOOLBAR_HEIGHT,
            ];
            let project_root = self.assets_project_root.as_deref();
            let modal = self
                .assets_surface
                .open_asset
                .as_ref()
                .map(|row| {
                    (
                        build_assets_open_modal_surface(
                            self.palette,
                            row,
                            &asset_absolute_path(project_root, row),
                        ),
                        ASSETS_OPEN_MODAL_HEIGHT,
                    )
                })
                .or_else(|| {
                    self.assets_surface.rename_asset.as_ref().map(|row| {
                        (
                            build_assets_rename_modal_surface(self.palette, row),
                            ASSETS_RENAME_MODAL_HEIGHT,
                        )
                    })
                })
                .or_else(|| {
                    self.assets_surface.delete_asset.as_ref().map(|row| {
                        (
                            build_assets_delete_modal_surface(self.palette, row),
                            ASSETS_DELETE_MODAL_HEIGHT,
                        )
                    })
                });
            let import_modal = self.assets_import.as_ref().map(|state| {
                let modal_state = AssetsImportModalState {
                    file_name: state.file_name.as_deref(),
                    source_path: state.path.as_ref().and_then(|path| path.to_str()),
                    file_size: state.file_size,
                    options: state.options.clone(),
                    phase: state.phase,
                    preview: None,
                    error: state.error.as_deref(),
                };
                let height =
                    crate::panels::assets_surface::assets_import_modal_height(&modal_state);
                (
                    build_assets_import_modal_surface(self.palette, &modal_state),
                    ASSETS_IMPORT_MODAL_WIDTH,
                    height,
                )
            });
            if let Some((surface, width, height)) = import_modal {
                append(
                    build_assets_import_backdrop_surface(self.palette),
                    EditorRect::new(window.x, window.y, window.width, window.height),
                );
                append(surface, centered_overlay_rect(window, [width, height]));
            } else if let Some((surface, height)) = modal {
                append(
                    build_assets_backdrop_surface(self.palette),
                    EditorRect::new(window.x, window.y, window.width, window.height),
                );
                append(
                    surface,
                    centered_overlay_rect(window, [ASSETS_MODAL_WIDTH, height]),
                );
            } else if let Some(context) = self.assets_surface.context_menu.as_ref() {
                let height = if context.builtin {
                    ASSETS_CONTEXT_MENU_BUILTIN_HEIGHT
                } else {
                    ASSETS_CONTEXT_MENU_HEIGHT
                };
                append(
                    build_assets_context_menu_surface(
                        self.palette,
                        &context.row,
                        context.builtin,
                        &asset_absolute_path(project_root, &context.row),
                    ),
                    assets_overlay_rect(
                        window,
                        context.position,
                        [ASSETS_MENU_WIDTH, height],
                        slide,
                    ),
                );
            } else if self.assets_surface.create_menu_open {
                append(
                    build_assets_create_menu_surface(self.palette),
                    assets_overlay_rect(
                        window,
                        create_anchor,
                        [ASSETS_MENU_WIDTH, ASSETS_CREATE_MENU_HEIGHT],
                        slide,
                    ),
                );
            } else if self.assets_surface.script_menu_open {
                append(
                    build_assets_script_popover_surface(
                        self.palette,
                        &self.assets_surface.script_name,
                    ),
                    assets_overlay_rect(
                        window,
                        create_anchor,
                        [ASSETS_POPOVER_WIDTH, ASSETS_SCRIPT_POPOVER_HEIGHT],
                        slide,
                    ),
                );
            } else if self.assets_surface.particle_menu_open {
                append(
                    build_assets_particle_popover_surface(
                        self.palette,
                        &self.assets_surface.particle_name,
                    ),
                    assets_overlay_rect(
                        window,
                        create_anchor,
                        [ASSETS_POPOVER_WIDTH, ASSETS_PARTICLE_POPOVER_HEIGHT],
                        slide,
                    ),
                );
            } else if self.assets_surface.billboard_menu_open {
                let texture_label = self
                    .assets_surface
                    .selected_asset
                    .as_deref()
                    .filter(|row| {
                        let lower = row.to_ascii_lowercase();
                        lower.ends_with(".png")
                            || lower.ends_with(".jpg")
                            || lower.ends_with(".jpeg")
                            || lower.ends_with(".bmp")
                            || lower.ends_with(".tga")
                            || lower.ends_with(".webp")
                    })
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        raf_core::i18n::t(
                            "app.billboard_texture_starter",
                            self.agent_panel.borrow().language,
                        )
                        .to_string()
                    });
                append(
                    build_assets_billboard_popover_surface(
                        self.palette,
                        &self.assets_surface.billboard_name,
                        &texture_label,
                    ),
                    assets_overlay_rect(
                        window,
                        create_anchor,
                        [ASSETS_POPOVER_WIDTH, ASSETS_BILLBOARD_POPOVER_HEIGHT],
                        slide,
                    ),
                );
            } else if self.assets_surface.file_menu_open {
                append(
                    build_assets_file_popover_surface(self.palette, &self.assets_surface.file_name),
                    assets_overlay_rect(
                        window,
                        create_anchor,
                        [ASSETS_POPOVER_WIDTH, ASSETS_FILE_POPOVER_HEIGHT],
                        slide,
                    ),
                );
            } else if self.assets_surface.primitive_menu_open {
                append(
                    build_assets_primitive_popover_surface(self.palette),
                    assets_overlay_rect(
                        window,
                        create_anchor,
                        [ASSETS_POPOVER_WIDTH, ASSETS_PRIMITIVE_POPOVER_HEIGHT],
                        slide,
                    ),
                );
            }
        }

        if let Some(popup) = self.nodes_host.palette_popup() {
            if let Some(surface) = build_nodes_palette_popup_surface(
                self.palette,
                &self.nodes_host,
                self.agent_panel.borrow_mut().language,
            ) {
                let entrance = (1.0 - self.nodes_host.menu_motion()) * 6.0;
                append(
                    surface,
                    EditorRect::new(
                        popup.position[0].clamp(
                            0.0,
                            (layout.window.width - NODES_PALETTE_POPUP_WIDTH).max(0.0),
                        ),
                        popup.position[1].clamp(
                            0.0,
                            (layout.window.height - NODES_PALETTE_POPUP_HEIGHT).max(0.0),
                        ) - entrance,
                        NODES_PALETTE_POPUP_WIDTH,
                        NODES_PALETTE_POPUP_HEIGHT,
                    ),
                );
            }
        }

        if let Some(notice) = &self.authoring_notice {
            let notice = UiNode::new("authoring.notice", UiNodeKind::Button)
                .with_text_value(notice.clone())
                .with_icon(raf_ui::UiIcon::new(UiIconId::Close))
                .with_style(self.palette.panel_style())
                .focusable()
                .with_layout(UiLayout::fill(UiFlow::Row))
                .with_event(raf_ui::UiEventBinding::command(
                    raf_ui::UiEventKind::Click,
                    "authoring.notice.dismiss",
                ));
            append(
                UiSurface::new("authoring.notice", self.palette, notice),
                EditorRect::new(
                    layout.canvas.x + 12.0,
                    layout.canvas.y + 48.0,
                    (layout.canvas.width - 24.0).clamp(120.0, 520.0),
                    52.0,
                ),
            );
        }
        let mut notice_offset = 8.0;
        if let Some(notice) = &self.agent_build_notice {
            if self.project_type == ProjectType::Game {
                let tokens = self.palette.tokens();
                let message = UiNode::new("agent.build-notice.message", UiNodeKind::Label)
                    .with_text_value(notice.clone())
                    .with_tooltip_value(notice.clone())
                    .with_text_style(UiTextStyle {
                        size_px: 12.0,
                        line_height_px: 18.0,
                        ..UiTextStyle::body(tokens.text)
                    })
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout {
                        grow: 1.0,
                        min_size: [160.0, 24.0],
                        ..UiLayout::fixed(0.0, 24.0)
                    });
                let configure = UiNode::new("agent.build-notice.configure", UiNodeKind::Button)
                    .with_text_key("app.hub_configure_ai")
                    .with_text_style(UiTextStyle::button(tokens.text))
                    .with_layout(UiLayout::fixed(120.0, 26.0))
                    .with_style(
                        UiStyle::transparent()
                            .with_fill(tokens.surface_raised)
                            .with_border(tokens.accent, 1.0)
                            .with_radius(4.0),
                    )
                    .focusable()
                    .with_accessibility_label_key("app.hub_configure_ai")
                    .with_event(raf_ui::UiEventBinding::command(
                        raf_ui::UiEventKind::Click,
                        "agent.build.configure",
                    ));
                let continue_without = UiNode::new("agent.build-notice.continue", UiNodeKind::Button)
                    .with_text_key("app.hub_continue_without_agent")
                    .with_text_style(UiTextStyle::button(tokens.text_muted))
                    .with_layout(UiLayout::fixed(150.0, 26.0))
                    .with_style(
                        UiStyle::transparent()
                            .with_fill(tokens.surface_alt)
                            .with_border(tokens.border, 1.0)
                            .with_radius(4.0),
                    )
                    .focusable()
                    .with_accessibility_label_key("app.hub_continue_without_agent")
                    .with_event(raf_ui::UiEventBinding::command(
                        raf_ui::UiEventKind::Click,
                        "agent.build.continue",
                    ));
                let notice = UiNode::new("agent.build-notice", UiNodeKind::Panel)
                    .with_class("agent-build-notice")
                    .with_layout(UiLayout {
                        flow: UiFlow::Row,
                        align_items: raf_ui::UiAlign::Center,
                        gap: 8.0,
                        padding: raf_ui::UiSpacing::xy(12.0, 6.0),
                        ..UiLayout::fixed(0.0, 46.0).with_width_mode(
                            raf_render::api_graphic_basic::ui_surface::UiSizeMode::Fill,
                        )
                    })
                    .with_style(
                        UiStyle::transparent()
                            .with_fill(tokens.surface_alt)
                            .with_border(tokens.warning, 1.0)
                            .with_radius(6.0),
                    )
                    .with_accessibility_role(raf_ui::UiAccessibilityRole::Status)
                    .with_accessibility_label_key("app.hub_agent_build_notice_title")
                    .with_child(
                        UiNode::new("agent.build-notice.title", UiNodeKind::Label)
                            .with_text_key("app.hub_agent_build_notice_title")
                            .with_text_style(UiTextStyle::body(tokens.warning))
                            .with_text_overflow(UiTextOverflow::Ellipsis)
                            .with_layout(UiLayout::fixed(170.0, 24.0)),
                    )
                    .with_child(message)
                    .with_child(configure)
                    .with_child(continue_without);
                append(
                    UiSurface::new("agent.build-notice", self.palette, notice),
                    EditorRect::new(
                        layout.canvas.x + 12.0,
                        layout.canvas.y + notice_offset,
                        (layout.canvas.width - 24.0).clamp(320.0, 900.0),
                        46.0,
                    ),
                );
                notice_offset += 52.0;
            }
        }
        if let Some(notice) = &self.runtime_notice {
            if self.project_type == ProjectType::Game {
                append(
                    crate::panels::runtime_notice_surface::build_runtime_notice_surface(
                        self.palette,
                        notice,
                        self.agent_panel.borrow().language,
                    ),
                    EditorRect::new(
                        layout.canvas.x + 12.0,
                        layout.canvas.y + notice_offset,
                        (layout.canvas.width - 24.0).clamp(320.0, 760.0),
                        crate::panels::runtime_notice_surface::RUNTIME_NOTICE_HEIGHT,
                    ),
                );
            }
        }
        if self.project_type == ProjectType::Electronics {
            if let (Some(menu), Some(editor)) = (
                self.electronics_workspace
                    .pcb_menu
                    .as_deref()
                    .filter(|menu| *menu != "rules"),
                electronics.filter(|e| e.active_surface() == raf_electronics::CadSurfaceKind::Pcb),
            ) {
                let mut popup = crate::panels::pcb_tool_options_surface::build_pcb_options_menu(
                    self.palette,
                    menu,
                    self.agent_settings.language,
                    editor.pcb_route_layer(),
                    editor.pcb_route_width(),
                    editor.grid_step(),
                    editor.camera().zoom * 25.4 / 96.0 * 100.0,
                );
                let mut rect =
                    crate::panels::pcb_tool_options_surface::pcb_menu_anchor(layout.canvas, menu);
                rect.height = popup.root.children.len() as f32 * 30.0 + 8.0;
                if let Some(anchor) = self
                    .host
                    .layout_rect(&format!("electronics.pcb.options.{menu}"))
                {
                    rect.x = anchor.x;
                    rect.y = anchor.y + anchor.height + 3.0;
                    rect.width = anchor.width.max(140.0);
                }
                let backdrop = UiNode::new("electronics.pcb.menu.backdrop", UiNodeKind::Panel)
                    .with_layout(UiLayout::fill(UiFlow::None))
                    .with_style(UiStyle::transparent())
                    .with_event(raf_ui::UiEventBinding::command(
                        raf_ui::UiEventKind::Click,
                        "electronics.pcb.menu.close",
                    ));
                append(
                    UiSurface::new("electronics.pcb.menu.backdrop", self.palette, backdrop),
                    layout.window,
                );
                popup.root.layout = UiLayout {
                    flow: UiFlow::Column,
                    padding: raf_ui::UiSpacing::same(4.0),
                    ..UiLayout::fill(UiFlow::Column)
                };
                append(popup, rect);
            }
        }
        if self.console.filters_open {
            if let Some((_, rect)) = dock_group_rects.iter().find(|(id, _)| {
                dock_groups
                    .iter()
                    .any(|g| &g.id == id && g.active_tab == "console")
            }) {
                let backdrop = UiNode::new("console.filters.backdrop", UiNodeKind::Panel)
                    .with_layout(UiLayout::fill(UiFlow::None))
                    .with_style(UiStyle::transparent())
                    .with_event(raf_ui::UiEventBinding::command(
                        raf_ui::UiEventKind::Click,
                        "console.filters.close",
                    ));
                append(
                    UiSurface::new("console.filters.backdrop", self.palette, backdrop),
                    layout.window,
                );
                append(
                    crate::panels::console_surface::build_console_filters_surface(
                        self.palette,
                        &self.console,
                        self.agent_settings.command_console_enabled,
                    ),
                    EditorRect::new(
                        (rect.x + rect.width - 268.0).max(rect.x),
                        (rect.y - 438.0).max(layout.workspace.y),
                        260.0,
                        430.0,
                    ),
                );
            }
        }
        if self.hierarchy_active_tab == "world" && self.world_system.uses_lighting_panel() {
            if let Some(path) = self.lighting_color_editor.clone() {
                if let Some(trigger) = self
                    .host
                    .layout_rect(&format!("lighting.field.{path}.trigger"))
                {
                    let backdrop = UiNode::new("lighting.color.backdrop", UiNodeKind::Panel)
                        .with_layout(UiLayout::fill(UiFlow::None))
                        .with_style(UiStyle::transparent())
                        .with_event(raf_ui::UiEventBinding::command(
                            raf_ui::UiEventKind::Click,
                            "lighting.color.close",
                        ));
                    append(
                        UiSurface::new("lighting.color.backdrop", self.palette, backdrop),
                        layout.window,
                    );
                    let placement = raf_ui::overlays::place_overlay(
                        trigger,
                        [
                            raf_ui::COLOR_PICKER_POPOVER_WIDTH,
                            raf_ui::COLOR_PICKER_POPOVER_HEIGHT,
                        ],
                        UiRect::new(
                            layout.window.x,
                            layout.window.y,
                            layout.window.width,
                            layout.window.height,
                        ),
                        raf_ui::overlays::UiPlacement::BottomStart,
                        2.0,
                    );
                    if let Some(surface) = crate::panels::lighting_surface::color_popover_surface(
                        self.palette,
                        scene.environment(),
                        &path,
                        &self.lighting_recent_colors,
                        self.lighting_eyedropper.as_deref(),
                    ) {
                        append(
                            surface,
                            EditorRect::new(
                                placement.rect.x,
                                placement.rect.y,
                                placement.rect.width,
                                placement.rect.height,
                            ),
                        );
                    }
                }
            }
        }
        if self.project_type == ProjectType::Game
            && self.interface.workspace.active()
            && self.interface.workspace.insert_open
        {
            let trigger = self
                .host
                .layout_rect("ui.designer.insert")
                .unwrap_or(UiRect::new(
                    layout.canvas.x + 8.0,
                    layout.canvas.y + 8.0,
                    30.0,
                    30.0,
                ));
            let placement = raf_ui::overlays::place_overlay(
                trigger,
                crate::panels::interface_surface::INSERT_MENU_SIZE,
                UiRect::new(
                    layout.window.x,
                    layout.window.y,
                    layout.window.width,
                    layout.window.height,
                ),
                raf_ui::overlays::UiPlacement::BottomStart,
                4.0,
            )
            .rect;
            append(
                crate::panels::interface_surface::build_interface_insert_menu(self.palette),
                EditorRect::new(placement.x, placement.y, placement.width, placement.height),
            );
        }
        if !self.interface.workspace.active() && self.project_type == ProjectType::Game {
            if let Some(panel) = self.starter.as_ref().filter(|p| p.session == self.active_session_id()) {
                let (surface, rect) = panel.surface(self.palette, layout.canvas);
                append(surface, rect);
            }
        }
        if self.inspector_add_component_open && self.project_type == ProjectType::Game {
            let language = self.agent_panel.borrow().language;
            let selected_node = selected.first().copied().and_then(|id| scene.get(id));
            let particle_assets = self
                .project_catalog
                .assets()
                .iter()
                .filter(|row| row.to_ascii_lowercase().ends_with(".rafparticle"))
                .cloned()
                .collect::<Vec<_>>();
            let billboard_assets = self
                .project_catalog
                .assets()
                .iter()
                .filter(|row| raf_assets::billboard_asset::is_billboard_document_reference(row))
                .cloned()
                .collect::<Vec<_>>();
            let audio_assets = self
                .project_catalog
                .assets()
                .iter()
                .filter(|row| {
                    let lower = row.to_ascii_lowercase();
                    lower.ends_with(".wav")
                        || lower.ends_with(".mp3")
                        || lower.ends_with(".ogg")
                        || lower.ends_with(".flac")
                })
                .cloned()
                .collect::<Vec<_>>();
            append(
                crate::panels::add_component_surface::build_add_component_backdrop_surface(
                    self.palette,
                ),
                layout.window,
            );
            let width = 430.0_f32.min((layout.window.width - 24.0).max(300.0));
            let extra_rows = particle_assets
                .len()
                .min(8)
                .saturating_add(billboard_assets.len().min(8))
                .saturating_add(audio_assets.len().min(6))
                .saturating_sub(2);
            let height = (430.0 + extra_rows as f32 * 32.0)
                .clamp(400.0, 620.0)
                .min((layout.window.height - 24.0).max(300.0));
            append(
                crate::panels::add_component_surface::build_add_component_modal_surface(
                    self.palette,
                    selected_node.map(|node| node.name.as_str()),
                    &particle_assets,
                    &billboard_assets,
                    &audio_assets,
                    &self.inspector_particle_query,
                    language,
                ),
                EditorRect::new(
                    layout.window.x + (layout.window.width - width) * 0.5,
                    layout.window.y + (layout.window.height - height) * 0.5,
                    width,
                    height,
                ),
            );
        }
        if self.project_type == ProjectType::Game && self.inline_palette.is_open() {
            let language = self.agent_panel.borrow().language;
            let selected_name = selected
                .first()
                .and_then(|id| scene.get(*id))
                .map(|node| node.name.as_str());
            let selected_locked = selected
                .iter()
                .filter_map(|id| scene.get(*id))
                .any(|node| node.locked);
            let assets = self.project_catalog.assets();
            let inline_params =
                crate::native_workbench::inline_palette::InlinePaletteSurfaceParams {
                    palette: self.palette,
                    state: &self.inline_palette,
                    window: layout.window,
                    selected_name,
                    selected_count: selected.len(),
                    selected_locked,
                    can_paste,
                    assets,
                    language,
                };
            let placed = crate::native_workbench::inline_palette::place_inline_palette(
                layout.window,
                self.inline_palette.anchor(),
                &self.inline_palette,
                assets,
                language,
                !selected.is_empty(),
            );
            let inline_surface =
                crate::native_workbench::inline_palette::build_inline_palette_surface(
                    &inline_params,
                );
            append(inline_surface, placed.rect);
        }
        if self.ui_performance.open {
            let selected_rect = self
                .ui_performance
                .selected
                .and_then(|index| self.ui_performance.snapshot.regions.get(index))
                .and_then(|region| self.host.layout_rect(&region.id));
            append(
                crate::panels::ui_performance_surface::build_ui_performance_surface(
                    self.palette,
                    &self.ui_performance.snapshot,
                    self.ui_performance.selected,
                    [layout.window.width, layout.window.height],
                    selected_rect,
                ),
                layout.window,
            );
        }
        // Assets overlays share the workbench surface with the panels, so their
        // wrappers need explicit layers above cards and the selection bar. The
        // host-level compass/search layers are suppressed while a modal is open.
        for root in &mut roots {
            let id = root.id.as_str();
            let layer = if self.project_type == ProjectType::Electronics
                && id.starts_with("editor.application-menu.")
            {
                Some(900)
            } else if id == "electronics.context-menu.host" {
                Some(850)
            } else if id == "electronics.component_creator.backdrop.host"
                || id == "electronics.delete.backdrop.host"
                || id.starts_with("editor.assets.import-backdrop.host")
                || id.starts_with("editor.assets.backdrop.host")
                || id.starts_with("editor.add-component.backdrop.host")
            {
                Some(ASSETS_BACKDROP_LAYER_Z)
            } else if id == "electronics.component_creator.host"
                || id == "electronics.delete.modal.host"
                || id.starts_with("editor.assets.import-modal.host")
                || id.starts_with("editor.assets.open-modal.host")
                || id.starts_with("editor.assets.rename-modal.host")
                || id.starts_with("editor.assets.delete-modal.host")
                || id.starts_with("editor.add-component.modal.host")
            {
                Some(ASSETS_MODAL_LAYER_Z)
            } else if id.starts_with("editor.assets.")
                && (id.contains("menu") || id.contains("popover"))
            {
                Some(ASSETS_MENU_LAYER_Z)
            } else if id == "studio.host" {
                Some(700)
            } else if id.starts_with("editor.inline.palette.host") {
                Some(850)
            } else if id.starts_with("editor.particle.color-popover.host") {
                Some(855)
            } else {
                None
            };
            if let Some(layer) = layer {
                root.layout.z_index = layer;
            }
        }
        let root = UiNode::new("editor.native.workbench.root", UiNodeKind::Root)
            .with_layout(UiLayout::fill(UiFlow::None))
            .with_style(UiStyle::transparent());
        let root = roots
            .into_iter()
            .fold(root, |root, child| root.with_child(child));
        UiSurface {
            id: "editor.native.workbench".to_string(),
            palette: self.palette,
            theme: raf_ui::UiTheme::raf_ui(),
            root,
            style_sheet: UiStyleSheet { rules },
            retained_tooltips: self.project_type == ProjectType::Electronics
                || self.terrain_sculpt_active()
                || self.inline_palette.is_open(),
        }
    }
}

/// Builds the retained analysis lines for one dock panel, including the
/// workbench-level notices (stale synchronization and surface errors) so a
/// failure is never presented as if it were a design result.
fn electronics_analysis_lines(
    editor: Option<&NativeElectronicsEditor>,
    panel: electronics_model::ElectronicsAnalysisPanel,
    language: raf_core::config::Language,
) -> Vec<crate::panels::electronics_surface::ElectronicsAnalysisLine> {
    let Some(editor) = editor else {
        return vec![
            crate::panels::electronics_surface::ElectronicsAnalysisLine::normal(raf_core::i18n::t(
                "electronics.analysis.unavailable",
                language,
            )),
        ];
    };
    let mut lines = electronics_model::analysis_lines(editor, panel, language);
    let mut notices = electronics_model::notice_lines(editor, language);
    if panel == electronics_model::ElectronicsAnalysisPanel::Drc
        && editor.fabrication_status().is_some()
    {
        notices.extend(lines);
        notices
    } else {
        lines.extend(notices);
        lines
    }
}

/// Centers a dialog in the window while keeping it fully on screen. On a
/// window shorter than the dialog the top edge wins, so the title and close
/// button stay reachable.
fn centered_overlay_rect(window: EditorRect, size: [f32; 2]) -> EditorRect {
    let max_x = (window.x + window.width - size[0]).max(window.x);
    let max_y = (window.y + window.height - size[1]).max(window.y);
    EditorRect::new(
        (window.x + (window.width - size[0]) * 0.5).clamp(window.x, max_x),
        (window.y + (window.height - size[1]) * 0.5).clamp(window.y, max_y),
        size[0],
        size[1],
    )
}

/// Clamps an Assets overlay to the window so a menu, popover or modal is
/// always fully reachable even when the panel sits against a window edge.
fn assets_overlay_rect(
    window: EditorRect,
    anchor: [f32; 2],
    size: [f32; 2],
    slide: f32,
) -> EditorRect {
    EditorRect::new(
        anchor[0].clamp(window.x, (window.x + window.width - size[0]).max(window.x)),
        (anchor[1] + slide).clamp(window.y, (window.y + window.height - size[1]).max(window.y)),
        size[0],
        size[1],
    )
}

/// Keeps a floating menu fully inside the window.
/// A context menu is opened at the raw pointer position, so a right-click near
/// the right or bottom edge would otherwise place most of the menu offscreen
/// with no way to reach the last items. The menu flips to the other side of the
/// pointer when it does not fit, matching the contract in
/// `docs/EDITOR_RAFUI.md`.
fn clamp_rect_to_window(rect: EditorRect, window: EditorRect) -> EditorRect {
    let max_x = (window.x + window.width - rect.width).max(window.x);
    let max_y = (window.y + window.height - rect.height).max(window.y);
    EditorRect::new(
        rect.x.clamp(window.x, max_x),
        rect.y.clamp(window.y, max_y),
        rect.width,
        rect.height,
    )
}

fn status_items(
    workbench: &NativeGameWorkbench,
    selected: &[SceneNodeId],
    scene: &SceneGraph,
    electronics: Option<&NativeElectronicsEditor>,
) -> Vec<String> {
    if workbench.project_type == ProjectType::Electronics {
        let language = workbench.agent_panel.borrow_mut().language;
        let translate = |key: &str| raf_core::i18n::t(key, language);
        let (components, connections, nets) = electronics
            .map(|editor| {
                electronics_model::ElectronicsWorkbenchData::from_editor(Some(editor)).counts
            })
            .unwrap_or_default();
        let surface = electronics
            .map(NativeElectronicsEditor::active_surface)
            .map(|surface| match surface {
                raf_electronics::CadSurfaceKind::Schematic => {
                    translate("app.electronics_schematic_tab")
                }
                raf_electronics::CadSurfaceKind::Pcb => translate("app.electronics_pcb_tab"),
            })
            .unwrap_or_else(|| translate("app.electronics_schematic_tab"));
        let selected_kind = electronics
            .and_then(NativeElectronicsEditor::selection)
            .map(|selection| {
                format!(
                    "{}: {}",
                    translate("app.electronics_selection"),
                    translate(electronics_selection_key(selection.kind))
                )
            })
            .unwrap_or_else(|| translate("app.electronics_no_selection"));
        let grid_step = electronics
            .map(NativeElectronicsEditor::grid_step)
            .unwrap_or(workbench.agent_settings.electronics_grid_step_mm);
        // Divergence and unresolved failures stay visible in the status bar so
        // they are not only discoverable by opening the analysis dock.
        let notices = electronics
            .map(|editor| {
                let first = editor
                    .surface_errors()
                    .last()
                    .cloned()
                    .or_else(|| {
                        editor
                            .sync_is_stale()
                            .then(|| translate("electronics.sync.pcb_stale"))
                    })
                    .or_else(|| editor.fabrication_status().map(str::to_string));
                first.unwrap_or_default()
            })
            .unwrap_or_default();
        vec![
            workbench.project_name.clone(),
            surface,
            selected_kind,
            format!("{}: {components}", translate("app.schematic_components")),
            format!(
                "{}: {connections}",
                translate("app.electronics_connections")
            ),
            format!("{}: {nets}", translate("app.schematic_nets")),
            format!(
                "{}: {:.2} mm",
                translate("app.electronics_grid_status"),
                grid_step
            ),
            if electronics.is_some_and(NativeElectronicsEditor::is_dirty) {
                translate("app.electronics_modified")
            } else {
                translate("app.electronics_saved")
            },
            notices.chars().take(160).collect(),
        ]
    } else {
        vec![
            workbench.project_name.clone(),
            format!("Selected: {}", selected.len()),
            format!("Actors: {}", scene.iter().count()),
            "Snap: On".to_string(),
            if workbench.agent_settings.show_fps_counter {
                workbench.performance_status_text()
            } else {
                "FPS: hidden".to_string()
            },
        ]
    }
}

fn electronics_selection_key(
    kind: crate::electronics_controller::ElectronicsSelectionKind,
) -> &'static str {
    match kind {
        crate::electronics_controller::ElectronicsSelectionKind::Component => {
            "app.electronics_component"
        }
        crate::electronics_controller::ElectronicsSelectionKind::Pin => "app.electronics_pin",
        crate::electronics_controller::ElectronicsSelectionKind::Wire => "app.electronics_wire",
        crate::electronics_controller::ElectronicsSelectionKind::Trace => "app.electronics_trace",
        crate::electronics_controller::ElectronicsSelectionKind::Other => "app.electronics_other",
    }
}
