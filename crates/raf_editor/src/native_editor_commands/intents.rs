use super::*;

mod command_assets;
mod command_editor_actions;
mod command_hierarchy;
mod command_inspector_controls;
mod command_inspector_properties;
mod command_intent;
mod command_nodes;
mod inline_audio;
mod inline_face_image;

pub(crate) fn apply_workbench_intents(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    intents: Vec<NativeWorkbenchIntent>,
) -> (Vec<CommandOutput>, bool) {
    let mut console_outputs = Vec::new();
    let mut saved_document = false;
    for intent in intents {
        let mesh_locked = runtime.game_viewport().edit_mode
            == crate::panels::viewport_controller::NativeViewportEditMode::Mesh;
        match intent {
            NativeWorkbenchIntent::Window(_) => {
                // The native application executes window commands after the
                // workbench releases its retained-input borrow.
            }
            NativeWorkbenchIntent::OpenSettings { .. } => {
                // Settings is a top-level RafUI overlay handled by the native
                // application, not a workbench domain command.
            }
            NativeWorkbenchIntent::ReturnToHub { .. } => {
                // The native application handles this transition after the
                // current input frame releases its runtime borrow.
            }
            NativeWorkbenchIntent::ProjectSettingToggle { .. } => {
                // Project settings are persisted by the native application
                // after the workbench releases its project borrow.
            }
            NativeWorkbenchIntent::ProjectSettingRange { .. } => {
                // Same ownership boundary as toggles: numeric project settings
                // are applied and saved by the native application.
            }
            NativeWorkbenchIntent::ProjectSettingText { .. } => {
                // Text project settings are persisted by the native
                // application after the workbench input boundary.
            }
            NativeWorkbenchIntent::ProjectSettingCommand(_) => {
                // Project setting commands are persisted by the native
                // application after the workbench input boundary.
            }
            NativeWorkbenchIntent::AgentSettingsChanged(_) => {
                // Agent settings are copied to the global settings store by
                // the native application after the workbench input boundary.
            }
            NativeWorkbenchIntent::PilotPaceChanged(_) => {
                // Pilot pacing is copied to the global settings store by the
                // native application after the workbench input boundary.
            }
            NativeWorkbenchIntent::PilotPermissionChanged(_) => {
                // Pilot permissions are copied to the global settings store by
                // the native application after the workbench input boundary.
            }
            NativeWorkbenchIntent::RestartAttachHost => {
                // The native application rebinds the loopback attach listener
                // after the retained workbench releases its input borrow.
            }
            NativeWorkbenchIntent::EnvironmentGesture { active } => {
                runtime.set_environment_gesture(active);
            }
            NativeWorkbenchIntent::LightingPatch { patch } => {
                let before = scene.clone();
                if let Ok(next) = scene.environment().patched(&patch) {
                    if scene.set_environment(next) {
                        if runtime.environment_gesture_active() {
                            runtime.record_environment_scene_change(before, scene);
                        } else {
                            runtime.record_scene_change(before, scene);
                        }
                        runtime.request_canvas_frame();
                    }
                }
            }
            NativeWorkbenchIntent::ReplaceEnvironment { mut settings } => {
                let before = scene.clone();
                settings.wind = scene.environment().wind;
                if scene.set_environment(settings) {
                    if runtime.environment_gesture_active() {
                        runtime.record_environment_scene_change(before, scene);
                    } else {
                        runtime.record_scene_change(before, scene);
                    }
                    runtime.request_canvas_frame();
                }
            }
            NativeWorkbenchIntent::OpenProjectFolder => {
                // The native application opens the platform file manager after
                // the retained workbench releases its input borrow.
            }
            NativeWorkbenchIntent::ApplyStarter => {}
            NativeWorkbenchIntent::ImportAssetFile => {
                // The native application opens the platform file picker after
                // the retained workbench releases its input borrow.
            }
            NativeWorkbenchIntent::Viewport(action) if mesh_locked => {
                use crate::panels::viewport_toolbar_surface::ViewportToolbarAction;
                // Tab Mode owns the viewport; only render toggles stay live.
                match action {
                    ViewportToolbarAction::ToggleGrid => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.grid_visible = !viewport.grid_visible;
                        runtime.request_canvas_frame();
                    }
                    ViewportToolbarAction::ToggleLabels => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.show_labels = !viewport.show_labels;
                        runtime.request_canvas_frame();
                    }
                    ViewportToolbarAction::TogglePolygons => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.solid_show_surface_edges = !viewport.solid_show_surface_edges;
                        runtime.request_canvas_frame();
                    }
                    _ => {}
                }
            }
            NativeWorkbenchIntent::Viewport(action) => {
                use crate::panels::viewport_toolbar_surface::ViewportToolbarAction;
                use raf_render::gizmo::GizmoMode;
                match action {
                    ViewportToolbarAction::Select => {
                        runtime.game_viewport_mut().bridge_mut().gizmo_mut().visible = false;
                    }
                    ViewportToolbarAction::Move => runtime
                        .game_viewport_mut()
                        .set_gizmo_mode(GizmoMode::Translate),
                    ViewportToolbarAction::Rotate => runtime
                        .game_viewport_mut()
                        .set_gizmo_mode(GizmoMode::Rotate),
                    ViewportToolbarAction::Scale => {
                        runtime.game_viewport_mut().set_gizmo_mode(GizmoMode::Scale)
                    }
                    ViewportToolbarAction::Focus => runtime.focus_selection(scene),
                    ViewportToolbarAction::Solid => {
                        runtime.game_viewport_mut().render_style =
                            crate::panels::viewport_controller::NativeViewportRenderStyle::Solid
                    }
                    ViewportToolbarAction::TogglePolygons => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.solid_show_surface_edges = !viewport.solid_show_surface_edges
                    }
                    ViewportToolbarAction::ToggleGrid => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.grid_visible = !viewport.grid_visible;
                    }
                    ViewportToolbarAction::ToggleLabels => {
                        let viewport = runtime.game_viewport_mut();
                        viewport.show_labels = !viewport.show_labels;
                    }
                    ViewportToolbarAction::View2d => {
                        runtime.set_editor_view_mode(EditorViewMode::View2d)
                    }
                    ViewportToolbarAction::View3d => {
                        runtime.set_editor_view_mode(EditorViewMode::View3d)
                    }
                    ViewportToolbarAction::ResetView => {
                        runtime
                            .game_viewport_mut()
                            .bridge_mut()
                            .reset_isometric_view();
                    }
                    ViewportToolbarAction::CreatePrimitive(primitive) => {
                        runtime.create_primitive(scene, primitive);
                    }
                    // Building style changes persist through the project
                    // settings path; the workbench already updated its own
                    // toolbar state before emitting this intent.
                    ViewportToolbarAction::SetBuildingStyle(_) => {}
                }
                runtime.request_canvas_frame();
            }
            NativeWorkbenchIntent::InspectorCommit {
                target,
                field,
                value,
            } if !mesh_locked => {
                // Terrain references validate against the active project's
                // assets folder, exactly like command-driven authoring.
                let _project_root = crate::commands::game::bind_project_root(
                    project.map(|project| project.path.clone()),
                );
                if let Some(output) =
                    apply_inspector_commit(runtime, scene, project, target, &field, &value)
                {
                    console_outputs.push(output);
                }
            }
            NativeWorkbenchIntent::InspectorCommit { .. } => {}
            NativeWorkbenchIntent::Navigation(action) => {
                console_outputs.push(crate::navigation_panel::apply_panel_action(
                    runtime, scene, action,
                ));
            }
            NativeWorkbenchIntent::Terrain(action) => {
                let quiet_brush = match &action {
                    crate::terrain_panel::TerrainPanelAction::Sculpt { request, .. } => {
                        !request.dry_run
                    }
                    crate::terrain_panel::TerrainPanelAction::Paint { dry_run, .. } => !dry_run,
                    _ => false,
                };
                let output = crate::terrain_panel::apply_panel_action(runtime, scene, action);
                // Brush feedback belongs to Terrain's own status panel. Keep
                // explicit previews and non-brush error diagnostics in Console.
                if !quiet_brush && !output.changed {
                    console_outputs.push(output);
                }
            }
            NativeWorkbenchIntent::LightingBake(action) => {
                console_outputs.push(crate::lighting_bake_panel::apply_panel_action(
                    runtime, scene, action,
                ));
            }
            NativeWorkbenchIntent::Command(command) => {
                command_intent::apply_command_intent(
                    command,
                    runtime,
                    scene,
                    project,
                    mesh_locked,
                    &mut console_outputs,
                    &mut saved_document,
                );
            }
        }
    }
    (console_outputs, saved_document)
}
