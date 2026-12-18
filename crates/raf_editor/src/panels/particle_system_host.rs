//! Particle system editor host: owns the open document, transient UI state,
//! value application and confirmed file IO.
//!
//! The surface in particle_system_surface.rs stays declarative. Mounters
//! forward retained UI actions here (SetText / SetRange / SetToggle /
//! SetColorHsv and particle_editor.* commands) and rebuild the surface from
//! ui_state() plus asset(). File reads happen only in open(); writes happen
//! only through the two-step save confirmation in apply_command.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use raf_particles::{
    ColorKey, EmissionShape, Flipbook, NumberKey, ParticleCollision, ParticleEmitter,
    ParticleSystemAsset,
};
use raf_render::particles::ParticlePreviewOverride;
use raf_ui::UiColorPicker;

use super::particle_system_surface::ParticleEditorUiState;

const VALUE_KEY_PREFIX: &str = "particle_editor.value.";
const COLOR_KEY_PREFIX: &str = "particle_editor.color.";
const MAX_EMITTERS: usize = 64;

/// Outcome of one host command application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParticleEditorEffect {
    /// Recognized command with no document change (focus, gestures, eyedropper).
    Handled,
    /// The document changed; warnings were refreshed and the editor is dirty.
    Changed,
    /// Save was requested while unconfirmed; ask the user, then send save again.
    ConfirmSaveRequired,
    /// The asset was written; carries the project-relative asset path.
    Saved(String),
    /// The command was rejected and the document was left unchanged.
    Rejected(String),
}

pub struct ParticleSystemEditorHost {
    asset: ParticleSystemAsset,
    project_root: PathBuf,
    relative_path: String,
    dirty: bool,
    pending_save_confirm: bool,
    selected_emitter: usize,
    open_color: Option<String>,
    warnings: Vec<String>,
    texture_options: Vec<String>,
    recent_colors: Vec<[u8; 3]>,
    collapsed_sections: BTreeSet<String>,
    preview: ParticlePreviewOverride,
}

fn default_collapsed_sections() -> BTreeSet<String> {
    ["size", "opacity", "gradient", "flipbook", "collision"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

impl ParticleSystemEditorHost {
    /// Opens an existing project .rafparticle document and collects texture
    /// options. This is the only filesystem read the editor performs.
    pub fn open(project_root: &Path, relative_path: &str) -> Result<Self, String> {
        let relative = normalize_relative_path(relative_path)?;
        let file = project_root.join("assets").join(&relative);
        let source = std::fs::read_to_string(&file)
            .map_err(|error| format!("failed to read {}: {error}", file.display()))?;
        let mut asset: ParticleSystemAsset = serde_json::from_str(&source)
            .map_err(|error| format!("invalid particle asset JSON: {error}"))?;
        let warnings = asset.validate();
        let preview = ParticlePreviewOverride {
            asset_path: relative.clone(),
            revision: 1,
            asset: Arc::new(asset.clone()),
        };
        Ok(Self {
            asset,
            project_root: project_root.to_path_buf(),
            relative_path: relative,
            dirty: false,
            pending_save_confirm: false,
            selected_emitter: 0,
            open_color: None,
            warnings,
            texture_options: crate::particle_assets::particle_texture_options(project_root),
            recent_colors: Vec::new(),
            collapsed_sections: default_collapsed_sections(),
            preview,
        })
    }

    /// Creates the blank starter asset through the existing writer, then opens it.
    pub fn create_blank(project_root: &Path, stem: &str) -> Result<Self, String> {
        let row = crate::particle_assets::create_particle_asset(project_root, "blank", stem)?;
        Self::open(project_root, &row)
    }

    pub fn asset(&self) -> &ParticleSystemAsset {
        &self.asset
    }

    pub fn asset_path(&self) -> &str {
        &self.relative_path
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn texture_options(&self) -> &[String] {
        &self.texture_options
    }

    pub fn selected_emitter(&self) -> usize {
        self.selected_emitter
    }

    pub fn open_color(&self) -> Option<&str> {
        self.open_color.as_deref()
    }

    pub fn recent_colors(&self) -> &[[u8; 3]] {
        &self.recent_colors
    }

    /// Immutable draft snapshot consumed by the renderer's particle preview.
    pub fn preview_override(&self) -> ParticlePreviewOverride {
        self.preview.clone()
    }

    pub fn section_collapsed(&self, slug: &str) -> bool {
        self.collapsed_sections.contains(slug)
    }

    /// Flattened text and numeric values for retained input controls. The
    /// surface binds value_key controls by id; seeding them from the open asset
    /// makes every numeric field show its authored value instead of an empty
    /// draft box.
    pub fn control_text_values(&self) -> Vec<(String, String)> {
        fn format_number(value: f32) -> String {
            if !value.is_finite() {
                return "0".to_string();
            }
            if (value - value.round()).abs() < 0.0005 {
                format!("{:.0}", value.round())
            } else {
                let mut text = format!("{:.4}", value);
                while text.contains('.') && text.ends_with('0') {
                    text.pop();
                }
                if text.ends_with('.') {
                    text.pop();
                }
                text
            }
        }
        let mut values = Vec::new();
        let mut push = |path: &str, value: String| {
            values.push((format!("{VALUE_KEY_PREFIX}{path}"), value));
        };
        push("name", self.asset.name.clone());
        push(
            "budget.max_particles",
            self.asset.budget.max_particles.to_string(),
        );
        push(
            "budget.max_sprites",
            self.asset.budget.max_sprites.to_string(),
        );
        for (index, emitter) in self.asset.emitters.iter().enumerate() {
            let base = format!("emitter.{index}");
            push(&format!("{base}.name"), emitter.name.clone());
            push(
                &format!("{base}.texture"),
                emitter.texture.clone().unwrap_or_default(),
            );
            for (field, value) in [
                ("rate", emitter.rate),
                ("burst", emitter.burst as f32),
                ("max_particles", emitter.max_particles as f32),
                ("lifetime_min", emitter.lifetime[0]),
                ("lifetime_max", emitter.lifetime[1]),
                ("speed_min", emitter.speed[0]),
                ("speed_max", emitter.speed[1]),
                ("spread_x", emitter.spread[0]),
                ("spread_y", emitter.spread[1]),
                ("direction_x", emitter.direction[0]),
                ("direction_y", emitter.direction[1]),
                ("direction_z", emitter.direction[2]),
                ("gravity_x", emitter.gravity[0]),
                ("gravity_y", emitter.gravity[1]),
                ("gravity_z", emitter.gravity[2]),
                ("drag", emitter.drag),
            ] {
                push(&format!("{base}.{field}"), format_number(value));
            }
            match &emitter.shape {
                EmissionShape::Point => {}
                EmissionShape::Sphere { radius } => {
                    push(&format!("{base}.shape_radius"), format_number(*radius));
                }
                EmissionShape::Box { half_extents } => {
                    push(
                        &format!("{base}.shape_half_x"),
                        format_number(half_extents[0]),
                    );
                    push(
                        &format!("{base}.shape_half_y"),
                        format_number(half_extents[1]),
                    );
                    push(
                        &format!("{base}.shape_half_z"),
                        format_number(half_extents[2]),
                    );
                }
                EmissionShape::Cone { radius, height } => {
                    push(&format!("{base}.shape_radius"), format_number(*radius));
                    push(&format!("{base}.shape_height"), format_number(*height));
                }
                EmissionShape::Disc { radius, inner } => {
                    push(&format!("{base}.shape_radius"), format_number(*radius));
                    push(&format!("{base}.shape_inner"), format_number(*inner));
                }
            }
            for (key_index, key) in emitter.size.keys.iter().enumerate() {
                push(&format!("{base}.size.{key_index}.t"), format_number(key.t));
                push(
                    &format!("{base}.size.{key_index}.value"),
                    format_number(key.value),
                );
            }
            for (key_index, key) in emitter.opacity.keys.iter().enumerate() {
                push(
                    &format!("{base}.opacity.{key_index}.t"),
                    format_number(key.t),
                );
                push(
                    &format!("{base}.opacity.{key_index}.value"),
                    format_number(key.value),
                );
            }
            for (key_index, key) in emitter.color.keys.iter().enumerate() {
                push(
                    &format!("{base}.color.{key_index}.t"),
                    format_number(key.t),
                );
                push(
                    &format!("{base}.color.{key_index}.alpha"),
                    format_number(key.color[3] as f32),
                );
            }
            if let Some(flipbook) = &emitter.flipbook {
                push(
                    &format!("{base}.flipbook_columns"),
                    flipbook.columns.to_string(),
                );
                push(&format!("{base}.flipbook_rows"), flipbook.rows.to_string());
                push(
                    &format!("{base}.flipbook_fps"),
                    format_number(flipbook.fps),
                );
            }
            if let Some(collision) = &emitter.collision {
                push(
                    &format!("{base}.collision_ground_y"),
                    format_number(collision.ground_y),
                );
                push(
                    &format!("{base}.collision_bounce"),
                    format_number(collision.bounce),
                );
            }
        }
        values
    }

    pub fn ui_state(&self) -> ParticleEditorUiState {
        ParticleEditorUiState {
            selected_emitter: self.selected_emitter,
            open_color: self.open_color.clone(),
            warnings: self.warnings.clone(),
            collapsed_sections: self.collapsed_sections.iter().cloned().collect(),
            pending_save_confirm: self.pending_save_confirm,
            recent_colors: self.recent_colors.clone(),
            dirty: self.dirty,
        }
    }

    fn finish_change(&mut self) {
        self.dirty = true;
        self.pending_save_confirm = false;
        let mut validated = self.asset.clone();
        self.warnings = validated.validate();
        if !self.asset.emitters.is_empty() {
            self.selected_emitter = self.selected_emitter.min(self.asset.emitters.len() - 1);
        } else {
            self.selected_emitter = 0;
        }
        self.preview.revision = self.preview.revision.wrapping_add(1).max(1);
        self.preview.asset = Arc::new(self.asset.clone());
    }

    fn emitter_mut(&mut self, index: usize) -> Option<&mut ParticleEmitter> {
        self.asset.emitters.get_mut(index)
    }

    /// Applies a SetText action or a commit-submit text for a value key or path.
    pub fn apply_text(&mut self, key: &str, value: &str) -> bool {
        let path = key.strip_prefix(VALUE_KEY_PREFIX).unwrap_or(key);
        if self.set_text_value(path, value) {
            self.finish_change();
            return true;
        }
        if self.set_bool(path, parse_bool(value)) {
            self.finish_change();
            return true;
        }
        if let Ok(number) = value.trim().parse::<f32>() {
            if self.set_number(path, number) {
                self.finish_change();
                return true;
            }
        }
        false
    }

    /// Applies a SetRange action addressed by a particle_editor.value key.
    pub fn apply_range(&mut self, key: &str, value: f32) -> bool {
        let Some(path) = key.strip_prefix(VALUE_KEY_PREFIX) else {
            return false;
        };
        if self.set_number(path, value) {
            self.finish_change();
            true
        } else {
            false
        }
    }

    /// Applies a SetToggle action addressed by a particle_editor.value key.
    pub fn apply_toggle(&mut self, key: &str, value: bool) -> bool {
        let Some(path) = key.strip_prefix(VALUE_KEY_PREFIX) else {
            return false;
        };
        if self.set_bool(path, value) {
            if path.ends_with(".flipbook_enabled") && value {
                self.collapsed_sections.remove("flipbook");
            } else if path.ends_with(".collision_enabled") && value {
                self.collapsed_sections.remove("collision");
            }
            self.finish_change();
            true
        } else {
            false
        }
    }

    /// Applies an RGB channel range from the shared color popover.
    pub fn apply_color_range(&mut self, key: &str, value: f32) -> bool {
        let Some(rest) = key.strip_prefix(COLOR_KEY_PREFIX) else {
            return false;
        };
        let Some((path, channel)) = rest.rsplit_once('.') else {
            return false;
        };
        let channel_index = match channel {
            "r" => 0,
            "g" => 1,
            "b" => 2,
            _ => return false,
        };
        let Some(mut rgb) = self.color_rgb(path) else {
            return false;
        };
        rgb[channel_index] = value.round().clamp(0.0, 255.0) as u8;
        self.set_rgb(path, rgb)
    }

    /// Applies an HSV picker sample addressed by a particle_editor.color key.
    pub fn apply_color_hsv(&mut self, key: &str, hue: f32, saturation: f32, value: f32) -> bool {
        let Some(path) = key.strip_prefix(COLOR_KEY_PREFIX) else {
            return false;
        };
        let rgb = UiColorPicker::hsv_to_rgb_bytes(hue, saturation, value);
        self.set_rgb(path, rgb)
    }

    /// Applies a hex color commit (#RRGGBB or #RRGGBBAA).
    pub fn apply_color_hex(&mut self, path: &str, text: &str) -> bool {
        let Some(rgb) = parse_hex_color(text) else {
            return false;
        };
        self.set_rgb(path, rgb)
    }

    /// Routes one particle_editor.* command. Commit and hex commands read
    /// their text from the supplied value; the mounter supplies the current
    /// control text exactly like the lighting host does.
    pub fn apply_command(&mut self, command: &str, text: Option<&str>) -> ParticleEditorEffect {
        if let Some(slug) = command.strip_prefix("particle_editor.section.toggle:") {
            if !self.collapsed_sections.remove(slug) {
                self.collapsed_sections.insert(slug.to_string());
            }
            return ParticleEditorEffect::Handled;
        }
        if let Some(path) = command.strip_prefix("particle_editor.commit:") {
            return if self.apply_text(path, text.unwrap_or_default()) {
                ParticleEditorEffect::Changed
            } else {
                ParticleEditorEffect::Rejected(format!("cannot edit {path}"))
            };
        }
        if let Some(rest) = command.strip_prefix("particle_editor.step:") {
            return match rest.rsplit_once(':') {
                Some((path, direction)) => {
                    let sign = if direction == "-1" { -1.0 } else { 1.0 };
                    match self.get_number(path) {
                        Some(current) => {
                            let next = current + sign * default_step(path);
                            if self.set_number(path, next) {
                                self.finish_change();
                                ParticleEditorEffect::Changed
                            } else {
                                ParticleEditorEffect::Rejected(format!("cannot edit {path}"))
                            }
                        }
                        None => ParticleEditorEffect::Rejected(format!("cannot edit {path}")),
                    }
                }
                None => ParticleEditorEffect::Rejected("malformed step command".to_string()),
            };
        }
        if let Some(path) = command.strip_prefix("particle_editor.reset:") {
            return if self.reset_number(path) {
                self.finish_change();
                ParticleEditorEffect::Changed
            } else {
                ParticleEditorEffect::Rejected(format!("cannot reset {path}"))
            };
        }
        if command.starts_with("particle_editor.paste:") {
            return ParticleEditorEffect::Rejected(
                "paste is owned by the mounting editor clipboard".to_string(),
            );
        }
        if command.contains(".scrub.")
            || command.contains(".gesture.")
            || command.starts_with("particle_editor.focus:")
        {
            return ParticleEditorEffect::Handled;
        }
        if let Some(path) = command.strip_prefix(COLOR_KEY_PREFIX) {
            if let Some(path) = path.strip_prefix("toggle:") {
                self.open_color = if self.open_color.as_deref() == Some(path) {
                    None
                } else {
                    Some(path.to_string())
                };
                return ParticleEditorEffect::Handled;
            }
            if let Some(path) = path.strip_prefix("close:") {
                if self.open_color.as_deref() == Some(path) {
                    self.open_color = None;
                }
                return ParticleEditorEffect::Handled;
            }
            if path.starts_with("eyedropper:") {
                // Viewport sampling is owned by the mounter; the popover stays open.
                return ParticleEditorEffect::Handled;
            }
            if let Some(rest) = path.strip_prefix("recent:") {
                if let Some((owner, index)) = rest.rsplit_once(':') {
                    if let Ok(index) = index.parse::<usize>() {
                        if let Some(rgb) = self.recent_colors.get(index).copied() {
                            return if self.set_rgb(owner, rgb) {
                                ParticleEditorEffect::Changed
                            } else {
                                ParticleEditorEffect::Rejected("invalid color path".to_string())
                            };
                        }
                    }
                }
                return ParticleEditorEffect::Handled;
            }
            if let Some(path) = path.strip_prefix("hex.commit:") {
                return if self.apply_color_hex(path, text.unwrap_or_default()) {
                    ParticleEditorEffect::Changed
                } else {
                    ParticleEditorEffect::Rejected("invalid hex color".to_string())
                };
            }
            return ParticleEditorEffect::Handled;
        }
        match command {
            "particle_editor.emitter.add" => {
                if self.asset.emitters.len() >= MAX_EMITTERS {
                    return ParticleEditorEffect::Rejected("emitter limit reached".to_string());
                }
                let mut emitter = ParticleEmitter::default();
                emitter.name = format!("emitter_{}", self.asset.emitters.len());
                self.asset.emitters.push(emitter);
                self.selected_emitter = self.asset.emitters.len() - 1;
                self.finish_change();
                ParticleEditorEffect::Changed
            }
            "particle_editor.save" => {
                if !self.dirty {
                    return ParticleEditorEffect::Handled;
                }
                if !self.pending_save_confirm {
                    self.pending_save_confirm = true;
                    return ParticleEditorEffect::ConfirmSaveRequired;
                }
                match crate::particle_assets::overwrite_particle_asset(
                    &self.project_root,
                    &self.relative_path,
                    &self.asset,
                ) {
                    Ok(row) => {
                        self.dirty = false;
                        self.pending_save_confirm = false;
                        ParticleEditorEffect::Saved(row)
                    }
                    Err(error) => ParticleEditorEffect::Rejected(error),
                }
            }
            "particle_editor.save.cancel" => {
                self.pending_save_confirm = false;
                ParticleEditorEffect::Handled
            }
            _ => self.apply_structural_command(command),
        }
    }

    fn apply_structural_command(&mut self, command: &str) -> ParticleEditorEffect {
        if let Some(raw) = command.strip_prefix("particle_editor.emitter.select:") {
            return match raw.parse::<usize>() {
                Ok(index) if index < self.asset.emitters.len() => {
                    self.selected_emitter = index;
                    ParticleEditorEffect::Handled
                }
                _ => ParticleEditorEffect::Rejected("invalid emitter selection".to_string()),
            };
        }
        if let Some(raw) = command.strip_prefix("particle_editor.emitter.duplicate:") {
            let Ok(index) = raw.parse::<usize>() else {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            };
            if self.asset.emitters.len() >= MAX_EMITTERS {
                return ParticleEditorEffect::Rejected("emitter limit reached".to_string());
            }
            let Some(mut copy) = self.asset.emitters.get(index).cloned() else {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            };
            copy.name = format!("{} copy", copy.name).chars().take(48).collect();
            self.asset.emitters.insert(index + 1, copy);
            self.selected_emitter = index + 1;
            self.finish_change();
            return ParticleEditorEffect::Changed;
        }
        if let Some(raw) = command.strip_prefix("particle_editor.emitter.remove:") {
            let Ok(index) = raw.parse::<usize>() else {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            };
            if index >= self.asset.emitters.len() {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            }
            self.asset.emitters.remove(index);
            self.finish_change();
            return ParticleEditorEffect::Changed;
        }
        if let Some(raw) = command.strip_prefix("particle_editor.shape:") {
            let Some((raw_index, slug)) = raw.split_once(':') else {
                return ParticleEditorEffect::Rejected("malformed shape command".to_string());
            };
            let Ok(index) = raw_index.parse::<usize>() else {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            };
            return if self.set_shape(index, slug) {
                self.finish_change();
                ParticleEditorEffect::Changed
            } else {
                ParticleEditorEffect::Rejected("invalid shape".to_string())
            };
        }
        if let Some(raw) = command.strip_prefix("particle_editor.texture.pick:") {
            let Some((raw_index, raw_option)) = raw.split_once(':') else {
                return ParticleEditorEffect::Rejected("malformed texture command".to_string());
            };
            let (Ok(index), Ok(option)) = (raw_index.parse::<usize>(), raw_option.parse::<usize>())
            else {
                return ParticleEditorEffect::Rejected("invalid texture pick".to_string());
            };
            let Some(texture) = self.texture_options.get(option).cloned() else {
                return ParticleEditorEffect::Rejected("invalid texture pick".to_string());
            };
            return match self.emitter_mut(index) {
                Some(emitter) => {
                    emitter.texture = Some(texture);
                    self.finish_change();
                    ParticleEditorEffect::Changed
                }
                None => ParticleEditorEffect::Rejected("invalid emitter".to_string()),
            };
        }
        if let Some(raw) = command.strip_prefix("particle_editor.curve.add:") {
            let Some((raw_index, curve)) = raw.split_once(':') else {
                return ParticleEditorEffect::Rejected("malformed curve command".to_string());
            };
            let Ok(index) = raw_index.parse::<usize>() else {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            };
            return match (curve, self.emitter_mut(index)) {
                ("size", Some(emitter)) => {
                    let key = next_number_key(&emitter.size.keys);
                    emitter.size.keys.push(key);
                    emitter.size.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
                    self.finish_change();
                    ParticleEditorEffect::Changed
                }
                ("opacity", Some(emitter)) => {
                    let key = next_number_key(&emitter.opacity.keys);
                    emitter.opacity.keys.push(key);
                    emitter.opacity.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
                    self.finish_change();
                    ParticleEditorEffect::Changed
                }
                _ => ParticleEditorEffect::Rejected("invalid curve".to_string()),
            };
        }
        if let Some(raw) = command.strip_prefix("particle_editor.curve.remove:") {
            let parts: Vec<&str> = raw.split(':').collect();
            if parts.len() != 3 {
                return ParticleEditorEffect::Rejected("malformed curve command".to_string());
            }
            let (Ok(index), Ok(key_index)) = (parts[0].parse::<usize>(), parts[2].parse::<usize>())
            else {
                return ParticleEditorEffect::Rejected("invalid curve key".to_string());
            };
            let emitter = match self.emitter_mut(index) {
                Some(emitter) => emitter,
                None => return ParticleEditorEffect::Rejected("invalid emitter".to_string()),
            };
            let removed = match parts[1] {
                "size" if key_index < emitter.size.keys.len() => {
                    emitter.size.keys.remove(key_index);
                    true
                }
                "opacity" if key_index < emitter.opacity.keys.len() => {
                    emitter.opacity.keys.remove(key_index);
                    true
                }
                _ => false,
            };
            return if removed {
                self.finish_change();
                ParticleEditorEffect::Changed
            } else {
                ParticleEditorEffect::Rejected("invalid curve key".to_string())
            };
        }
        if let Some(raw) = command.strip_prefix("particle_editor.gradient.add:") {
            let Ok(index) = raw.parse::<usize>() else {
                return ParticleEditorEffect::Rejected("invalid emitter".to_string());
            };
            return match self.emitter_mut(index) {
                Some(emitter) => {
                    let key = next_color_key(&emitter.color.keys);
                    emitter.color.keys.push(key);
                    emitter.color.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
                    self.finish_change();
                    ParticleEditorEffect::Changed
                }
                None => ParticleEditorEffect::Rejected("invalid emitter".to_string()),
            };
        }
        if let Some(raw) = command.strip_prefix("particle_editor.gradient.remove:") {
            let Some((raw_index, raw_key)) = raw.split_once(':') else {
                return ParticleEditorEffect::Rejected("malformed gradient command".to_string());
            };
            let (Ok(index), Ok(key_index)) = (raw_index.parse::<usize>(), raw_key.parse::<usize>())
            else {
                return ParticleEditorEffect::Rejected("invalid gradient key".to_string());
            };
            return match self.emitter_mut(index) {
                Some(emitter) if key_index < emitter.color.keys.len() => {
                    emitter.color.keys.remove(key_index);
                    self.finish_change();
                    ParticleEditorEffect::Changed
                }
                _ => ParticleEditorEffect::Rejected("invalid gradient key".to_string()),
            };
        }
        ParticleEditorEffect::Rejected(format!("unknown particle editor command: {command}"))
    }

    fn set_shape(&mut self, index: usize, slug: &str) -> bool {
        let Some(emitter) = self.emitter_mut(index) else {
            return false;
        };
        let radius = match &emitter.shape {
            EmissionShape::Sphere { radius }
            | EmissionShape::Cone { radius, .. }
            | EmissionShape::Disc { radius, .. } => *radius,
            EmissionShape::Point | EmissionShape::Box { .. } => 0.25,
        };
        let height = match &emitter.shape {
            EmissionShape::Cone { height, .. } => *height,
            _ => 1.0,
        };
        let inner = match &emitter.shape {
            EmissionShape::Disc { inner, .. } => *inner,
            _ => 0.0,
        };
        let half_extents = match &emitter.shape {
            EmissionShape::Box { half_extents } => *half_extents,
            _ => [0.25, 0.25, 0.25],
        };
        emitter.shape = match slug {
            "point" => EmissionShape::Point,
            "sphere" => EmissionShape::Sphere { radius },
            "box" => EmissionShape::Box { half_extents },
            "cone" => EmissionShape::Cone { radius, height },
            "disc" => EmissionShape::Disc { radius, inner },
            _ => return false,
        };
        true
    }

    fn color_rgb(&self, path: &str) -> Option<[u8; 3]> {
        let (emitter_index, key_index) = parse_color_path(path)?;
        let color = self
            .asset
            .emitters
            .get(emitter_index)?
            .color
            .keys
            .get(key_index)?
            .color;
        Some([color[0], color[1], color[2]])
    }

    fn set_rgb(&mut self, path: &str, rgb: [u8; 3]) -> bool {
        let Some((emitter_index, key_index)) = parse_color_path(path) else {
            return false;
        };
        let Some(emitter) = self.emitter_mut(emitter_index) else {
            return false;
        };
        let Some(key) = emitter.color.keys.get_mut(key_index) else {
            return false;
        };
        key.color[0] = rgb[0];
        key.color[1] = rgb[1];
        key.color[2] = rgb[2];
        self.remember_color(rgb);
        self.finish_change();
        true
    }

    fn remember_color(&mut self, rgb: [u8; 3]) {
        self.recent_colors.retain(|existing| *existing != rgb);
        self.recent_colors.insert(0, rgb);
        self.recent_colors.truncate(8);
    }

    fn set_text_value(&mut self, path: &str, value: &str) -> bool {
        match path {
            "name" => {
                self.asset.name = value.trim().to_string();
                true
            }
            _ => {
                let parts: Vec<&str> = path.split('.').collect();
                if parts.len() == 3 && parts[0] == "emitter" {
                    let Ok(index) = parts[1].parse::<usize>() else {
                        return false;
                    };
                    let Some(emitter) = self.emitter_mut(index) else {
                        return false;
                    };
                    match parts[2] {
                        "name" => {
                            emitter.name = value.trim().to_string();
                            return true;
                        }
                        "texture" => {
                            let trimmed = value.trim();
                            emitter.texture = (!trimmed.is_empty()).then(|| trimmed.to_string());
                            return true;
                        }
                        _ => return false,
                    }
                }
                false
            }
        }
    }

    fn set_bool(&mut self, path: &str, value: bool) -> bool {
        let parts: Vec<&str> = path.split('.').collect();
        if parts.len() != 3 || parts[0] != "emitter" {
            return false;
        }
        let Ok(index) = parts[1].parse::<usize>() else {
            return false;
        };
        let Some(emitter) = self.emitter_mut(index) else {
            return false;
        };
        match parts[2] {
            "enabled" => emitter.enabled = value,
            "wind_affects_drag" => emitter.wind_affects_drag = value,
            "flipbook_enabled" => {
                if value && emitter.flipbook.is_none() {
                    emitter.flipbook = Some(Flipbook::default());
                } else if !value {
                    emitter.flipbook = None;
                }
            }
            "flipbook_start_random" => {
                if let Some(flipbook) = &mut emitter.flipbook {
                    flipbook.start_random = value;
                } else {
                    return false;
                }
            }
            "collision_enabled" => {
                if value && emitter.collision.is_none() {
                    emitter.collision = Some(ParticleCollision::default());
                } else if !value {
                    emitter.collision = None;
                }
            }
            "collision_kill" => {
                if let Some(collision) = &mut emitter.collision {
                    collision.kill = value;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    fn set_number(&mut self, path: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        match path {
            "budget.max_particles" => {
                self.asset.budget.max_particles = unsigned(value);
                return true;
            }
            "budget.max_sprites" => {
                self.asset.budget.max_sprites = unsigned(value);
                return true;
            }
            _ => {}
        }
        let parts: Vec<&str> = path.split('.').collect();
        if parts.len() < 3 || parts[0] != "emitter" {
            return false;
        }
        let Ok(index) = parts[1].parse::<usize>() else {
            return false;
        };
        let Some(emitter) = self.emitter_mut(index) else {
            return false;
        };
        match parts[2] {
            "rate" if parts.len() == 3 => emitter.rate = value,
            "burst" if parts.len() == 3 => emitter.burst = unsigned(value),
            "max_particles" if parts.len() == 3 => emitter.max_particles = unsigned(value),
            "lifetime_min" if parts.len() == 3 => emitter.lifetime[0] = value,
            "lifetime_max" if parts.len() == 3 => emitter.lifetime[1] = value,
            "speed_min" if parts.len() == 3 => emitter.speed[0] = value,
            "speed_max" if parts.len() == 3 => emitter.speed[1] = value,
            "spread_x" if parts.len() == 3 => emitter.spread[0] = value,
            "spread_y" if parts.len() == 3 => emitter.spread[1] = value,
            "direction_x" if parts.len() == 3 => emitter.direction[0] = value.clamp(-1.0, 1.0),
            "direction_y" if parts.len() == 3 => emitter.direction[1] = value.clamp(-1.0, 1.0),
            "direction_z" if parts.len() == 3 => emitter.direction[2] = value.clamp(-1.0, 1.0),
            "gravity_x" if parts.len() == 3 => emitter.gravity[0] = value,
            "gravity_y" if parts.len() == 3 => emitter.gravity[1] = value,
            "gravity_z" if parts.len() == 3 => emitter.gravity[2] = value,
            "drag" if parts.len() == 3 => emitter.drag = value,
            "shape_radius" if parts.len() == 3 => match &mut emitter.shape {
                EmissionShape::Sphere { radius }
                | EmissionShape::Cone { radius, .. }
                | EmissionShape::Disc { radius, .. } => *radius = value,
                _ => return false,
            },
            "shape_height" if parts.len() == 3 => match &mut emitter.shape {
                EmissionShape::Cone { height, .. } => *height = value,
                _ => return false,
            },
            "shape_inner" if parts.len() == 3 => match &mut emitter.shape {
                EmissionShape::Disc { inner, .. } => *inner = value,
                _ => return false,
            },
            "shape_half_x" if parts.len() == 3 => match &mut emitter.shape {
                EmissionShape::Box { half_extents } => half_extents[0] = value,
                _ => return false,
            },
            "shape_half_y" if parts.len() == 3 => match &mut emitter.shape {
                EmissionShape::Box { half_extents } => half_extents[1] = value,
                _ => return false,
            },
            "shape_half_z" if parts.len() == 3 => match &mut emitter.shape {
                EmissionShape::Box { half_extents } => half_extents[2] = value,
                _ => return false,
            },
            "size" | "opacity" if parts.len() == 5 => {
                let Ok(key_index) = parts[3].parse::<usize>() else {
                    return false;
                };
                let curve = if parts[2] == "size" {
                    &mut emitter.size.keys
                } else {
                    &mut emitter.opacity.keys
                };
                let Some(key) = curve.get_mut(key_index) else {
                    return false;
                };
                match parts[4] {
                    "t" => key.t = value,
                    "value" => key.value = value,
                    _ => return false,
                }
            }
            "color" if parts.len() == 5 => {
                let Ok(key_index) = parts[3].parse::<usize>() else {
                    return false;
                };
                let Some(key) = emitter.color.keys.get_mut(key_index) else {
                    return false;
                };
                match parts[4] {
                    "t" => key.t = value,
                    "alpha" => key.color[3] = value.round().clamp(0.0, 255.0) as u8,
                    _ => return false,
                }
            }
            "flipbook_columns" if parts.len() == 3 => {
                let Some(flipbook) = &mut emitter.flipbook else {
                    return false;
                };
                flipbook.columns = unsigned(value).max(1);
            }
            "flipbook_rows" if parts.len() == 3 => {
                let Some(flipbook) = &mut emitter.flipbook else {
                    return false;
                };
                flipbook.rows = unsigned(value).max(1);
            }
            "flipbook_fps" if parts.len() == 3 => {
                let Some(flipbook) = &mut emitter.flipbook else {
                    return false;
                };
                flipbook.fps = value;
            }
            "collision_ground_y" if parts.len() == 3 => {
                let Some(collision) = &mut emitter.collision else {
                    return false;
                };
                collision.ground_y = value;
            }
            "collision_bounce" if parts.len() == 3 => {
                let Some(collision) = &mut emitter.collision else {
                    return false;
                };
                collision.bounce = value;
            }
            _ => return false,
        }
        true
    }

    fn get_number(&self, path: &str) -> Option<f32> {
        match path {
            "budget.max_particles" => return Some(self.asset.budget.max_particles as f32),
            "budget.max_sprites" => return Some(self.asset.budget.max_sprites as f32),
            _ => {}
        }
        let parts: Vec<&str> = path.split('.').collect();
        if parts.len() < 3 || parts[0] != "emitter" {
            return None;
        }
        let emitter = self.asset.emitters.get(parts[1].parse::<usize>().ok()?)?;
        match parts[2] {
            "rate" => Some(emitter.rate),
            "burst" => Some(emitter.burst as f32),
            "max_particles" => Some(emitter.max_particles as f32),
            "lifetime_min" => Some(emitter.lifetime[0]),
            "lifetime_max" => Some(emitter.lifetime[1]),
            "speed_min" => Some(emitter.speed[0]),
            "speed_max" => Some(emitter.speed[1]),
            "spread_x" => Some(emitter.spread[0]),
            "spread_y" => Some(emitter.spread[1]),
            "direction_x" => Some(emitter.direction[0]),
            "direction_y" => Some(emitter.direction[1]),
            "direction_z" => Some(emitter.direction[2]),
            "gravity_x" => Some(emitter.gravity[0]),
            "gravity_y" => Some(emitter.gravity[1]),
            "gravity_z" => Some(emitter.gravity[2]),
            "drag" => Some(emitter.drag),
            "shape_radius" => match &emitter.shape {
                EmissionShape::Sphere { radius }
                | EmissionShape::Cone { radius, .. }
                | EmissionShape::Disc { radius, .. } => Some(*radius),
                _ => None,
            },
            "shape_height" => match &emitter.shape {
                EmissionShape::Cone { height, .. } => Some(*height),
                _ => None,
            },
            "shape_inner" => match &emitter.shape {
                EmissionShape::Disc { inner, .. } => Some(*inner),
                _ => None,
            },
            "shape_half_x" => match &emitter.shape {
                EmissionShape::Box { half_extents } => Some(half_extents[0]),
                _ => None,
            },
            "shape_half_y" => match &emitter.shape {
                EmissionShape::Box { half_extents } => Some(half_extents[1]),
                _ => None,
            },
            "shape_half_z" => match &emitter.shape {
                EmissionShape::Box { half_extents } => Some(half_extents[2]),
                _ => None,
            },
            "size" | "opacity" if parts.len() == 5 => {
                let key_index = parts[3].parse::<usize>().ok()?;
                let keys = if parts[2] == "size" {
                    &emitter.size.keys
                } else {
                    &emitter.opacity.keys
                };
                let key = keys.get(key_index)?;
                match parts[4] {
                    "t" => Some(key.t),
                    "value" => Some(key.value),
                    _ => None,
                }
            }
            "color" if parts.len() == 5 => {
                let key = emitter.color.keys.get(parts[3].parse::<usize>().ok()?)?;
                match parts[4] {
                    "t" => Some(key.t),
                    "alpha" => Some(key.color[3] as f32),
                    _ => None,
                }
            }
            "flipbook_columns" => Some(emitter.flipbook?.columns as f32),
            "flipbook_rows" => Some(emitter.flipbook?.rows as f32),
            "flipbook_fps" => Some(emitter.flipbook?.fps),
            "collision_ground_y" => Some(emitter.collision?.ground_y),
            "collision_bounce" => Some(emitter.collision?.bounce),
            _ => None,
        }
    }

    fn reset_number(&mut self, path: &str) -> bool {
        let value = match path {
            "budget.max_particles" => 4096.0,
            "budget.max_sprites" => 4096.0,
            _ => {
                let default = ParticleEmitter::default();
                let field = path.rsplit('.').next().unwrap_or_default();
                match field {
                    "rate" => default.rate,
                    "burst" => default.burst as f32,
                    "max_particles" => default.max_particles as f32,
                    "lifetime_min" => default.lifetime[0],
                    "lifetime_max" => default.lifetime[1],
                    "speed_min" => default.speed[0],
                    "speed_max" => default.speed[1],
                    "spread_x" => default.spread[0],
                    "spread_y" => default.spread[1],
                    "direction_x" => default.direction[0],
                    "direction_y" => default.direction[1],
                    "direction_z" => default.direction[2],
                    "gravity_x" => default.gravity[0],
                    "gravity_y" => default.gravity[1],
                    "gravity_z" => default.gravity[2],
                    "drag" => default.drag,
                    "shape_radius" => 0.25,
                    "shape_height" => 1.0,
                    "shape_inner" => 0.0,
                    "shape_half_x" | "shape_half_y" | "shape_half_z" => 0.25,
                    "t" => 0.0,
                    "value" => 1.0,
                    "alpha" => 255.0,
                    "flipbook_columns" => 1.0,
                    "flipbook_rows" => 1.0,
                    "flipbook_fps" => 12.0,
                    "collision_ground_y" => 0.0,
                    "collision_bounce" => 0.3,
                    _ => return false,
                }
            }
        };
        self.set_number(path, value)
    }
}

fn normalize_relative_path(relative_path: &str) -> Result<String, String> {
    let mut relative = relative_path.trim().replace('\\', "/");
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest.to_string();
    }
    if let Some(rest) = relative.strip_prefix("assets/") {
        relative = rest.to_string();
    }
    let valid = relative.starts_with("particles/")
        && relative.ends_with(".rafparticle")
        && !relative
            .split('/')
            .any(|segment| segment == ".." || segment.is_empty());
    if !valid {
        return Err(format!(
            "particle asset path must be particles/<stem>.rafparticle, got {relative_path}"
        ));
    }
    Ok(relative)
}

fn parse_color_path(path: &str) -> Option<(usize, usize)> {
    let parts: Vec<&str> = path.split('.').collect();
    if parts.len() != 5 || parts[0] != "emitter" || parts[2] != "color" || parts[4] != "rgb" {
        return None;
    }
    Some((parts[1].parse().ok()?, parts[3].parse().ok()?))
}

fn parse_hex_color(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().trim_start_matches('#');
    if digits.len() != 6 && digits.len() != 8 {
        return None;
    }
    let parse = |range: std::ops::Range<usize>| u8::from_str_radix(&digits[range], 16).ok();
    Some([parse(0..2)?, parse(2..4)?, parse(4..6)?])
}

fn parse_bool(text: &str) -> bool {
    matches!(text.trim(), "true" | "1" | "yes" | "on")
}

fn unsigned(value: f32) -> u32 {
    value.round().clamp(0.0, 1_000_000.0) as u32
}

fn next_number_key(keys: &[NumberKey]) -> NumberKey {
    match keys.last() {
        Some(last) => NumberKey {
            t: ((last.t + 1.0) / 2.0).clamp(0.0, 1.0),
            value: last.value,
        },
        None => NumberKey { t: 0.0, value: 1.0 },
    }
}

fn next_color_key(keys: &[ColorKey]) -> ColorKey {
    match keys.last() {
        Some(last) => ColorKey {
            t: ((last.t + 1.0) / 2.0).clamp(0.0, 1.0),
            color: last.color,
        },
        None => ColorKey {
            t: 0.0,
            color: [255, 255, 255, 255],
        },
    }
}

fn default_step(path: &str) -> f32 {
    if path.ends_with(".t") {
        0.05
    } else if path.ends_with("alpha") {
        1.0
    } else if path.contains("lifetime") {
        0.05
    } else if path.contains("speed") || path.contains("gravity") || path.contains("ground_y") {
        0.1
    } else if path.contains("direction")
        || path.contains("drag")
        || path.contains("shape")
        || path.contains("bounce")
    {
        0.05
    } else if path.contains("max_particles") || path.contains("max_sprites") {
        50.0
    } else if path.contains("flipbook_columns")
        || path.contains("flipbook_rows")
        || path.contains("burst")
    {
        1.0
    } else if path.contains("flipbook_fps") {
        0.5
    } else if path.contains("spread") || path.contains("rate") {
        1.0
    } else {
        0.1
    }
}
