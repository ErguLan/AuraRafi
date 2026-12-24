//! Billboard Inspector commands and shared-asset edits.
//!
//! Kept in a focused module so the native command translator stays a router:
//! this file owns BillboardComponent JSON commits, asset-editing commands and
//! instance visibility toggles that propagate the saved document snapshot to
//! every scene instance referencing the same .rafbillboard path.

use raf_core::project::Project;
use raf_core::scene::{SceneGraph, SceneNodeId};

use crate::commands::output::CommandOutput;
use crate::native_editor_runtime::NativeEditorRuntime;

/// Apply an Inspector JSON commit for the billboard component.
pub(crate) fn apply_inspector_commit(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    target: SceneNodeId,
    value: &str,
) -> Option<CommandOutput> {
    let raw = value.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(target) {
                node.billboard = None;
            }
        });
        return None;
    }
    let parsed = match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(parsed) if raw.len() <= 32768 => parsed,
        _ => {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_billboard", runtime.ui_language),
            ))
        }
    };
    let billboard = match crate::commands::game::parse_billboard_component(&parsed, "inspector") {
        Ok(billboard) => billboard,
        Err(_) => {
            return Some(CommandOutput::error(
                raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                raf_core::i18n::t("runtime.invalid_billboard", runtime.ui_language),
            ))
        }
    };
    runtime.mutate_scene(scene, |scene| {
        if let Some(node) = scene.get_mut(target) {
            node.billboard = billboard;
        }
    });
    None
}

/// Handle billboard component commands emitted by workbench controls.
/// Returns true when the command belonged to the billboard surface.
pub(crate) fn handle_command(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    command: &str,
    console_outputs: &mut Vec<CommandOutput>,
) -> bool {
    if let Some(raw) = command.strip_prefix("inspector.attach-billboard:") {
        let Some((raw_id, asset)) = raw.split_once(':') else {
            return true;
        };
        let Ok(id) = raw_id.parse::<usize>() else {
            return true;
        };
        let Some(project) = project else {
            console_outputs.push(CommandOutput::error(
                raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                "Billboard attachment requires an open project.",
            ));
            return true;
        };
        let normalized =
            match raf_assets::billboard_asset::normalize_billboard_document_reference(asset.trim())
            {
                Ok(normalized) => normalized,
                Err(error) => {
                    console_outputs.push(CommandOutput::error(
                        raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                        error,
                    ));
                    return true;
                }
            };
        let document = match raf_assets::billboard_asset::load_billboard_document(
            &project.path,
            &normalized,
        ) {
            Ok(document) => document,
            Err(error) => {
                console_outputs.push(CommandOutput::error(
                    raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                    error,
                ));
                return true;
            }
        };
        let id = SceneNodeId(id);
        let changed = runtime.mutate_scene(scene, |scene| {
            if let Some(node) = scene.get_mut(id) {
                let mut component = node.billboard.clone().unwrap_or_else(|| {
                    raf_core::scene::BillboardComponent::resolved(
                        normalized.clone(),
                        document.asset.clone(),
                    )
                });
                component.asset = normalized.clone();
                component.snapshot = document.asset.clone();
                node.billboard = Some(component);
                if node.source_asset.is_none() {
                    node.source_asset = Some(normalized.clone());
                }
            }
        });
        if changed {
            console_outputs.push(CommandOutput::changed(
                raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                vec![format!("{normalized} -> {}", id.0)],
                serde_json::json!({"entity": id.0, "asset": normalized}),
            ));
        } else {
            console_outputs.push(CommandOutput::error(
                raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                "target entity not found".to_string(),
            ));
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("inspector.billboard.") {
        let Some((action, raw_id)) = raw.rsplit_once(':') else {
            return true;
        };
        let Ok(id) = raw_id.parse::<usize>() else {
            return true;
        };
        let id = SceneNodeId(id);
        if action == "remove" {
            if runtime.mutate_scene(scene, |scene| {
                if let Some(node) = scene.get_mut(id) {
                    node.billboard = None;
                }
            }) {
                console_outputs.push(CommandOutput::changed(
                    raf_core::i18n::t("app.billboard_component", runtime.ui_language),
                    vec![format!("entity: {}", id.0)],
                    serde_json::json!({"ok": true, "entity": id.0, "removed": true}),
                ));
            }
            return true;
        }
        if action == "visible" {
            runtime.mutate_scene(scene, |scene| {
                if let Some(component) = scene
                    .get_mut(id)
                    .and_then(|node| node.billboard.as_mut())
                {
                    component.visible = !component.visible;
                }
            });
            return true;
        }
        let (verb, slug) = action
            .split_once(':')
            .map_or((action, None), |(verb, slug)| (verb, Some(slug)));
        let output = match verb {
            "facing" => {
                let facing = match slug {
                    Some("camera") => Some(raf_core::scene::MaterialBillboardMode::Camera),
                    Some("camera_yaw") => Some(raf_core::scene::MaterialBillboardMode::CameraYaw),
                    _ => None,
                };
                facing.map(|facing| {
                    edit_document_and_snapshots(
                        runtime,
                        scene,
                        project,
                        id,
                        "app.billboard_component",
                        |asset| {
                            asset.facing = facing;
                            Ok(())
                        },
                    )
                })
            }
            "alpha" => {
                let alpha_mode = match slug {
                    Some("opaque") => Some(raf_core::scene::MaterialAlphaMode::Opaque),
                    Some("mask") => Some(raf_core::scene::MaterialAlphaMode::Mask),
                    Some("blend") => Some(raf_core::scene::MaterialAlphaMode::Blend),
                    _ => None,
                };
                alpha_mode.map(|alpha_mode| {
                    edit_document_and_snapshots(
                        runtime,
                        scene,
                        project,
                        id,
                        "app.billboard_component",
                        |asset| {
                            asset.alpha_mode = alpha_mode;
                            Ok(())
                        },
                    )
                })
            }
            _ => None,
        };
        if let Some(output) = output {
            console_outputs.push(output);
        }
        return true;
    }
    false
}

/// Apply one Inspector toggle tracked under the shared inspector.toggle route.
pub(crate) fn handle_toggle(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    key: &str,
    value: bool,
    id: SceneNodeId,
    console_outputs: &mut Vec<CommandOutput>,
) {
    if key == "inspector.billboard.visible" {
        runtime.mutate_scene(scene, |scene| {
            if let Some(component) = scene
                .get_mut(id)
                .and_then(|node| node.billboard.as_mut())
            {
                component.visible = value;
            }
        });
    } else if key == "inspector.billboard.lit" {
        let output = edit_document_and_snapshots(
            runtime,
            scene,
            project,
            id,
            "app.billboard_component",
            |asset| {
                asset.lit = value;
                Ok(())
            },
        );
        console_outputs.push(output);
    } else if key == "inspector.billboard.double_sided" {
        let output = edit_document_and_snapshots(
            runtime,
            scene,
            project,
            id,
            "app.billboard_component",
            |asset| {
                asset.double_sided = value;
                Ok(())
            },
        );
        console_outputs.push(output);
    }
}

fn edit_document_and_snapshots<F>(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    id: SceneNodeId,
    label_key: &str,
    mutate: F,
) -> CommandOutput
where
    F: FnOnce(&mut raf_core::scene::BillboardAsset) -> Result<(), String>,
{
    use raf_assets::billboard_asset::{
        load_billboard_document, normalize_billboard_asset, normalize_billboard_document_reference,
        save_billboard_document,
    };
    let title = raf_core::i18n::t(label_key, runtime.ui_language);
    let Some(project) = project else {
        return CommandOutput::error(title, "Billboard editing requires an open project.");
    };
    let Some(component) = scene.get(id).and_then(|node| node.billboard.clone()) else {
        return CommandOutput::error(title, "Target has no billboard component.");
    };
    let normalized = match normalize_billboard_document_reference(&component.asset) {
        Ok(normalized) => normalized,
        Err(error) => return CommandOutput::error(title, error),
    };
    let mut document = match load_billboard_document(&project.path, &normalized) {
        Ok(document) => document,
        Err(error) => return CommandOutput::error(title, error),
    };
    if let Err(error) = mutate(&mut document.asset) {
        return CommandOutput::error(title, error);
    }
    if let Err(error) = normalize_billboard_asset(&mut document.asset) {
        return CommandOutput::error(title, error);
    }
    let saved = match save_billboard_document(&project.path, &normalized, &document) {
        Ok(document) => document.asset,
        Err(error) => return CommandOutput::error(title, error),
    };
    let ids: Vec<SceneNodeId> = scene
        .iter()
        .filter(|(_, node)| {
            node.billboard.as_ref().is_some_and(|component| {
                normalize_billboard_document_reference(&component.asset)
                    .is_ok_and(|value| value == normalized)
            })
        })
        .map(|(id, _)| id)
        .collect();
    runtime.mutate_scene(scene, |scene| {
        for target in ids {
            if let Some(component) = scene
                .get_mut(target)
                .and_then(|node| node.billboard.as_mut())
            {
                component.asset = normalized.clone();
                component.snapshot = saved.clone();
            }
        }
    });
    CommandOutput::changed(
        format!("Billboard updated {normalized}"),
        vec![format!("asset: {normalized}")],
        serde_json::json!({"ok": true, "asset": normalized, "snapshot": saved}),
    )
}
