use super::*;
use raf_core::scene::animation::{ContactGoal, ImpactPose, PoseContact};
use std::collections::HashSet;
use std::path::Path;

mod bones;

const TEXT_PREFIX: &str = "animations.rig-value.";

#[derive(Clone, Copy)]
enum Section {
    Blend,
    Layer,
    Ik(Option<usize>),
    Face,
    Bones,
    Drivers,
    Mask,
    Impact,
}

#[derive(Default)]
pub(super) struct RigControls {
    section: Option<Section>,
    fields: [String; 8],
    revision: u32,
    looping: bool,
    additive: bool,
}

impl RigControls {
    pub(super) fn text(&mut self, key: &str, value: &str) -> bool {
        let Some(slot) = key
            .strip_prefix(TEXT_PREFIX)
            .and_then(|rest| rest.strip_prefix(&format!("{}.", self.revision)))
            .and_then(|index| index.parse::<usize>().ok())
        else {
            return false;
        };
        if let Some(field) = self.fields.get_mut(slot) {
            *field = value.into();
        }
        true
    }

    fn open(&mut self, section: Section, fields: impl IntoIterator<Item = String>) {
        self.section = Some(section);
        let mut fields = fields.into_iter();
        self.fields = std::array::from_fn(|_| fields.next().unwrap_or_default());
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn close(&mut self) {
        self.section = None;
    }

    fn input(&self, index: usize, key: &'static str, width: f32) -> UiNode {
        let id = format!("{TEXT_PREFIX}{}.{index}", self.revision);
        row(&format!("{id}.field"))
            .with_child(
                UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                    .with_text_key(key)
                    .with_layout(UiLayout::fit_content()),
            )
            .with_child(
                UiNode::text_input(
                    &id,
                    raf_ui::UiTextInput {
                        value_key: id.clone(),
                        placeholder_key: None,
                        max_length: 2048,
                        multiline: false,
                        password: false,
                        submit_command: Some("animations.rig.save".into()),
                    },
                )
                .with_text_value(&self.fields[index])
                .with_accessibility_label_key(key)
                .with_layout(UiLayout::fixed(width, 24.0)),
            )
    }
}

impl AnimationPanel {
    pub(super) fn rig_action(
        &mut self,
        action: &str,
        project: Option<&Path>,
        scene: &SceneGraph,
        owner: Option<SceneNodeId>,
    ) -> Result<(), String> {
        let asset = self.asset.as_ref().ok_or("Open an animation asset")?;
        let controls = &mut self.rig_controls;
        let layer = asset.rig.layers.get(self.layer);
        match action {
            "blend" => {
                let layer = layer.ok_or("Select an animation layer")?;
                controls.open(
                    Section::Blend,
                    [
                        layer.weight,
                        layer.start,
                        layer.fade_in,
                        layer.fade_out,
                        layer.duration,
                    ]
                    .map(|value| value.to_string()),
                );
                controls.looping = layer.looping;
                controls.additive = layer.additive;
            }
            "layer" => controls.open(
                Section::Layer,
                [String::new(), "0".into(), String::new(), "0.5".into()],
            ),
            _ if action.starts_with("ik-tip:") => {
                let owner = owner.ok_or("Select the rig root")?;
                let uuid =
                    uuid::Uuid::parse_str(&action["ik-tip:".len()..]).map_err(|e| e.to_string())?;
                let path = scene
                    .iter()
                    .find(|(_, node)| node.uuid == uuid && !node.name.is_empty())
                    .and_then(|(id, _)| relative_path(scene, owner, id))
                    .filter(|path| path.len() >= 2)
                    .ok_or("Invalid IK tip")?;
                controls.open(
                    Section::Ik(None),
                    [path.join("/"), String::new(), "1".into(), "0.04".into()],
                );
            }
            "ik" => controls.open(
                Section::Ik(None),
                [String::new(), String::new(), "1".into(), "0.04".into()],
            ),
            "face" => controls.open(Section::Face, []),
            "bones" => controls.open(Section::Bones, []),
            "drivers" => {
                let layer = layer.ok_or("Select an animation layer")?;
                controls.open(
                    Section::Drivers,
                    [
                        layer.pose_inputs.join(", "),
                        String::new(),
                        String::new(),
                        String::new(),
                    ],
                );
            }
            "mask" => {
                let layer = layer.ok_or("Select an animation layer")?;
                let text = layer
                    .mask
                    .iter()
                    .map(|path| path.join("/"))
                    .collect::<Vec<_>>()
                    .join(", ");
                controls.open(
                    Section::Mask,
                    [text, String::new(), String::new(), String::new()],
                );
            }
            "impact" => {
                let layer = layer.ok_or("Select an animation layer")?;
                let fields = layer.impact_pose.as_ref().map_or_else(
                    || [String::new(), "2".into(), "12".into(), String::new()],
                    |impact| {
                        [
                            impact.body_path.join("/"),
                            impact.minimum_impulse.to_string(),
                            impact.full_impulse.to_string(),
                            String::new(),
                        ]
                    },
                );
                controls.open(Section::Impact, fields);
            }
            "close" => controls.close(),
            "loop" => controls.looping = !controls.looping,
            "additive" => controls.additive = !controls.additive,
            _ if action.starts_with("contact:") => {
                let index = action["contact:".len()..]
                    .parse::<usize>()
                    .map_err(|error| error.to_string())?;
                let contact = asset.rig.contacts.get(index).ok_or("Contact was removed")?;
                let (goal, offset, ground) = match contact.goal {
                    ContactGoal::Target { entity, offset } => {
                        (entity.to_string(), format_xyz(offset), String::new())
                    }
                    ContactGoal::Ground {
                        above,
                        below,
                        minimum_alignment,
                    } => (
                        String::new(),
                        String::new(),
                        format_xyz(glam::Vec3::new(above, below, minimum_alignment)),
                    ),
                };
                controls.open(
                    Section::Ik(Some(index)),
                    [
                        contact.chain.last().cloned().unwrap_or_default().join("/"),
                        goal,
                        contact.weight.to_string(),
                        contact.radius.to_string(),
                        format_xyz(contact.pole),
                        offset,
                        ground,
                        (contact.chain.len() - 1).to_string(),
                    ],
                );
            }
            "save" | "remove" => {
                let project = project.ok_or("Open a project")?;
                if matches!(controls.section, Some(Section::Bones)) {
                    let owner = owner.ok_or("Select the rig root")?;
                    let path = controls.fields[0].trim();
                    let id = if path.is_empty() {
                        owner
                    } else {
                        resolve_path(scene, owner, &path_segments(path))?
                    };
                    return self.insert_track_key(
                        project,
                        scene,
                        owner,
                        id,
                        AnimationChannel::Rotation,
                    );
                }
                let mut rig = asset.rig.clone();
                let mut next_layer = self.layer;
                let field = |index: usize| controls.fields[index].trim();
                let number = |index: usize| {
                    field(index)
                        .parse::<f32>()
                        .map_err(|_| "Expected a decimal number".to_string())
                };
                match controls.section.ok_or("Open a rig control")? {
                    Section::Blend => {
                        let layer = rig
                            .layers
                            .get_mut(self.layer)
                            .ok_or("Select an animation layer")?;
                        layer.weight = number(0)?;
                        layer.start = number(1)?;
                        layer.fade_in = number(2)?;
                        layer.fade_out = number(3)?;
                        layer.duration = number(4)?;
                        layer.looping = controls.looping;
                        layer.additive = controls.additive;
                    }
                    Section::Layer => {
                        let index = field(1)
                            .parse::<usize>()
                            .map_err(|_| "Expected a layer index")?;
                        let source = animation_asset::load(project, field(0))?;
                        let mut added = source
                            .layers
                            .get(index)
                            .ok_or("Source layer was not found")?
                            .clone();
                        if !field(2).is_empty() {
                            added.name = field(2).into();
                        }
                        added.motion_speed = None;
                        added.weight = number(3)?;
                        next_layer = rig.layers.len();
                        rig.layers.push(added);
                    }
                    Section::Ik(index) => {
                        if action == "remove" {
                            let index = index
                                .filter(|index| *index < rig.contacts.len())
                                .ok_or("Contact was removed")?;
                            rig.contacts.remove(index);
                        } else {
                            let owner = owner.ok_or("Select the rig root")?;
                            let existing = index.and_then(|index| rig.contacts.get(index));
                            let contact = contact_from_fields(
                                scene,
                                owner,
                                field(0),
                                field(1),
                                number(2)?,
                                number(3)?,
                                existing,
                                [field(4), field(5), field(6), field(7)],
                            )?;
                            if let Some(index) = index {
                                *rig.contacts.get_mut(index).ok_or("Contact was removed")? =
                                    contact;
                            } else {
                                rig.contacts.push(contact);
                            }
                        }
                    }
                    Section::Face => return Err("Select an expression".into()),
                    Section::Bones => return Err("Select a bone".into()),
                    Section::Drivers => {
                        let layer = rig.layers.get_mut(self.layer).ok_or("Select a layer")?;
                        layer.pose_inputs = field(0)
                            .split(',')
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned)
                            .collect();
                        if !layer.pose_inputs.is_empty() {
                            layer.start = 0.0;
                            layer.fade_in = 0.0;
                            layer.fade_out = 0.0;
                            layer.looping = false;
                        }
                    }
                    Section::Mask => {
                        let layer = rig.layers.get_mut(self.layer).ok_or("Select a layer")?;
                        layer.mask = field(0)
                            .split(',')
                            .map(str::trim)
                            .filter(|path| !path.is_empty())
                            .map(|path| {
                                path.split('/')
                                    .map(|segment| segment.trim().to_owned())
                                    .collect()
                            })
                            .collect();
                    }
                    Section::Impact => {
                        let layer = rig.layers.get_mut(self.layer).ok_or("Select a layer")?;
                        if action == "remove" {
                            layer.impact_pose = None;
                        } else {
                            layer.impact_pose = Some(ImpactPose {
                                body_path: if field(0).is_empty() {
                                    Vec::new()
                                } else {
                                    path_segments(field(0))
                                },
                                minimum_impulse: number(1)?,
                                full_impulse: number(2)?,
                            });
                            layer.start = 0.0;
                            layer.looping = false;
                            if layer.fade_out == 0.0 {
                                layer.fade_out = layer.duration * 0.25;
                            }
                        }
                    }
                }
                self.save_rig(project, scene, owner, rig)?;
                self.layer = next_layer;
                self.time = self.time.min(self.duration());
                self.key_edit = None;
                self.rig_controls.close();
            }
            _ if action.starts_with("morph:") || action.starts_with("bone:") => {
                let (uuid, channel) = bones::parse_key_command(action)?;
                let owner = owner.ok_or("Select the rig root")?;
                let (id, _) = scene
                    .iter()
                    .find(|(_, node)| node.uuid == uuid && !node.name.is_empty())
                    .ok_or("Track target was removed")?;
                self.insert_track_key(project.ok_or("Open a project")?, scene, owner, id, channel)?;
            }
            _ => return Err("Unknown animation control".into()),
        }
        Ok(())
    }

    fn insert_track_key(
        &mut self,
        project: &Path,
        scene: &SceneGraph,
        owner: SceneNodeId,
        target: SceneNodeId,
        channel: AnimationChannel,
    ) -> Result<(), String> {
        let asset = self.asset.as_ref().ok_or("Open an animation asset")?;
        let path = relative_path(scene, owner, target).ok_or("Track target is outside the rig")?;
        let node = scene.get(target).ok_or("Animation target was removed")?;
        let mut rig = asset.rig.clone();
        let layer = rig.layers.get_mut(self.layer).ok_or("Select a layer")?;
        if !layer.includes(&path) {
            return Err("Track target is outside the selected layer mask".into());
        }
        let time = (self.time - layer.start).clamp(0.0, layer.duration);
        let authored = node_value(node, channel);
        let neutral = if !layer.additive {
            authored
        } else if channel == AnimationChannel::Scale {
            glam::Vec3::ONE
        } else {
            glam::Vec3::ZERO
        };
        let track = layer
            .tracks
            .iter()
            .position(|track| track.path == path && track.channel == channel)
            .unwrap_or(layer.tracks.len());
        if track == layer.tracks.len() {
            layer.tracks.push(AnimationTrack {
                path,
                channel,
                stepped: false,
                keys: vec![AnimationKey {
                    time: 0.0,
                    value: neutral,
                }],
            });
        }
        let keys = &mut layer.tracks[track];
        let key = keys.keys.partition_point(|key| key.time < time);
        if keys.keys.get(key).is_none_or(|key| key.time != time) {
            let value = if layer.additive || matches!(channel, AnimationChannel::MorphWeight(_)) {
                keys.sample(time)
            } else {
                authored
            };
            keys.keys.insert(key, AnimationKey { time, value });
        }
        self.save_rig(project, scene, Some(owner), rig)?;
        self.edit_key(track, key);
        self.rig_controls.close();
        Ok(())
    }

    fn save_rig(
        &mut self,
        project: &Path,
        scene: &SceneGraph,
        owner: Option<SceneNodeId>,
        rig: AnimationRig,
    ) -> Result<(), String> {
        if let Some(owner) = owner {
            prepare_preview(scene, owner, &rig)?;
        }
        let asset = self.asset.as_mut().ok_or("Open an animation asset")?;
        animation_asset::save(project, &asset.path, &asset.rig, &rig)?;
        asset.rig = rig;
        Ok(())
    }

    pub(super) fn rig_surface(
        &self,
        palette: StudioUiPalette,
        scene: &SceneGraph,
        owner: Option<SceneNodeId>,
    ) -> UiNode {
        let state = &self.rig_controls;
        let Some(asset) = &self.asset else {
            return row("animations.rig.empty");
        };
        let mut panel = UiNode::new("animations.rig", UiNodeKind::Panel)
            .with_layout(UiLayout {
                gap: 4.0,
                ..UiLayout::fill(UiFlow::Column).with_height_mode(UiSizeMode::FitContent)
            })
            .with_child(
                row("animations.rig.tools")
                    .with_child(button(
                        "rig.bones",
                        "animation.bones",
                        owner.is_some(),
                        palette,
                    ))
                    .with_child(button(
                        "rig.blend",
                        "animation.blend",
                        asset.rig.layers.get(self.layer).is_some(),
                        palette,
                    ))
                    .with_child(button("rig.layer", "animation.append_layer", true, palette))
                    .with_child(button("rig.ik", "animation.ik", owner.is_some(), palette))
                    .with_child(button(
                        "rig.face",
                        "animation.expressions",
                        owner.is_some(),
                        palette,
                    ))
                    .with_child(button(
                        "rig.drivers",
                        "animation.pose_controls",
                        asset.rig.layers.get(self.layer).is_some(),
                        palette,
                    ))
                    .with_child(button(
                        "rig.mask",
                        "animation.layer_mask",
                        asset.rig.layers.get(self.layer).is_some(),
                        palette,
                    ))
                    .with_child(button(
                        "rig.impact",
                        "animation.impact_pose",
                        asset.rig.layers.get(self.layer).is_some(),
                        palette,
                    )),
            );
        let Some(section) = state.section else {
            return panel;
        };
        let labels: &[(&str, f32)] = match section {
            Section::Blend => &[
                ("animation.layer_weight", 68.0),
                ("animation.layer_start", 68.0),
                ("animation.fade_in", 68.0),
                ("animation.fade_out", 68.0),
                ("animation.layer_duration", 68.0),
            ],
            Section::Layer => &[
                ("animation.layer_asset", 255.0),
                ("animation.layer_index", 68.0),
                ("animation.layer_name", 150.0),
                ("animation.layer_weight", 68.0),
            ],
            Section::Ik(_) => &[
                ("animation.ik_tip", 260.0),
                ("animation.ik_goal", 260.0),
                ("animation.layer_weight", 68.0),
                ("animation.ik_radius", 68.0),
                ("animation.ik_pole", 210.0),
                ("animation.ik_offset", 210.0),
                ("animation.ik_ground", 210.0),
                ("animation.ik_segments", 68.0),
            ],
            Section::Face => &[],
            Section::Bones => &[("animation.bone_path", 260.0)],
            Section::Drivers => &[("animation.pose_inputs", 240.0)],
            Section::Mask => &[("animation.mask_paths", 250.0)],
            Section::Impact => &[
                ("animation.impact_body", 240.0),
                ("animation.impact_min", 68.0),
                ("animation.impact_full", 68.0),
            ],
        };
        for (index, &(key, width)) in labels.iter().enumerate() {
            panel = panel.with_child(state.input(index, key, width));
        }
        let mut actions = row("animations.rig.actions");
        if matches!(section, Section::Blend) {
            actions = actions
                .with_child(button(
                    "rig.loop",
                    if state.looping {
                        "animation.loop_on"
                    } else {
                        "animation.loop_off"
                    },
                    true,
                    palette,
                ))
                .with_child(button(
                    "rig.additive",
                    if state.additive {
                        "animation.additive_on"
                    } else {
                        "animation.additive_off"
                    },
                    true,
                    palette,
                ));
        }
        if !matches!(section, Section::Face) {
            let key = if matches!(section, Section::Bones) {
                "animation.bone_add_key"
            } else {
                "animation.rig_save"
            };
            actions = actions.with_child(button("rig.save", key, true, palette));
        }
        if matches!(section, Section::Ik(Some(_))) {
            actions =
                actions.with_child(button("rig.remove", "animation.ik_remove", true, palette));
        }
        if matches!(section, Section::Impact)
            && asset
                .rig
                .layers
                .get(self.layer)
                .is_some_and(|layer| layer.impact_pose.is_some())
        {
            actions = actions.with_child(button(
                "rig.remove",
                "animation.impact_remove",
                true,
                palette,
            ));
        }
        panel = panel.with_child(actions.with_child(button(
            "rig.close",
            "animation.rig_close",
            true,
            palette,
        )));
        if matches!(section, Section::Ik(_)) {
            for (index, contact) in asset.rig.contacts.iter().enumerate() {
                panel = panel.with_child(
                    row(&format!("animations.rig.ik.{index}"))
                        .with_child(label(
                            &format!("animations.rig.tip.{index}"),
                            &contact
                                .chain
                                .last()
                                .cloned()
                                .unwrap_or_default()
                                .join(" / "),
                            palette,
                        ))
                        .with_child(button(
                            &format!("rig.contact:{index}"),
                            "animation.ik_edit",
                            true,
                            palette,
                        )),
                );
            }
        }
        if let (Section::Face, Some(owner)) = (section, owner) {
            let mut found = false;
            for (id, node) in scene.iter().filter(|(_, node)| !node.name.is_empty()) {
                let Some(skin) = node.skin.as_ref().filter(|skin| !skin.morphs.is_empty()) else {
                    continue;
                };
                let Some(path) = relative_path(scene, owner, id) else {
                    continue;
                };
                found = true;
                for (slot, morph) in skin.morphs.iter().enumerate() {
                    panel = panel.with_child(
                        row(&format!("animations.rig.morph.{}.{slot}", node.uuid))
                            .with_child(label(
                                &format!("animations.rig.expression.{}.{slot}", node.uuid),
                                &format!("{} · {}", path.join(" / "), morph.name),
                                palette,
                            ))
                            .with_child(button(
                                &format!("rig.morph:{}:{slot}", node.uuid),
                                "animation.morph_add_key",
                                asset.rig.layers.get(self.layer).is_some(),
                                palette,
                            )),
                    );
                }
            }
            if !found {
                panel = panel.with_child(
                    UiNode::new("animations.rig.no_morphs", UiNodeKind::Label)
                        .with_text_key("animation.no_morphs")
                        .with_layout(UiLayout::fit_content()),
                );
            }
        }
        if let (Section::Bones, Some(owner)) = (section, owner) {
            bones::append_rows(
                &mut panel,
                scene,
                owner,
                asset.rig.layers.get(self.layer),
                palette,
            );
        }
        panel
    }
}

fn relative_path(
    scene: &SceneGraph,
    owner: SceneNodeId,
    mut id: SceneNodeId,
) -> Option<Vec<String>> {
    let mut path = Vec::new();
    while id != owner {
        if path.len() == 64 {
            return None;
        }
        let node = scene.get(id)?;
        path.push(node.name.clone());
        id = node.parent?;
    }
    path.reverse();
    Some(path)
}

pub(super) fn seed_rig(scene: &SceneGraph, owner: SceneNodeId) -> Result<AnimationRig, String> {
    let root = scene.get(owner).ok_or("Select a rig root")?;
    let joints = bones::bound_joints(scene, owner);
    let mut protected = HashSet::new();
    for (id, node) in scene.iter().filter(|(_, node)| !node.name.is_empty()) {
        if node.rigid_body.enabled
            || node.collider.collider_type != raf_core::scene::ColliderType::None
        {
            let mut current = Some(id);
            while let Some(id) = current.filter(|id| protected.insert(*id)) {
                current = scene.get(id).and_then(|node| node.parent);
            }
        }
    }
    let choose = |actual_bones: bool| {
        scene.iter().find_map(|(id, node)| {
            if node.name.is_empty()
                || node.skin.is_some()
                || protected.contains(&id)
                || (actual_bones && !joints.contains(&id))
            {
                return None;
            }
            let path = relative_path(scene, owner, id)?;
            (resolve_path(scene, owner, &path).ok()? == id).then_some((path, node))
        })
    };
    let mut rig = if let Some((path, node)) = choose(true).or_else(|| choose(false)) {
        let mut rig = rig_from_pose(node);
        for track in &mut rig.layers[0].tracks {
            track.path = path.clone();
        }
        rig
    } else {
        let (path, weight) = scene
            .iter()
            .find_map(|(id, node)| {
                let weight = node.skin.as_ref()?.morphs.first()?.weight;
                Some((relative_path(scene, owner, id)?, weight))
            })
            .ok_or("The rig contains no animatable visual nodes")?;
        let mut rig = rig_from_pose(root);
        rig.layers[0].tracks = vec![AnimationTrack {
            path,
            channel: AnimationChannel::MorphWeight(0),
            stepped: false,
            keys: vec![AnimationKey {
                time: 0.0,
                value: glam::Vec3::X * weight,
            }],
        }];
        rig
    };
    rig.layers[0].name = root.name.chars().take(32).collect();
    prepare_preview(scene, owner, &rig)?;
    Ok(rig)
}

fn path_segments(path: &str) -> Vec<String> {
    path.split('/').map(|part| part.trim().to_owned()).collect()
}

fn format_xyz(value: glam::Vec3) -> String {
    format!("{}, {}, {}", value.x, value.y, value.z)
}

fn optional_xyz(text: &str) -> Result<Option<glam::Vec3>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut parts = text.split(',');
    let mut values = [0.0_f32; 3];
    for value in &mut values {
        *value = parts
            .next()
            .and_then(|part| part.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .ok_or("Expected three finite comma-separated numbers")?;
    }
    if parts.next().is_some() {
        return Err("Expected three comma-separated numbers".into());
    }
    Ok(Some(glam::Vec3::from_array(values)))
}

fn contact_from_fields(
    scene: &SceneGraph,
    owner: SceneNodeId,
    path: &str,
    goal: &str,
    weight: f32,
    radius: f32,
    existing: Option<&PoseContact>,
    [pole_input, offset_input, ground_input, segments]: [&str; 4],
) -> Result<PoseContact, String> {
    let tip = path_segments(path);
    let count = if segments.is_empty() {
        2
    } else {
        segments
            .parse::<usize>()
            .map_err(|_| "Invalid IK segment count")?
    };
    if !(2..=raf_core::scene::animation::MAX_IK_SEGMENTS).contains(&count) || tip.len() < count {
        return Err("Choose 2 to 16 segments within the rig hierarchy".into());
    }
    let chain: Vec<_> = (tip.len() - count..=tip.len())
        .map(|end| tip[..end].to_vec())
        .collect();
    let mid = resolve_path(scene, owner, &chain[1])?;
    resolve_path(scene, owner, &tip)?;
    let bind = if goal.is_empty() {
        let [above, below, minimum_alignment] = optional_xyz(ground_input)?
            .unwrap_or(glam::Vec3::new(0.25, 0.55, 0.55))
            .to_array();
        ContactGoal::Ground {
            above,
            below,
            minimum_alignment,
        }
    } else {
        let id = uuid::Uuid::parse_str(goal).ok();
        let mut matches = scene.iter().filter(|(node_id, node)| {
            !node.name.is_empty()
                && (id == Some(node.uuid)
                    || (id.is_none()
                        && (node.name == goal
                            || scene.node_path(*node_id).as_deref() == Some(goal))))
        });
        let (goal_id, node) = matches
            .next()
            .filter(|_| matches.next().is_none())
            .ok_or("IK target must name one scene entity or its UUID")?;
        if relative_path(scene, owner, goal_id).is_some() {
            return Err("Choose an IK target outside the driven rig".into());
        }
        let offset = optional_xyz(offset_input)?.unwrap_or(glam::Vec3::ZERO);
        ContactGoal::Target {
            entity: node.uuid,
            offset,
        }
    };
    let pole = existing
        .filter(|contact| contact.chain == chain)
        .map_or_else(
            || {
                scene
                    .world_matrix(owner)
                    .inverse()
                    .transform_point3(scene.world_matrix(mid).w_axis.truncate())
            },
            |contact| contact.pole,
        );
    Ok(PoseContact {
        chain,
        goal: bind,
        pole: optional_xyz(pole_input)?.unwrap_or(pole),
        radius,
        weight,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_ik_bone_button_saves_bend_and_offset_and_previews_without_mutation() {
        let mut scene = SceneGraph::new();
        let owner = scene.add_root("Character");
        let arm = scene.add_child(owner, "Arm");
        let elbow = scene.add_child(arm, "Elbow");
        let tip = scene.add_child(elbow, "Hand");
        scene.get_mut(elbow).unwrap().position = glam::Vec3::X;
        scene.get_mut(tip).unwrap().position = glam::Vec3::X;
        let handle = scene.add_root("Handle");
        scene.get_mut(handle).unwrap().position = glam::Vec3::X;
        let rig = seed_rig(&scene, owner).unwrap();
        let project = std::env::temp_dir().join(format!("anim-ik-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&project).unwrap();
        let path = animation_asset::create(&project, "Reach", &rig).unwrap();
        let mut panel = AnimationPanel {
            asset: Some(OpenAsset {
                path: path.clone(),
                rig,
            }),
            ..Default::default()
        };
        let action = format!("ik-tip:{}", scene.get(tip).unwrap().uuid);
        panel
            .rig_action(&action, Some(&project), &scene, Some(owner))
            .unwrap();
        assert_eq!(panel.rig_controls.fields[0], "Arm/Elbow/Hand");
        panel.rig_controls.fields[1] = "Handle".into();
        panel.rig_controls.fields[4] = "0,0,-1".into();
        panel.rig_controls.fields[5] = "0,1,0".into();
        panel
            .rig_action("save", Some(&project), &scene, Some(owner))
            .unwrap();
        let saved = animation_asset::load(&project, &path).unwrap();
        assert_eq!(saved.contacts[0].pole, -glam::Vec3::Z);
        panel.update_preview(&scene, &[owner]);
        let preview = &panel.preview.as_ref().unwrap().2;
        assert!(preview
            .world_matrix(tip)
            .w_axis
            .truncate()
            .abs_diff_eq(glam::Vec3::new(1., 1., 0.), 0.001));
        assert!(preview.world_matrix(elbow).w_axis.z < -0.6);
        assert_eq!(scene.world_matrix(tip).w_axis.x, 2.);
        panel
            .rig_action("contact:0", Some(&project), &scene, Some(owner))
            .unwrap();
        panel.rig_controls.fields[4] = "0,NaN,0".into();
        assert!(panel
            .rig_action("save", Some(&project), &scene, Some(owner))
            .is_err());
        assert_eq!(saved, animation_asset::load(&project, &path).unwrap());
        std::fs::remove_dir_all(project).unwrap();
    }
}
