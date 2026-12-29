//! Opt-in starter recipes shared by Hub and game commands.
use super::*;
use crate::mind::MindComponent;
use crate::scene::inventory::{Container, ItemDefinition, Slot};
use crate::scene::{
    Aabb, CharacterController, ColliderType, NodeColor, Primitive, RigidBodyType, SceneGraph,
    SceneNodeId, VariableValue as V,
};
use glam::Vec3;
const MIND_PROFILE: &str = "foundations/mind/citizen.rafmind";
const MIND_ACTIONS: &str = "foundations/mind/basic.rafaction";
const CRATE_MASS: f32 = 6.;
const CRATE_SCALE: f32 = 0.7;
const CRATE_COLOR: [u8; 3] = [198, 160, 112];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Starter {
    pub player: bool,
    pub proximity: bool,
    pub movement: bool,
    pub jump: usize,
    pub style: usize,
    pub confirm: bool,
    pub respawn: bool,
    pub ragdoll: bool,
    pub camera: usize,
    pub physics_props: bool,
    pub ai_npc: bool,
    pub inventory: bool,
    pub world: usize,
}
pub const CAMERAS: [&str; 5] = ["orbit", "shoulder", "first", "side", "none"];
pub const WORLD_SIZES: [&str; 4] = ["512", "1024", "2048", "endless"];
pub const JUMPS: [&str; 6] = [
    "off", "arcade", "natural", "grounded", "parkour", "adaptive",
];
pub const STYLES: [&str; 3] = ["responsive", "balanced", "grounded"];
impl Starter {
    pub fn suggested() -> Self {
        Self {
            player: true,
            proximity: true,
            movement: true,
            jump: 2,
            style: 1,
            confirm: false,
            respawn: true,
            ragdoll: false,
            camera: 0,
            physics_props: false,
            ai_npc: false,
            inventory: false,
            world: 0,
        }
    }
    pub fn world_is_endless(self) -> bool {
        self.world == WORLD_SIZES.len() - 1
    }
    pub fn world_size_m(self) -> Option<f32> {
        match self.world {
            0 => Some(512.0),
            1 => Some(1024.0),
            2 => Some(2048.0),
            _ => None,
        }
    }
    pub fn world_extent(self) -> &'static str {
        if self.world_is_endless() {
            "endless"
        } else {
            "bounded"
        }
    }
    pub fn world_needs_resize(self) -> bool {
        self.world != 0
    }
    pub fn install(self, p: &mut Project) -> Result<(), String> {
        if !self.player && !self.proximity && !self.physics_props && !self.ai_npc && !self.inventory
        {
            return Ok(());
        }
        let sessions = ProjectSessionRegistry::load_or_legacy(&p.path, p.project_type);
        let session = sessions.active().ok_or("starter.session")?;
        let path = session.path(&p.path, &session.scene_file);
        let raw = std::fs::read(&path).map_err(|e| e.to_string())?;
        let scene: SceneGraph = ron::de::from_bytes(&raw).map_err(|e| e.to_string())?;
        let scene = self.prepare_scene(&scene, p)?;
        p.settings.runtime.proximity = self.proximity;
        scene.save_ron(&path).map_err(|e| e.to_string())?;
        if let Err(e) = p.save() {
            std::fs::write(path, raw).map_err(|e| e.to_string())?;
            return Err(e.to_string());
        }
        Ok(())
    }
    /// Stage on the active document. The editor commits it as one history entry.
    pub fn prepare_scene(self, current: &SceneGraph, p: &Project) -> Result<SceneGraph, String> {
        let mut scene = current.clone();
        let mut prefabs = Vec::new();
        if self.player {
            let id = self.spawn(&mut scene, "Stick", Vec3::new(0., 1.02, 0.))?;
            prefabs.push(("Stick", id));
        }
        if self.inventory {
            write_satchel_script(&p.path)?;
            install_inventory(&mut scene, self.player)?;
        }
        if (self.player || self.physics_props || self.ai_npc)
            && !scene
                .iter()
                .any(|(id, node)| scene.is_valid_node(id) && node.name == "Ground")
        {
            solid(
                &mut scene,
                "Ground",
                Vec3::new(0., -0.2, 0.),
                Vec3::new(18., 0.4, 18.),
            );
        }
        if self.proximity {
            let id = solid(
                &mut scene,
                "Switch",
                if p.settings.default_editor_view.is_2d() {
                    Vec3::new(2., 0.65, 0.)
                } else {
                    Vec3::new(0., 0.65, -2.)
                },
                Vec3::new(0.7, 1.3, 0.7),
            );
            bind(&mut scene, id);
            scene
                .get_mut(id)
                .unwrap()
                .set_variable("switch_color", V::Bool(true));
            prefabs.push(("Switch", id));
            if !self.player {
                let camera = scene
                    .iter()
                    .find(|(_, n)| n.game_camera.is_some())
                    .map(|(i, _)| i);
                if let Some(n) = camera.and_then(|id| scene.get_mut(id)) {
                    n.position = Vec3::new(0., 1., 0.);
                    n.rotation = Vec3::ZERO;
                    n.set_variable("interactor", V::Bool(true));
                }
            }
        }
        if self.physics_props {
            let positions = [
                Vec3::new(-2.0, 0.4, -1.4),
                Vec3::new(-2.9, 0.4, 0.2),
                Vec3::new(-1.6, 0.4, 1.7),
            ];
            for (index, position) in positions.into_iter().enumerate() {
                let id = dynamic_crate(&mut scene, &format!("PhysicsCrate{}", index + 1), position);
                if index == 0 {
                    prefabs.push(("Crate", id));
                }
            }
        }
        if self.ai_npc {
            copy_mind_assets(p)?;
            let rig = rig_parts()?;
            let id = mind_npc(&mut scene, Vec3::new(2.0, 1.02, 2.0), rig);
            prefabs.push(("MindNPC", id));
        }
        let dir = p.path.join("assets/Gameplay");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (name, id) in prefabs {
            let data = crate::scene::prefab::ScenePrefab::capture(&scene, id)?;
            let bytes = ron::ser::to_string(&data).map_err(|e| e.to_string())?;
            let file = dir.join(format!("{name}.prefab.ron"));
            if !file.exists() {
                crate::project_store::write_atomic(&file, bytes.as_bytes())
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(scene)
    }
    pub fn spawn(self, s: &mut SceneGraph, name: &str, pos: Vec3) -> Result<SceneNodeId, String> {
        let defaults: std::collections::BTreeMap<String, serde_json::Value> =
            serde_json::from_str(include_str!("../../../../assets/foundations/starter.json"))
                .map_err(|e| e.to_string())?;
        let style = STYLES.get(self.style).ok_or("starter.style")?;
        let jump = JUMPS.get(self.jump).ok_or("starter.jump")?;
        if !pos.is_finite() || name.trim().is_empty() {
            return Err("starter.invalid_spawn".into());
        }
        let camera = CAMERAS.get(self.camera).ok_or("starter.camera")?;
        let rig = rig_parts()?;
        let second = s.iter().any(|(id, n)| {
            s.is_valid_node(id) && matches!(n.get_variable("starter_player"), Some(V::Bool(true)))
        });
        let root = s.add_root_with_primitive(name, Primitive::Empty);
        let n = s.get_mut(root).unwrap();
        n.position = pos;
        n.rigid_body.enabled = true;
        n.rigid_body.body_type = RigidBodyType::Dynamic;
        n.rigid_body.use_gravity = true;
        n.rigid_body.is_character = true;
        n.rigid_body.mass = 65.;
        n.rigid_body.wind_area_m2 = 0.48;
        n.collider.collider_type = ColliderType::Aabb;
        n.collider.aabb = Aabb {
            min: Vec3::new(-0.28, -1., -0.28),
            max: Vec3::new(0.28, 1., 0.28),
        };
        n.character_controller = Some(CharacterController {
            radius: 0.28,
            height: 2.,
            max_step_height: 0.32,
            ..Default::default()
        });
        for (k, v) in defaults {
            n.set_variable(
                &k,
                match v {
                    serde_json::Value::String(t) => V::Text(t),
                    serde_json::Value::Bool(b) => V::Bool(b),
                    _ => V::Number(v.as_f64().unwrap_or_default() as f32),
                },
            )
        }
        if second {
            for (k, v) in [
                ("move_forward", "i"),
                ("move_left", "j"),
                ("move_back", "k"),
                ("move_right", "l"),
                ("jump_key", "u"),
                ("run", "o"),
                ("focus", "p"),
            ] {
                n.set_variable(k, V::Text(v.into()));
            }
        }
        n.set_variable("respawn", V::Bool(self.respawn));
        if self.ragdoll {
            n.set_variable("fall_mode", V::Text("physical".into()));
        }
        n.set_variable("camera", V::Text(camera.to_string()));
        n.set_variable("starter_player", V::Bool(true));
        n.set_variable("movement", V::Bool(self.movement));
        n.set_variable("interactor", V::Bool(true));
        n.set_variable("jump", V::Text(jump.to_string()));
        n.set_variable("style", V::Text(style.to_string()));
        n.tags.push("player".into());
        add_rig(s, root, rig);
        Ok(root)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    link_to: Option<String>,
    overlap: Option<f32>,
    role: String,
    parent: Option<usize>,
    shape: Primitive,
    position: [f32; 3],
    scale: [f32; 3],
    spread: f32,
    rgb: [u8; 3],
}
fn rig_parts() -> Result<Vec<Part>, String> {
    let parts: Vec<Part> =
        serde_json::from_str(include_str!("../../../../assets/foundations/stick.json"))
            .map_err(|e| e.to_string())?;
    let mut roles = std::collections::HashSet::new();
    if parts.is_empty() || parts.len() > 512 {
        return Err("starter.invalid_rig".into());
    }
    for (i, p) in parts.iter().enumerate() {
        if p.parent.is_some_and(|parent| parent >= i)
            || p.role.is_empty()
            || !roles.insert(&p.role)
            || !p.spread.is_finite()
            || !p.position.iter().all(|v| v.is_finite())
            || !p.scale.iter().all(|v| v.is_finite() && *v > 0.)
        {
            return Err(format!("starter.invalid_rig {i}"));
        }
    }
    if parts
        .iter()
        .any(|p| p.link_to.as_ref().is_some_and(|v| !roles.contains(v)))
    {
        return Err("starter.invalid_rig".into());
    }
    Ok(parts)
}
fn add_rig(s: &mut SceneGraph, root: SceneNodeId, rig: Vec<Part>) {
    let mut parts = Vec::with_capacity(rig.len());
    for part in rig {
        let parent = part.parent.map_or(root, |i| parts[i]);
        let id = s.add_child_with_primitive(parent, &part.role, part.shape);
        let node = s.get_mut(id).unwrap();
        node.position = part.position.into();
        node.rotation.z = part.spread;
        node.scale = part.scale.into();
        node.color = NodeColor::rgb(part.rgb[0], part.rgb[1], part.rgb[2]);
        if let Some(end) = part.link_to {
            node.set_variable("link_to", V::Text(end));
            node.set_variable("link_overlap", V::Number(part.overlap.unwrap_or(0.65)));
        }
        node.set_variable("joint_role", V::Text(part.role));
        parts.push(id);
    }
}
fn dynamic_crate(s: &mut SceneGraph, name: &str, position: Vec3) -> SceneNodeId {
    let id = s.add_root_with_primitive(name, Primitive::Cube);
    let node = s.get_mut(id).unwrap();
    node.position = position;
    node.scale = Vec3::splat(CRATE_SCALE);
    node.color = NodeColor::rgb(CRATE_COLOR[0], CRATE_COLOR[1], CRATE_COLOR[2]);
    node.rigid_body.enabled = true;
    node.rigid_body.body_type = RigidBodyType::Dynamic;
    node.rigid_body.use_gravity = true;
    node.rigid_body.mass = CRATE_MASS;
    node.collider.collider_type = ColliderType::Aabb;
    node.collider.aabb = Aabb {
        min: Vec3::splat(-0.5),
        max: Vec3::splat(0.5),
    };
    id
}
fn mind_npc(s: &mut SceneGraph, position: Vec3, rig: Vec<Part>) -> SceneNodeId {
    let root = s.add_root_with_primitive("Mind_NPC", Primitive::Empty);
    let node = s.get_mut(root).unwrap();
    node.position = position;
    // Shared scene convention: yaw 0 looks along -Z, so facing the origin
    // from (x, y, z) uses atan2(x, z) in degrees.
    node.rotation.y = if position.x.is_finite() && position.z.is_finite() {
        position.x.atan2(position.z).to_degrees()
    } else {
        0.0
    };
    node.tags.push("npc".into());
    node.mind = Some(MindComponent::new(MIND_PROFILE));
    add_rig(s, root, rig);
    root
}
fn copy_mind_assets(p: &Project) -> Result<(), String> {
    for (relative, content) in [
        (
            MIND_PROFILE,
            include_str!("../../../../assets/foundations/mind/citizen.rafmind"),
        ),
        (
            MIND_ACTIONS,
            include_str!("../../../../assets/foundations/mind/basic.rafaction"),
        ),
    ] {
        let path = p.path.join("assets").join(relative);
        if !path.exists() {
            crate::project_store::write_atomic(&path, content.as_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
fn solid(s: &mut SceneGraph, name: &str, pos: Vec3, scale: Vec3) -> SceneNodeId {
    let id = s.add_root_with_primitive(name, Primitive::Cube);
    let n = s.get_mut(id).unwrap();
    n.position = pos;
    n.scale = scale;
    n.collider.collider_type = ColliderType::Aabb;
    n.collider.aabb = Aabb {
        min: Vec3::splat(-0.5),
        max: Vec3::splat(0.5),
    };
    n.color = NodeColor::rgb(92, 118, 166);
    id
}
const SATCHEL_SCRIPT: &str = include_str!("../../../../assets/foundations/inventory_satchel.rhai");

fn install_inventory(scene: &mut SceneGraph, has_player: bool) -> Result<(), String> {
    let player = scene.iter().find_map(|(id, node)| {
        (scene.is_valid_node(id)
            && (node.name == "Stick"
                || matches!(node.get_variable("starter_player"), Some(V::Bool(true)))))
        .then_some(id)
    });
    let Some(player) = player.filter(|_| has_player) else {
        return Err("starter.inventory_player".into());
    };
    let node = scene.get_mut(player).ok_or("starter.inventory_player")?;
    if node.container.is_none() {
        node.container = Some(Container::new(
            (0..8).map(|_| Slot::new("any", 99)).collect(),
            true,
        ));
    }
    if let Some(container) = node.container.as_mut() {
        let mut kit = ItemDefinition::new("field_kit");
        kit.max_stack = 8;
        kit.weight_kg = 0.4;
        let mut canteen = ItemDefinition::new("canteen");
        canteen.max_stack = 4;
        canteen.weight_kg = 0.8;
        let _ = container.add(&kit, 1, 1.0);
        let _ = container.add(&canteen, 1, 1.0);
    }
    if !node
        .scripts
        .iter()
        .any(|path| path == "scripts/inventory_satchel.rhai")
    {
        node.scripts.push("scripts/inventory_satchel.rhai".into());
    }
    node.set_variable("inventory_open", V::Bool(false));
    node.set_variable("satchel_slots", V::Number(8.));
    Ok(())
}

pub fn write_satchel_script(project_root: &std::path::Path) -> Result<(), String> {
    let dir = project_root.join("assets/scripts");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("inventory_satchel.rhai");
    if !file.exists() {
        crate::project_store::write_atomic(&file, SATCHEL_SCRIPT.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn bind(s: &mut SceneGraph, id: SceneNodeId) {
    if let Some(n) = s.get_mut(id) {
        if n.collider.collider_type == ColliderType::None {
            n.collider.collider_type = ColliderType::Aabb;
            n.collider.aabb = Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            };
            n.rigid_body.enabled = true;
            n.rigid_body.is_trigger = true;
        }
        for (k, v) in [
            ("interactable", V::Bool(true)),
            ("range", V::Number(3.)),
            ("contact_distance", V::Number(0.72)),
            ("reach_seconds", V::Number(0.18)),
            ("contact_seconds", V::Number(0.16)),
            ("palm_radius", V::Number(0.055)),
            ("priority", V::Number(0.)),
            ("key", V::Text("e".into())),
            ("action", V::Text("toggle".into())),
            ("hold", V::Number(0.)),
            ("cooldown", V::Number(0.3)),
            ("activated", V::Bool(false)),
        ] {
            if n.get_variable(k).is_none() {
                n.set_variable(k, v)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIG_PART_COUNT: usize = 27;

    fn assert_mind_npc_rig(
        scene: &SceneGraph,
        root: SceneNodeId,
        parts: &[Part],
    ) -> Vec<(SceneNodeId, Uuid)> {
        assert_eq!(parts.len(), RIG_PART_COUNT);
        let root_node = scene.get(root).expect("mind npc root");
        assert_eq!(root_node.name, "Mind_NPC");
        assert_eq!(
            root_node.children.len(),
            1,
            "Mind_NPC root must keep only Body as direct child"
        );
        assert_eq!(scene.get(root_node.children[0]).unwrap().name, "Body");

        let mut nodes_by_role = std::collections::HashMap::new();
        let mut pending = vec![root];
        let mut descendants = 0usize;
        while let Some(parent) = pending.pop() {
            let parent_node = scene.get(parent).expect("valid rig parent");
            for &child in &parent_node.children {
                let child_node = scene.get(child).expect("valid rig child");
                assert_eq!(
                    child_node.parent,
                    Some(parent),
                    "child '{}' must point back to its parent",
                    child_node.name
                );
                let role = child_node.name.clone();
                assert!(
                    nodes_by_role.insert(role.clone(), child).is_none(),
                    "duplicate rig role '{role}'"
                );
                descendants += 1;
                pending.push(child);
            }
        }
        assert_eq!(
            descendants, RIG_PART_COUNT,
            "Mind_NPC rig must keep all 27 pieces"
        );
        assert_eq!(nodes_by_role.len(), RIG_PART_COUNT);

        let mut ids = Vec::with_capacity(parts.len());
        for part in parts {
            let id = *nodes_by_role
                .get(&part.role)
                .unwrap_or_else(|| panic!("missing rig part '{}'", part.role));
            let node = scene.get(id).expect("rig part node");
            let expected_parent = part.parent.map_or(root, |index| ids[index]);
            assert_eq!(
                node.parent,
                Some(expected_parent),
                "parent of '{}'",
                part.role
            );
            assert_eq!(node.primitive, part.shape, "primitive of '{}'", part.role);
            assert_eq!(
                node.position,
                Vec3::from_array(part.position),
                "position of '{}'",
                part.role
            );
            assert_eq!(
                node.scale,
                Vec3::from_array(part.scale),
                "scale of '{}'",
                part.role
            );
            assert_eq!(node.rotation.z, part.spread, "spread of '{}'", part.role);
            assert_eq!(
                node.color,
                NodeColor::rgb(part.rgb[0], part.rgb[1], part.rgb[2]),
                "color of '{}'",
                part.role
            );
            assert_eq!(
                node.get_variable("joint_role"),
                Some(&V::Text(part.role.clone())),
                "joint_role of '{}'",
                part.role
            );
            match &part.link_to {
                Some(end) => {
                    assert_eq!(
                        node.get_variable("link_to"),
                        Some(&V::Text(end.clone())),
                        "link_to of '{}'",
                        part.role
                    );
                    assert_eq!(
                        node.get_variable("link_overlap"),
                        Some(&V::Number(part.overlap.unwrap_or(0.65))),
                        "link_overlap of '{}'",
                        part.role
                    );
                }
                None => {
                    assert!(
                        node.get_variable("link_to").is_none(),
                        "'{}' must not have link_to",
                        part.role
                    );
                    assert!(
                        node.get_variable("link_overlap").is_none(),
                        "'{}' must not have link_overlap",
                        part.role
                    );
                }
            }
            ids.push(id);
        }
        for (index, part) in parts.iter().enumerate() {
            let expected_children: Vec<SceneNodeId> = parts
                .iter()
                .enumerate()
                .filter(|(_, child)| child.parent == Some(index))
                .map(|(child_index, _)| ids[child_index])
                .collect();
            assert_eq!(
                scene.get(ids[index]).unwrap().children,
                expected_children,
                "children of '{}'",
                part.role
            );
        }
        assert_eq!(root_node.children, vec![ids[0]]);
        ids.into_iter()
            .map(|id| (id, scene.get(id).unwrap().uuid))
            .collect()
    }

    #[test]
    fn starter_world_presets_cover_default_and_extended_sizes() {
        let defaults = Starter::default();
        assert_eq!(defaults.world, 0);
        assert!(!defaults.world_is_endless());
        assert_eq!(defaults.world_size_m(), Some(512.0));
        assert_eq!(defaults.world_extent(), "bounded");
        assert!(!defaults.world_needs_resize());
        assert_eq!(Starter::suggested().world, 0);
        for (index, size_m) in [(1, 1024.0), (2, 2048.0)] {
            let starter = Starter {
                world: index,
                ..defaults
            };
            assert!(!starter.world_is_endless());
            assert_eq!(starter.world_size_m(), Some(size_m));
            assert_eq!(starter.world_extent(), "bounded");
            assert!(starter.world_needs_resize());
        }
        let endless = Starter {
            world: WORLD_SIZES.len() - 1,
            ..defaults
        };
        assert!(endless.world_is_endless());
        assert_eq!(endless.world_size_m(), None);
        assert_eq!(endless.world_extent(), "endless");
        assert!(endless.world_needs_resize());
        assert_eq!(WORLD_SIZES, ["512", "1024", "2048", "endless"]);
    }
    #[test]
    fn starter_project_roundtrip() {
        let temp = std::env::temp_dir();
        let mut p = Project::create(
            &format!("starter-{}", Uuid::new_v4()),
            ProjectType::Game,
            &temp,
        )
        .unwrap();
        Starter::suggested().install(&mut p).unwrap();
        let sessions = ProjectSessionRegistry::load_or_legacy(&p.path, p.project_type);
        let active = sessions.active().unwrap();
        let scene =
            SceneGraph::load_ron_checked(&active.path(&p.path, &active.scene_file)).unwrap();
        assert!(scene.iter().any(|(_, n)| n.character_controller.is_some()));
        assert!(scene
            .iter()
            .any(|(_, n)| n.tags.iter().any(|tag| tag == "player")));
        assert!(p.path.join("assets/Gameplay/Stick.prefab.ron").is_file());
        assert!(p.settings.runtime.proximity);
        assert_eq!(p.path.parent(), Some(temp.as_path()));
        std::fs::remove_dir_all(p.path).unwrap();
    }
    #[test]
    fn starter_optional_props_and_mind_npc() {
        let temp = std::env::temp_dir();
        let mut p = Project::create(
            &format!("starter-optional-{}", Uuid::new_v4()),
            ProjectType::Game,
            &temp,
        )
        .unwrap();
        let starter = Starter {
            player: false,
            proximity: false,
            physics_props: true,
            ai_npc: true,
            ..Starter::default()
        };
        starter.install(&mut p).unwrap();
        let sessions = ProjectSessionRegistry::load_or_legacy(&p.path, p.project_type);
        let active = sessions.active().unwrap();
        let scene =
            SceneGraph::load_ron_checked(&active.path(&p.path, &active.scene_file)).unwrap();
        assert_eq!(
            scene
                .iter()
                .filter(|(id, n)| scene.is_valid_node(*id) && n.name == "Ground")
                .count(),
            1
        );
        for index in 1..=3 {
            let name = format!("PhysicsCrate{index}");
            let crate_node = scene
                .iter()
                .find(|(id, n)| scene.is_valid_node(*id) && n.name == name)
                .map(|(_, n)| n)
                .expect("generated physics crate");
            assert!(crate_node.rigid_body.enabled);
            assert_eq!(crate_node.rigid_body.body_type, RigidBodyType::Dynamic);
            assert!(crate_node.rigid_body.use_gravity);
            assert!((crate_node.rigid_body.mass - CRATE_MASS).abs() < 1e-3);
            assert_eq!(crate_node.collider.collider_type, ColliderType::Aabb);
            assert_eq!(crate_node.collider.aabb.min, Vec3::splat(-0.5));
            assert_eq!(crate_node.collider.aabb.max, Vec3::splat(0.5));
        }
        let (npc_id, npc) = scene
            .iter()
            .find(|(id, n)| scene.is_valid_node(*id) && n.name == "Mind_NPC")
            .expect("generated mind npc");
        assert_eq!(
            npc.mind.as_ref().map(|mind| mind.profile.as_str()),
            Some(MIND_PROFILE)
        );
        assert!(npc.tags.iter().any(|tag| tag == "npc"));
        let yaw = npc.rotation.y.to_radians();
        let forward = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
        let to_origin = Vec3::new(-npc.position.x, 0.0, -npc.position.z).normalize();
        assert!(
            forward.dot(to_origin) > 0.99,
            "starter NPC must face the spawn origin"
        );
        assert!(!npc.rigid_body.enabled);
        assert_eq!(npc.collider.collider_type, ColliderType::None);
        let rig = rig_parts().unwrap();
        assert_eq!(rig.len(), RIG_PART_COUNT);
        assert_eq!(rig.iter().filter(|part| part.link_to.is_some()).count(), 9);
        assert_eq!(npc.children.len(), 1);
        assert_eq!(scene.get(npc.children[0]).unwrap().name, "Body");
        assert_mind_npc_rig(&scene, npc_id, &rig);
        let spine_id = scene.find_node_by_name("Spine").expect("Spine rig part");
        let torso = scene
            .get(scene.find_node_by_name("Torso").unwrap())
            .unwrap();
        assert_eq!(torso.parent, Some(spine_id));
        assert_eq!(
            torso.get_variable("joint_role"),
            Some(&V::Text("Torso".into()))
        );
        assert_eq!(torso.get_variable("link_to"), Some(&V::Text("Neck".into())));
        assert_eq!(torso.get_variable("link_overlap"), Some(&V::Number(1.1)));
        let left_elbow_segment = scene
            .get(scene.find_node_by_name("LeftElbowSegment").unwrap())
            .unwrap();
        assert_eq!(
            left_elbow_segment.get_variable("link_to"),
            Some(&V::Text("LeftHand".into()))
        );
        assert_eq!(
            left_elbow_segment.get_variable("link_overlap"),
            Some(&V::Number(0.5))
        );
        assert!(p
            .path
            .join("assets/foundations/mind/citizen.rafmind")
            .is_file());
        assert!(p
            .path
            .join("assets/foundations/mind/basic.rafaction")
            .is_file());
        assert!(p.path.join("assets/Gameplay/Crate.prefab.ron").is_file());
        assert!(p.path.join("assets/Gameplay/MindNPC.prefab.ron").is_file());
        std::fs::remove_dir_all(p.path).unwrap();
    }
    #[test]
    fn starter_reuses_existing_ground_and_skips_work_when_empty() {
        let temp = std::env::temp_dir();
        let p = Project::create(
            &format!("starter-ground-{}", Uuid::new_v4()),
            ProjectType::Game,
            &temp,
        )
        .unwrap();
        let mut scene = SceneGraph::new();
        let ground = scene.add_root_with_primitive("Ground", Primitive::Cube);
        let spec = Starter {
            physics_props: true,
            ..Starter::default()
        };
        let next = spec.prepare_scene(&scene, &p).unwrap();
        assert_eq!(
            next.iter()
                .filter(|(id, n)| next.is_valid_node(*id) && n.name == "Ground")
                .count(),
            1
        );
        assert_eq!(next.get(ground).unwrap().scale, Vec3::ONE);
        let empty = Starter::default().prepare_scene(&scene, &p).unwrap();
        assert_eq!(empty.len(), scene.len());
        std::fs::remove_dir_all(p.path).unwrap();
    }
    #[test]
    fn starter_mind_npc_rig_survives_save_reopen_and_prefab_roundtrip() {
        let temp = std::env::temp_dir();
        let mut p = Project::create(
            &format!("starter-rig-{}", Uuid::new_v4()),
            ProjectType::Game,
            &temp,
        )
        .unwrap();
        let starter = Starter {
            player: false,
            proximity: false,
            physics_props: false,
            ai_npc: true,
            ..Starter::default()
        };
        starter.install(&mut p).unwrap();
        let rig = rig_parts().unwrap();
        assert_eq!(rig.len(), RIG_PART_COUNT);
        assert_eq!(rig.iter().filter(|part| part.link_to.is_some()).count(), 9);

        let sessions = ProjectSessionRegistry::load_or_legacy(&p.path, p.project_type);
        let active = sessions.active().unwrap();
        let scene_path = active.path(&p.path, &active.scene_file);
        let scene = SceneGraph::load_ron_checked(&scene_path).unwrap();
        let npc_id = scene
            .find_node_by_name("Mind_NPC")
            .expect("Mind_NPC in saved scene");
        let npc_uuid = scene.get(npc_id).unwrap().uuid;
        let saved_rig = assert_mind_npc_rig(&scene, npc_id, &rig);

        p.save().unwrap();
        let reopened = Project::load(&p.path).expect("project must reopen from disk");
        assert_eq!(reopened.id, p.id);
        assert_eq!(reopened.path, p.path);
        let reopened_sessions =
            ProjectSessionRegistry::load_or_legacy(&reopened.path, reopened.project_type);
        let reopened_active = reopened_sessions
            .active()
            .expect("active session after reopen");
        let reopened_scene_path = reopened_active.path(&reopened.path, &reopened_active.scene_file);
        assert_eq!(reopened_scene_path, scene_path);
        let reopened_scene = SceneGraph::load_ron_checked(&reopened_scene_path)
            .expect("scene must reopen from disk");
        let reopened_npc_id = reopened_scene
            .find_node_by_name("Mind_NPC")
            .expect("Mind_NPC after reopen");
        assert_eq!(
            reopened_scene.get(reopened_npc_id).unwrap().uuid,
            npc_uuid,
            "Mind_NPC root UUID must survive save and reopen"
        );
        let reopened_rig = assert_mind_npc_rig(&reopened_scene, reopened_npc_id, &rig);
        assert_eq!(
            reopened_rig
                .iter()
                .map(|(_, uuid)| *uuid)
                .collect::<Vec<_>>(),
            saved_rig.iter().map(|(_, uuid)| *uuid).collect::<Vec<_>>(),
            "every rig piece must keep its UUID and order across save/reopen"
        );

        let prefab_path = reopened.path.join("assets/Gameplay/MindNPC.prefab.ron");
        let prefab_text = std::fs::read_to_string(&prefab_path).expect("MindNPC prefab file");
        let prefab: crate::scene::prefab::ScenePrefab =
            ron::from_str(&prefab_text).expect("MindNPC prefab must parse");
        prefab.validate().expect("MindNPC prefab must validate");
        assert_eq!(prefab.nodes.len(), 1 + RIG_PART_COUNT);
        assert_eq!(prefab.nodes[0].name, "Mind_NPC");
        assert_eq!(prefab.nodes[0].uuid, npc_uuid);

        let mut copy_scene = SceneGraph::new();
        let copy_root = prefab
            .instantiate(&mut copy_scene, None)
            .expect("MindNPC prefab must instantiate");
        assert_ne!(copy_scene.get(copy_root).unwrap().uuid, npc_uuid);
        assert_mind_npc_rig(&copy_scene, copy_root, &rig);
        let unique_uuids: std::collections::HashSet<Uuid> =
            copy_scene.iter().map(|(_, node)| node.uuid).collect();
        assert_eq!(unique_uuids.len(), 1 + RIG_PART_COUNT);

        std::fs::remove_dir_all(&p.path).unwrap();
    }
}
