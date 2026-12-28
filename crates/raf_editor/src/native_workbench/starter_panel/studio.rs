//! Transient per-session controls. Ordinary look changes only replace uniforms.
use super::*;
use raf_core::environment::{environment_property, EnvironmentPropertyKind, EnvironmentSettings};
use raf_core::scene::{MaterialAsset, MaterialRef, SceneLight, SceneNodeId};
use raf_ui::UiAction;
use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Styles,
    Light,
    Effects,
    Materials,
}

pub(super) struct Studio {
    pub standalone: bool,
    pub tab: Tab,
    pub choice: graphics::Selection,
    pub original: EnvironmentSettings,
    pub env: EnvironmentSettings,
    pub edits: Map<String, Value>,
    pub keep_time: bool,
    pub compare: bool,
    pub conflict: bool,
    pub rig: usize,
    pub cast: bool,
    pub target: Option<SceneNodeId>,
    pub material: Option<MaterialAsset>,
    pub applied_material: bool,
    pub surface: Option<&'static str>,
    pub gpu: Option<f32>,
    pub limited: bool,
    measured: Option<Instant>,
    source: Option<MaterialRef>,
    uuid: Option<uuid::Uuid>,
    pub model: Option<Box<SceneGraph>>,
    revision: u64,
    rig_origin: glam::Vec3,
}

impl Studio {
    pub(super) fn new(
        scene: &SceneGraph,
        selected: &[SceneNodeId],
        standalone: bool,
        choice: graphics::Selection,
    ) -> Self {
        let target = selected.first().copied().filter(|&id| {
            scene.get(id).is_some_and(|n| {
                !n.is_folder
                    && n.material.as_ref().is_none_or(|m| m.path.is_none())
                    && (n.primitive != raf_core::scene::Primitive::Empty
                        || n.mesh_asset.is_some()
                        || n.editable_mesh.is_some())
            })
        });
        let node = target.and_then(|id| scene.get(id));
        let source = node.and_then(|n| n.material.clone());
        let env = scene.environment().clone();
        let rig_origin = selected
            .first()
            .and_then(|&id| {
                scene
                    .get(id)
                    .map(|_| scene.world_matrix(id).w_axis.truncate())
            })
            .unwrap_or_default();
        Self {
            standalone,
            tab: Tab::Styles,
            choice,
            original: env.clone(),
            env,
            edits: Map::new(),
            keep_time: false,
            compare: false,
            conflict: false,
            rig: 0,
            cast: false,
            target,
            material: node.map(|n| {
                if let Some(m) = &source {
                    return m.asset.clone();
                }
                // Promoting a legacy primitive must preserve its visible texture and tint.
                let c = n.color;
                let [r, g, b] = [c.r, c.g, c.b]
                    .map(|v| raf_render::post_process::srgb_to_linear(v as f32 / 255.));
                let mut m = MaterialAsset {
                    albedo: [r, g, b, c.a as f32 / 255.],
                    base_color_texture: n.base_color_texture.clone(),
                    ..Default::default()
                };
                if c.a < 255 {
                    m.alpha_mode = raf_core::scene::MaterialAlphaMode::Blend;
                }
                m
            }),
            applied_material: false,
            surface: None,
            gpu: None,
            limited: false,
            measured: None,
            source,
            uuid: node.map(|n| n.uuid),
            model: None,
            revision: scene.document_revision(),
            rig_origin,
        }
    }
    fn rebuild(&mut self) {
        let Ok(resolved) = self.choice.resolve(&self.original) else {
            self.conflict = true;
            return;
        };
        let mut base = resolved.unwrap_or_else(|| self.original.clone());
        if self.keep_time {
            base.clock = self.original.clock.clone();
            base.cycle = self.original.cycle.clone();
            base.sun.control = self.original.sun.control;
            base.sun.azimuth = self.original.sun.azimuth;
            base.sun.elevation = self.original.sun.elevation;
        }
        if self.edits.is_empty() {
            self.env = base;
            self.conflict = false;
            return;
        }
        match base.patched(&self.edits) {
            Ok(next) => {
                self.env = next;
                self.conflict = false;
            }
            Err(_) => self.conflict = true,
        }
    }
    fn apply_material(&self, scene: &mut SceneGraph) {
        if let (true, Some(id), Some(asset)) = (self.applied_material, self.target, &self.material)
        {
            if let Some(node) = scene.get_mut(id).filter(|n| Some(n.uuid) == self.uuid) {
                node.material = Some(MaterialRef::inline(asset.clone()));
            }
        }
    }
    fn apply_rig(&self, scene: &mut SceneGraph, lang: raf_core::Language) {
        let lights: &[([f32; 3], [u8; 3], f32, f32)] = match self.rig {
            1 => &[
                ([-3., 4., 0.], [255, 248, 235], 2.5, 9.),
                ([3., 4., 0.], [230, 245, 255], 2.5, 9.),
            ],
            2 => &[
                ([-3., 3., 3.], [255, 225, 202], 3., 8.),
                ([3., 2., 2.], [195, 224, 255], 1.4, 8.),
                ([0., 4., -3.], [255, 255, 255], 2., 9.),
            ],
            3 => &[
                ([-4., 4., 0.], [255, 162, 82], 3.2, 10.),
                ([4., 4., 0.], [130, 169, 255], 2., 9.),
            ],
            _ => return,
        };
        let name = raf_core::i18n::t("studio.lamp", lang);
        for (i, &(pos, color, intensity, range)) in lights.iter().enumerate() {
            let id = scene.add_root(&format!("{name} {}", i + 1));
            if let Some(node) = scene.get_mut(id) {
                node.position = self.rig_origin + glam::Vec3::from_array(pos);
                node.light = Some(SceneLight {
                    color,
                    intensity,
                    range,
                    casts_shadows: self.cast && i == 0,
                    ..Default::default()
                });
            }
        }
    }
    fn stage_objects(&mut self, scene: &SceneGraph, lang: raf_core::Language, rebuild: bool) {
        if self.rig == 0 && !self.applied_material {
            self.model = None;
            return;
        }
        if self.revision != scene.document_revision() {
            self.conflict = true;
            self.model = None;
            return;
        }
        let mut model = if rebuild {
            self.model = None;
            None
        } else {
            self.model.take()
        };
        if model.is_none() {
            let mut copy = Box::new(scene.clone());
            self.apply_rig(&mut copy, lang);
            model = Some(copy);
        }
        if let Some(next) = &mut model {
            self.apply_material(next);
        }
        self.model = model;
    }
    fn set_property(&mut self, key: &str, v: Value) {
        let Some(def) = environment_property(key).ok() else {
            return;
        };
        let value = match def.kind {
            EnvironmentPropertyKind::Bool if v.is_boolean() => v,
            EnvironmentPropertyKind::Number {
                min,
                max,
                display_scale,
                ..
            } if v.is_number() => {
                let n = (v.as_f64().unwrap() as f32 / display_scale).clamp(min, max);
                json!(n as f64)
            }
            _ => return,
        };
        if matches!(key, "sun.elevation" | "sun.azimuth") {
            if self.keep_time {
                return;
            }
            self.edits.insert("sun.control".into(), json!("manual"));
            self.edits.insert("cycle.enabled".into(), json!(false));
            self.edits.insert("clock.running".into(), json!(false));
        }
        self.edits.insert(key.to_owned(), value);
        self.edits
            .insert("technology".into(), json!("optimized_improved"));
        self.edits.insert("mode".into(), json!("scene"));
        self.rebuild();
    }
}

impl NativeGameWorkbench {
    pub(crate) fn studio_environment(&self) -> Option<&EnvironmentSettings> {
        let studio = self
            .starter
            .as_ref()
            .filter(|p| p.session == self.active_session_id())?
            .studio
            .as_ref()?;
        Some(if studio.compare {
            &studio.original
        } else {
            &studio.env
        })
    }
    pub(crate) fn studio_scene(&self, scene: &SceneGraph) -> Option<&SceneGraph> {
        let s = self
            .starter
            .as_ref()
            .filter(|p| p.session == self.active_session_id())?
            .studio
            .as_ref()?;
        (!s.compare && s.revision == scene.document_revision())
            .then(|| s.model.as_deref())
            .flatten()
    }
    pub(crate) fn studio_release(&mut self, input: &raf_core::input::InputSnapshot) {
        if !input.window_focused || !input.button_down(raf_core::input::PointerButton::Primary) {
            if let Some(s) = self
                .starter
                .as_mut()
                .and_then(|p| p.studio.as_mut())
                .filter(|s| s.compare)
            {
                s.compare = false;
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
            }
        }
    }
    pub(crate) fn studio_metrics(
        &mut self,
        metrics: raf_render::api_graphic_basic::EditorCompositorMetrics,
    ) {
        let Some(s) = self.starter.as_mut().and_then(|p| p.studio.as_mut()) else {
            return;
        };
        if s.measured
            .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        s.measured = Some(Instant::now());
        let limited =
            metrics.shadow_budget_denied || metrics.shadows_unsupported || metrics.effect_denied;
        let gpu = metrics.gpu_ns.map(|n| (n as f32 / 100000.).round() / 10.);
        if limited != s.limited || gpu != s.gpu {
            s.limited = limited;
            s.gpu = gpu;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
        }
    }
    pub(crate) fn cancel_studio(&mut self) {
        if let Some(p) = self.starter.as_mut() {
            if p.studio.take().is_some_and(|s| s.standalone) {
                self.starter = None;
            } else {
                p.page = Page::Main;
            }
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
        }
    }
    pub(crate) fn commit_studio(
        &mut self,
        runtime: &mut NativeEditorRuntime,
        scene: &mut SceneGraph,
    ) {
        let session = self.active_session_id();
        let Some(panel) = self.starter.as_mut().filter(|p| p.session == session) else {
            return;
        };
        let Some(s) = panel.studio.as_mut() else {
            return;
        };
        let changed_material = s.applied_material
            && s.target
                .and_then(|id| scene.get(id))
                .is_none_or(|n| Some(n.uuid) != s.uuid || n.material != s.source);
        if ((s.applied_material || s.rig != 0) && s.revision != scene.document_revision())
            || changed_material
            || scene.environment() != &s.original
            || s.conflict
        {
            s.conflict = true;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
            return;
        }
        if s.env != s.original || s.applied_material || s.rig != 0 {
            let lang = self.agent_panel.borrow().language;
            s.model = None;
            runtime.mutate_scene(scene, |scene| {
                if s.env != s.original {
                    scene.set_environment(s.env.clone());
                }
                s.apply_material(scene);
                s.apply_rig(scene, lang);
            });
        }
        panel.graphics = s.choice;
        self.cancel_studio();
    }
}
impl NativeGameWorkbench {
    pub(crate) fn studio_action(
        &mut self,
        action: &UiAction,
        scene: &SceneGraph,
        selected: &[SceneNodeId],
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        let (name, value) = match action {
            UiAction::Command { name } => (name.as_str(), None),
            UiAction::SetRange { key, value } if key.starts_with("studio.") => {
                (key.as_str(), Some(json!(*value)))
            }
            UiAction::SetToggle { key, value } if key.starts_with("studio.") => {
                (key.as_str(), Some(json!(*value)))
            }
            _ => return false,
        };
        if matches!(name, "starter.graphics" | "starter.quality" | "studio.open") {
            let standalone = self
                .starter
                .as_ref()
                .is_none_or(|p| p.session != self.active_session_id());
            if standalone {
                self.mount_starter(true, false);
            }
            if let Some(p) = self.starter.as_mut() {
                if p.studio.is_none() {
                    p.studio = Some(Studio::new(scene, selected, standalone, p.graphics));
                }
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
            }
            return true;
        }
        let Some(key) = name.strip_prefix("studio.") else {
            return false;
        };
        let session = self.active_session_id();
        let Some(s) = self
            .starter
            .as_mut()
            .filter(|p| p.session == session)
            .and_then(|p| p.studio.as_mut())
        else {
            return false;
        };
        let lang = self.agent_panel.borrow().language;
        match key {
            "cancel" => {
                self.cancel_studio();
                return true;
            }
            "done" => intents.push(NativeWorkbenchIntent::Command("studio.commit".into())),
            "compare" => s.compare = true,
            "restore" => {
                let tab = s.tab;
                *s = Studio::new(scene, selected, s.standalone, Default::default());
                s.tab = tab;
            }
            "cast" => {
                s.cast = !s.cast;
                s.stage_objects(scene, lang, true)
            }
            "styles" => s.tab = Tab::Styles,
            "light" => s.tab = Tab::Light,
            "effects" => s.tab = Tab::Effects,
            "materials" => s.tab = Tab::Materials,
            "keep_time" => {
                s.keep_time = !s.keep_time;
                for path in [
                    "sun.azimuth",
                    "sun.elevation",
                    "sun.control",
                    "cycle.enabled",
                    "clock.running",
                ] {
                    s.edits.remove(path);
                }
                s.rebuild()
            }
            _ => {
                let Some((kind, field)) = key.split_once('.') else {
                    return false;
                };
                let index = field.parse::<usize>().unwrap_or(usize::MAX);
                match kind {
                    "look" if s.choice.pick(index) => {
                        s.edits.clear();
                        s.rebuild()
                    }
                    "quality" if index < graphics::QUALITY.len() => {
                        s.choice.quality = index;
                        for k in [
                            "shadows.resolution",
                            "near_cascade",
                            "temporal",
                            "edge_filter",
                            "shadows.soft_filter",
                            "ssao",
                            "screen_gi",
                            "volumetric_fog",
                            "auto_exposure",
                            "planar_reflections",
                            "sky.cloud_cover",
                            "bloom",
                        ] {
                            s.edits.remove(k);
                        }
                        if index == 0 && s.cast {
                            s.cast = false;
                            s.stage_objects(scene, lang, true);
                        }
                        if s.choice.selected() {
                            s.rebuild()
                        } else {
                            s.edits.insert(
                                "shadows.resolution".into(),
                                json!([256, 512, 1024, 1024][index]),
                            );
                            for (key, on) in [
                                ("near_cascade", index >= 2),
                                ("temporal", index == 3),
                                ("edge_filter", index > 0),
                                ("shadows.soft_filter", index > 0),
                            ] {
                                s.edits.insert(key.into(), json!(on));
                            }
                            if index == 0 {
                                for k in [
                                    "ssao",
                                    "screen_gi",
                                    "volumetric_fog",
                                    "auto_exposure",
                                    "planar_reflections",
                                ] {
                                    s.edits.insert(k.into(), json!(false));
                                }
                                s.edits.insert("bloom".into(), json!(0));
                                s.edits.insert("sky.cloud_cover".into(), json!(0));
                            }
                            s.set_property("near_cascade", json!(index >= 2));
                        }
                    }
                    "res" if matches!(index, 256 | 512 | 1024) => {
                        s.set_property("shadows.resolution", json!(index))
                    }
                    "env" => {
                        if let Some(v) = value {
                            s.set_property(field, v)
                        }
                    }
                    "rig" if index < 4 => {
                        s.rig = index;
                        s.stage_objects(scene, lang, true)
                    }
                    "surface" | "factor" => {
                        let Some(m) = s.material.as_mut() else {
                            return true;
                        };
                        if kind == "surface" {
                            let Some(slug) = ["glass", "metal", "matte", "glow"]
                                .into_iter()
                                .find(|k| *k == field)
                            else {
                                return true;
                            };
                            m.apply_surface_look(slug);
                            s.surface = Some(slug);
                            if slug == "glass" {
                                s.edits.insert("thin_glass".into(), json!(true));
                                s.set_property("sky_reflections", json!(true));
                            } else if slug == "glow" {
                                s.edits.insert("filmic".into(), json!(true));
                                s.set_property("bloom", json!(0.22));
                            }
                        } else if let Some(n) = value.and_then(|v| v.as_f64()) {
                            if m.set_parameter(field, n as f32).is_err() {
                                return true;
                            }
                            s.surface = None;
                        }
                        s.applied_material = true;
                        s.stage_objects(scene, lang, false);
                    }
                    _ => return false,
                }
            }
        }
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
        true
    }
}
