//! Workbench controller for the inline add palette.
//!
//! The palette only emits real workbench/console commands. Scene mutations
//! travel through the same command kernel, undo history and console transcript
//! as the rest of the editor.

use super::super::*;
use super::registry::{
    light_spec, root_entry, tool_spec, BetaActionSpec, InlinePaletteEntryAction, InlinePalettePage,
    BETA_SPECS,
};
use super::state::InlineSecondaryClick;
use super::surface::{place_inline_palette, InlinePaletteLayout};

use crate::application_menu::command as app_command;
use crate::panels::particle_system_host::ParticleSystemEditorHost;
use crate::panels::primitive_create::{parse_primitive_slug, primitive_slug};

fn json_command(name: &str, payload: serde_json::Value) -> String {
    format!("/{name} {}", payload)
}

fn local_asset_stem(row: &str) -> String {
    std::path::Path::new(row)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Particle")
        .to_string()
}

impl NativeGameWorkbench {
    pub(crate) fn inline_palette_is_open(&self) -> bool {
        self.inline_palette.is_open()
    }

    pub(crate) fn inline_palette_open_at(&mut self, anchor: [f32; 2]) {
        self.inline_palette.open_at(anchor);
        self.reset_inline_palette_scroll();
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
    }

    pub(crate) fn inline_palette_close(&mut self) {
        if self.inline_palette.is_open() || self.inline_palette.rename.is_some() {
            self.inline_palette.close();
            self.reset_inline_palette_scroll();
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
    }

    /// A reopened menu or a new subpage always starts at the top of its list.
    /// Retained scroll offsets otherwise survive across pages and can open the
    /// menu scrolled past the first row's title.
    fn reset_inline_palette_scroll(&mut self) {
        let controls = &mut self.host.session_mut().interaction.controls;
        for slug in [
            "root",
            "primitives",
            "camera",
            "light",
            "audio",
            "particles",
            "beta",
            "face_image",
        ] {
            controls.reset_scroll(&format!("inline.palette.scroll.{slug}"));
        }
    }

    /// Any press inside the open palette belongs to the overlay, including
    /// empty header, padding, or scroll gutter space. Claiming the pointer here
    /// keeps a press on non-interactive chrome from leaking through to the
    /// viewport selection or camera underneath.
    pub(crate) fn claim_inline_palette_pointer(
        &mut self,
        native_input: &NativeUiInputBridge,
        router: &mut raf_core::InputRouter,
    ) {
        if !self.inline_palette.is_open() {
            return;
        }
        let snapshot = native_input.snapshot();
        let Some(pointer) = snapshot.pointer_position else {
            return;
        };
        if !self.inline_palette_pointer_inside(pointer) {
            return;
        }
        let owner = self.owner();
        for button in [
            raf_core::PointerButton::Primary,
            raf_core::PointerButton::Secondary,
            raf_core::PointerButton::Middle,
        ] {
            if snapshot.button_pressed(button) {
                let _ = router.try_capture_pointer(
                    button,
                    owner,
                    raf_core::CaptureMode::PerButton,
                    pointer,
                    snapshot.time_seconds,
                );
            }
        }
    }

    pub(crate) fn particle_preview_snapshot(
        &self,
    ) -> Option<raf_render::particles::ParticlePreviewOverride> {
        self.particle_editor
            .as_ref()
            .map(|host| host.preview_override())
    }

    pub(crate) fn inline_palette_tick(&mut self, delta_seconds: f32, reduced_motion: bool) -> bool {
        if !self.inline_palette.is_open() {
            return false;
        }
        let was_settled = self.inline_palette.motion.is_settled();
        self.inline_palette.tick(delta_seconds, reduced_motion);
        let now_settled = self.inline_palette.motion.is_settled();
        !was_settled || !now_settled
    }

    fn inline_palette_layout(&self) -> Option<InlinePaletteLayout> {
        let layout = self.last_layout?;
        let language = self.agent_panel.borrow().language;
        Some(place_inline_palette(
            layout.window,
            self.inline_palette.anchor(),
            &self.inline_palette,
            self.project_catalog.assets(),
            language,
            !self.last_selection.is_empty(),
        ))
    }

    /// Pure rectangle test for pointer ownership. Unlike the dismissal check
    /// it ignores stale hover ids, so a press that lands outside the menu while
    /// the previous frame hovered it still reaches the viewport underneath.
    pub(crate) fn inline_palette_pointer_inside(&self, pointer: [f32; 2]) -> bool {
        if !self.inline_palette.is_open() {
            return false;
        }
        self.inline_palette_layout().is_some_and(|layout| {
            let rect = layout.rect;
            pointer[0] >= rect.x
                && pointer[0] <= rect.x + rect.width
                && pointer[1] >= rect.y
                && pointer[1] <= rect.y + rect.height
        })
    }

    pub(crate) fn inline_palette_contains_pointer(&self, pointer: [f32; 2]) -> bool {
        if !self.inline_palette.is_open() {
            return false;
        }
        if self
            .host
            .session()
            .interaction
            .focus
            .hovered
            .as_deref()
            .is_some_and(|id| id.starts_with("inline.palette."))
        {
            return true;
        }
        self.inline_palette_pointer_inside(pointer)
    }

    pub(crate) fn dismiss_inline_palette_if_outside(&mut self, native_input: &NativeUiInputBridge) {
        if !self.inline_palette.is_open() {
            return;
        }
        let snapshot = native_input.snapshot();
        if !snapshot.button_pressed(raf_core::PointerButton::Primary)
            && !snapshot.button_pressed(raf_core::PointerButton::Secondary)
        {
            return;
        }
        let Some(pointer) = snapshot.pointer_position else {
            return;
        };
        if !self.inline_palette_contains_pointer(pointer) {
            self.inline_palette_close();
        }
    }

    /// Right-click on the editable viewport opens the palette only for a
    /// stationary click. A right-drag remains camera navigation.
    pub(crate) fn handle_inline_palette_pointer(
        &mut self,
        native_input: &NativeUiInputBridge,
        _scene: &SceneGraph,
        _selected: &[SceneNodeId],
    ) {
        if self.project_type != ProjectType::Game {
            self.inline_palette.secondary_click = None;
            return;
        }
        let snapshot = native_input.snapshot();
        let pointer = snapshot.pointer_position;
        let pressed = snapshot.button_pressed(raf_core::PointerButton::Secondary);
        let released = snapshot.button_released(raf_core::PointerButton::Secondary);
        let canvas = self.last_layout.map(|layout| layout.canvas);
        if pressed {
            if let Some(point) = pointer {
                if self.inline_palette_is_open() && !self.inline_palette_contains_pointer(point) {
                    self.inline_palette_close();
                }
                let on_canvas = canvas.is_some_and(|rect| rect.contains(point));
                let hovered_is_palette = self
                    .host
                    .session()
                    .interaction
                    .focus
                    .hovered
                    .as_deref()
                    .is_some_and(|id| id.starts_with("inline.palette."));
                let on_ui = self.has_interactive_hover()
                    && !hovered_is_palette
                    && !self.inline_palette_contains_pointer(point);
                let allowed = on_canvas
                    && !on_ui
                    && !self.interface.workspace.active()
                    && !self.inspector_add_component_open
                    && !self.search_surface.is_open()
                    && !self.inline_palette_contains_pointer(point);
                self.inline_palette.secondary_click = allowed.then_some(InlineSecondaryClick {
                    press_position: point,
                    moved: false,
                });
            } else {
                self.inline_palette.secondary_click = None;
            }
        }
        let mut candidate = self.inline_palette.secondary_click;
        if let (Some(click), Some(point)) = (candidate.as_mut(), pointer) {
            if snapshot.button_down(raf_core::PointerButton::Secondary) || released {
                let dx = point[0] - click.press_position[0];
                let dy = point[1] - click.press_position[1];
                if dx * dx + dy * dy > 25.0 {
                    click.moved = true;
                }
            }
        }
        if released {
            self.inline_palette.secondary_click = None;
            if candidate.is_some_and(|click| !click.moved) {
                if let Some(point) = pointer {
                    let on_canvas = canvas.is_some_and(|rect| rect.contains(point));
                    if on_canvas
                        && !self.interface.workspace.active()
                        && !self.inspector_add_component_open
                        && !self.search_surface.is_open()
                        && self.inline_palette_contains_pointer(point) == false
                    {
                        self.inline_palette_open_at(point);
                    }
                }
            }
        } else {
            self.inline_palette.secondary_click = candidate;
        }
    }

    pub(crate) fn handle_inline_palette_text(&mut self, key: &String, value: &String) -> bool {
        match key.as_str() {
            "inline.palette.audio.search" => {
                if self.inline_palette.audio_query != *value {
                    self.inline_palette.audio_query = value.clone();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "inline.palette.particles.search" => {
                if self.inline_palette.particle_query != *value {
                    self.inline_palette.particle_query = value.clone();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "inline.palette.images.search" => {
                if self.inline_palette.image_query != *value {
                    self.inline_palette.image_query = value.clone();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "inline.palette.rename.value" => {
                self.inline_palette.set_rename_value(value);
                true
            }
            _ => false,
        }
    }

    fn submit_console_command(intents: &mut Vec<NativeWorkbenchIntent>, raw: String) -> bool {
        intents.push(NativeWorkbenchIntent::Command(format!(
            "console.submit:{raw}"
        )));
        true
    }

    fn show_inspector_if_hidden(&self, intents: &mut Vec<NativeWorkbenchIntent>) {
        if self
            .last_layout
            .is_some_and(|layout| layout.right_panel.is_none())
        {
            intents.push(NativeWorkbenchIntent::Command(
                app_command::VIEW_INSPECTOR.to_string(),
            ));
        }
    }

    fn open_particle_editor_row(&mut self, row: &str) -> bool {
        let Some(root) = self.assets_project_root.clone() else {
            self.console.log(
                crate::console::LogLevel::Error,
                "Open a project before editing particle assets",
            );
            return false;
        };
        match ParticleSystemEditorHost::open(&root, row) {
            Ok(host) => {
                self.particle_editor = Some(host);
                self.assets_surface.selected_asset = Some(row.to_string());
                self.assets_surface.close_menus();
                self.assets_surface.close_modals();
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            Err(error) => {
                self.console.log(crate::console::LogLevel::Error, error);
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                false
            }
        }
    }

    pub(crate) fn ensure_particle_template_row(&mut self, slug: &str) -> Option<String> {
        let template = crate::particle_assets::template(slug)?;
        let expected_stem = template.name.to_ascii_lowercase();
        if let Some(existing) = self.project_catalog.assets().iter().find(|row| {
            let lower = row.to_ascii_lowercase();
            lower.ends_with(".rafparticle")
                && std::path::Path::new(row)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| {
                        let stem = stem.to_ascii_lowercase();
                        stem == expected_stem || stem == slug.to_ascii_lowercase()
                    })
        }) {
            return Some(existing.clone());
        }
        let root = self.assets_project_root.clone()?;
        match crate::particle_assets::create_particle_asset(&root, slug, template.name) {
            Ok(row) => {
                self.project_catalog.refresh();
                Some(row)
            }
            Err(error) => {
                self.console.log(crate::console::LogLevel::Error, error);
                None
            }
        }
    }

    pub(crate) fn open_particle_editor_asset(&mut self, row: &str) -> bool {
        self.open_particle_editor_row(row)
    }

    fn particle_asset_by_id(row: &str) -> Option<String> {
        let row = row.trim().replace('\\', "/");
        let valid = !row.is_empty()
            && row.len() <= 256
            && row.ends_with(".rafparticle")
            && !row.starts_with('/')
            && !row.split('/').any(|part| part.is_empty() || part == "..");
        valid.then_some(row)
    }

    fn selected_uuid(
        scene: &SceneGraph,
        selected: &[SceneNodeId],
    ) -> Option<(SceneNodeId, String)> {
        let id = selected.first().copied()?;
        scene.get(id).map(|node| (id, node.uuid.to_string()))
    }

    fn effective_attach(&self, has_selection: bool) -> bool {
        has_selection && self.inline_palette.attach_to_selection()
    }

    fn anchor_below_trigger(&self, trigger_id: &str, fallback: [f32; 2]) -> [f32; 2] {
        if let Some(rect) = self.host.layout_rect(trigger_id) {
            return [rect.x + rect.width + 6.0, rect.y + rect.height + 2.0];
        }
        if let Some(layout) = self.last_layout {
            return [
                layout.canvas.x + layout.canvas.width * 0.5,
                layout.canvas.y + layout.canvas.height * 0.5,
            ];
        }
        fallback
    }

    pub(crate) fn handle_inline_palette_command(
        &mut self,
        name: &String,
        _native_input: &NativeUiInputBridge,
        scene: &SceneGraph,
        selected: &[SceneNodeId],
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if !name.starts_with("inline-palette.") {
            return false;
        }
        let has_selection = selected.iter().any(|id| scene.get(*id).is_some());

        match name.as_str() {
            "inline-palette.open.world" => {
                let anchor = self.anchor_below_trigger("world.navigator.add", [180.0, 160.0]);
                self.inline_palette_open_at(anchor);
                return true;
            }
            "inline-palette.open.rail" => {
                let anchor = if let Some(rect) = self.host.layout_rect("viewport.toolbar.add-rail")
                {
                    [rect.x + rect.width + 8.0, rect.y + rect.height * 0.5]
                } else if let Some(layout) = self.last_layout {
                    [layout.canvas.x + 52.0, layout.canvas.y + 110.0]
                } else {
                    [60.0, 120.0]
                };
                self.inline_palette_open_at(anchor);
                return true;
            }
            "inline-palette.close" => {
                self.inline_palette_close();
                return true;
            }
            "inline-palette.back" => {
                self.inline_palette.back();
                self.reset_inline_palette_scroll();
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                return true;
            }
            "inline-palette.rename.cancel" => {
                self.inline_palette.cancel_rename();
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                return true;
            }
            "inline-palette.rename.commit" => {
                let Some(draft) = self.inline_palette.rename.clone() else {
                    return true;
                };
                let new_name = draft.value.trim().to_string();
                let Some(node) = scene.get(draft.target) else {
                    self.inline_palette.cancel_rename();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    return true;
                };
                if !new_name.is_empty() && new_name != node.name && new_name.chars().count() <= 128
                {
                    let server = json_command(
                        "game.rename",
                        serde_json::json!({
                            "target": node.uuid.to_string(),
                            "name": new_name,
                        }),
                    );
                    Self::submit_console_command(intents, server);
                }
                self.inline_palette.cancel_rename();
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                return true;
            }
            _ => {}
        }

        if let Some(tool_id) = name.strip_prefix("inline-palette.tool:") {
            let Some(tool) = tool_spec(tool_id) else {
                return true;
            };
            let selected_node = selected
                .first()
                .copied()
                .and_then(|id| scene.get(id).map(|node| (id, node)));
            if tool.selection_required && selected_node.is_none() {
                return true;
            }
            match tool_id {
                "add" => {
                    let cmd = json_command("game.add", serde_json::json!({"primitive": "empty"}));
                    Self::submit_console_command(intents, cmd);
                }
                "duplicate" => {
                    if let Some((_, node)) = selected_node {
                        if !node.locked {
                            let cmd = json_command(
                                "game.duplicate",
                                serde_json::json!({"target": node.uuid.to_string()}),
                            );
                            Self::submit_console_command(intents, cmd);
                        }
                    }
                }
                "copy" => {
                    if let Some((id, node)) = selected_node {
                        let _ = node;
                        intents.push(NativeWorkbenchIntent::Command(format!(
                            "hierarchy.copy:{}",
                            id.0
                        )));
                    }
                }
                "paste" => {
                    let parent = selected
                        .iter()
                        .find_map(|id| {
                            scene
                                .get(*id)
                                .filter(|node| node.is_folder || node.children.len() < usize::MAX)
                                .map(|_| id.0)
                        })
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "root".to_string());
                    if self.last_history_state.2 {
                        intents.push(NativeWorkbenchIntent::Command(format!(
                            "hierarchy.paste:{parent}"
                        )));
                    }
                }
                "focus" => {
                    if let Some((_, uuid)) = Self::selected_uuid(scene, selected) {
                        let cmd = json_command("game.focus", serde_json::json!({"target": uuid}));
                        Self::submit_console_command(intents, cmd);
                    }
                }
                "rename" => {
                    if let Some((id, node)) = selected_node {
                        if !node.locked {
                            self.inline_palette.begin_rename(id, node.name.clone());
                            self.host
                                .session_mut()
                                .interaction
                                .focus
                                .request_focus("inline.palette.rename.input");
                            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                        }
                    }
                }
                "delete" => {
                    if let Some((_, node)) = selected_node {
                        if !node.locked {
                            let cmd = json_command(
                                "game.delete",
                                serde_json::json!({"target": node.uuid.to_string()}),
                            );
                            Self::submit_console_command(intents, cmd);
                        }
                    }
                }
                "snap_grid" => {
                    if let Some((_, node)) = selected_node {
                        if !node.locked {
                            let cmd = json_command(
                                "game.snap",
                                serde_json::json!({
                                    "target": node.uuid.to_string(),
                                    "mode": "grid",
                                }),
                            );
                            Self::submit_console_command(intents, cmd);
                        }
                    }
                }
                _ => {}
            }
            return true;
        }

        if let Some(entry_id) = name.strip_prefix("inline-palette.entry:") {
            let Some(entry) = root_entry(entry_id) else {
                return true;
            };
            match entry.action {
                InlinePaletteEntryAction::OpenPage(page) => {
                    self.inline_palette.enter_page(page);
                    self.reset_inline_palette_scroll();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                InlinePaletteEntryAction::CreateEmptyEntity => {
                    let cmd = json_command("game.add", serde_json::json!({"primitive": "empty"}));
                    Self::submit_console_command(intents, cmd);
                }
            }
            return true;
        }

        if let Some(slug) = name.strip_prefix("inline-palette.create-primitive:") {
            if let Some(primitive) = parse_primitive_slug(slug) {
                let cmd = json_command(
                    "game.add",
                    serde_json::json!({"primitive": primitive_slug(primitive)}),
                );
                Self::submit_console_command(intents, cmd);
            }
            return true;
        }

        if let Some(mode) = name.strip_prefix("inline-palette.mode:") {
            let attach = mode == "attach" && has_selection;
            self.inline_palette.set_attach_mode(attach);
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }

        if name == "inline-palette.camera.apply" {
            let attach = self.effective_attach(has_selection);
            let payload = if attach {
                let Some((_, uuid)) = Self::selected_uuid(scene, selected) else {
                    return true;
                };
                serde_json::json!({"action": "add", "target": uuid})
            } else {
                serde_json::json!({"action": "create"})
            };
            Self::submit_console_command(intents, json_command("game.camera", payload));
            return true;
        }

        if let Some(slug) = name.strip_prefix("inline-palette.light:") {
            let Some(spec) = light_spec(slug) else {
                return true;
            };
            let attach = self.effective_attach(has_selection);
            let payload = if attach {
                let Some((_, uuid)) = Self::selected_uuid(scene, selected) else {
                    return true;
                };
                serde_json::json!({"action": "update", "target": uuid, "kind": spec.slug})
            } else {
                serde_json::json!({"action": "create", "kind": spec.slug})
            };
            Self::submit_console_command(intents, json_command("game.light", payload));
            return true;
        }

        if let Some(row) = name.strip_prefix("inline-palette.audio.pick:") {
            let row = row.trim().to_string();
            if row.is_empty() || row.len() > 256 {
                return true;
            }
            let attach = self.effective_attach(has_selection);
            if attach {
                if let Some((_, uuid)) = Self::selected_uuid(scene, selected) {
                    let payload = serde_json::json!({
                        "action": "attach",
                        "target": uuid,
                        "clip": row,
                    });
                    Self::submit_console_command(intents, json_command("game.audio", payload));
                }
            } else {
                intents.push(NativeWorkbenchIntent::Command(format!(
                    "inline-palette.audio-new:{}",
                    row
                )));
            }
            return true;
        }

        if let Some(raw) = name.strip_prefix("inline-palette.particle-template:") {
            let Some((slug, mode)) = raw.split_once(':') else {
                return true;
            };
            let Some(row) = self.ensure_particle_template_row(slug) else {
                return true;
            };
            let attach = mode == "attach" && has_selection;
            let payload = if attach {
                let Some((_, uuid)) = Self::selected_uuid(scene, selected) else {
                    return true;
                };
                serde_json::json!({
                    "asset": row.clone(),
                    "target": uuid,
                    "name": crate::particle_assets::template(slug)
                        .map(|template| template.name)
                        .unwrap_or("Particles"),
                })
            } else {
                serde_json::json!({
                    "asset": row.clone(),
                    "name": crate::particle_assets::template(slug)
                        .map(|template| template.name)
                        .unwrap_or("Particles"),
                })
            };
            if self.open_particle_editor_row(&row) {
                if self.inspector_add_component_open {
                    self.inspector_add_component_open = false;
                }
                self.show_inspector_if_hidden(intents);
                Self::submit_console_command(intents, json_command("particles.attach", payload));
            }
            return true;
        }

        if let Some(raw) = name.strip_prefix("inline-palette.particle-row:") {
            let Some((row, mode)) = raw.rsplit_once(':') else {
                return true;
            };
            let Some(row) = Self::particle_asset_by_id(row) else {
                return true;
            };
            let attach = mode == "attach" && has_selection;
            let payload = if attach {
                let Some((_, uuid)) = Self::selected_uuid(scene, selected) else {
                    return true;
                };
                serde_json::json!({
                    "asset": row.clone(),
                    "target": uuid,
                    "name": local_asset_stem(&row),
                })
            } else {
                serde_json::json!({
                    "asset": row.clone(),
                    "name": local_asset_stem(&row),
                })
            };
            if self.open_particle_editor_row(&row) {
                if self.inspector_add_component_open {
                    self.inspector_add_component_open = false;
                }
                self.show_inspector_if_hidden(intents);
                Self::submit_console_command(intents, json_command("particles.attach", payload));
            }
            return true;
        }

        if let Some(beta_id) = name.strip_prefix("inline-palette.beta:") {
            let Some(spec) = BETA_SPECS.iter().find(|spec| spec.id == beta_id) else {
                return true;
            };
            if spec.selection_required && !has_selection {
                return true;
            }
            match spec.action {
                BetaActionSpec::OpenFaceImage => {
                    self.inline_palette.enter_page(InlinePalettePage::FaceImage);
                    self.reset_inline_palette_scroll();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                BetaActionSpec::AttachSpawnMarker => {
                    if let Some((_, uuid)) = Self::selected_uuid(scene, selected) {
                        let payload = serde_json::json!({
                            "action": "attach",
                            "target": uuid,
                            "tag": "player.start",
                        });
                        Self::submit_console_command(intents, json_command("game.spawn", payload));
                    }
                }
                BetaActionSpec::AttachTriggerVolume => {
                    if let Some((_, uuid)) = Self::selected_uuid(scene, selected) {
                        let payload = serde_json::json!({
                            "action": "attach",
                            "target": uuid,
                        });
                        Self::submit_console_command(
                            intents,
                            json_command("game.trigger", payload),
                        );
                    }
                }
            }
            return true;
        }

        if let Some(row) = name.strip_prefix("inline-palette.face-image-pick:") {
            let Some((_, uuid)) = Self::selected_uuid(scene, selected) else {
                return true;
            };
            let row = row.trim().replace('\\', "/");
            if row.is_empty()
                || row.len() > 256
                || row.starts_with('/')
                || row.split('/').any(|part| part == ".." || part.is_empty())
            {
                return true;
            }
            intents.push(NativeWorkbenchIntent::Command(format!(
                "inline-palette.face-image:{uuid}:{row}"
            )));
            return true;
        }

        true
    }
}
