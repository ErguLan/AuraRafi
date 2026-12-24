//! Explicit static groups with one cheaper, authored proxy child. The choice
//! precedes mesh resolution and material uploads. It never changes simulation.
use super::{
    GeometryDetailMode, HashMap, HashSet, Primitive, SceneGraph, SceneNodeId, Vec3,
    WorldTransformCache,
};
use raf_core::scene::VariableValue;

#[derive(Default)]
pub(super) struct Groups {
    members: HashMap<SceneNodeId, usize>,
    groups: Vec<Group>,
}

struct Group {
    root: SceneNodeId,
    proxy: SceneNodeId,
    distance: f32,
    origin: Vec3,
    far: bool,
    editing: bool,
}

impl Groups {
    pub fn rebuild(&mut self, scene: &SceneGraph, transforms: &WorldTransformCache) {
        self.members.clear();
        self.groups.clear();
        for (root, parent) in scene.iter() {
            if parent.children.len() < 2 || parent.primitive != Primitive::Empty {
                continue;
            }
            let Some(VariableValue::Number(distance)) = parent.get_variable("hlod_distance") else {
                continue;
            };
            if !distance.is_finite() || *distance <= 0. {
                continue;
            }
            let Some(matrix) = transforms.world_matrix(root) else {
                continue;
            };
            let mut proxy = None;
            let valid = parent.children.iter().all(|&id| {
                let Some(node) = scene.get(id) else {
                    return false;
                };
                if !node.children.is_empty() || node.skin.is_some() || node.billboard.is_some() {
                    return false;
                }
                if matches!(
                    node.get_variable("hlod_proxy"),
                    Some(VariableValue::Bool(true))
                ) {
                    // An unresolved external reference must never hide detail.
                    if !node.visible
                        || (node.primitive == Primitive::Empty && node.editable_mesh.is_none())
                        || node.mesh_asset.is_some()
                        || proxy.replace(id).is_some()
                    {
                        return false;
                    }
                }
                true
            });
            let Some(proxy) = proxy.filter(|_| valid) else {
                continue;
            };
            let index = self.groups.len();
            self.members
                .extend(parent.children.iter().map(|&id| (id, index)));
            self.groups.push(Group {
                root,
                proxy,
                distance: *distance,
                origin: matrix.w_axis.truncate(),
                far: false,
                editing: false,
            });
        }
    }

    pub fn update(
        &mut self,
        eye: Vec3,
        detail: GeometryDetailMode,
        freeze: bool,
        selection: &HashSet<SceneNodeId>,
        editing: Option<SceneNodeId>,
    ) {
        if self.groups.is_empty() {
            return;
        }
        for group in &mut self.groups {
            group.editing = selection.contains(&group.root);
            if detail == GeometryDetailMode::Detailed {
                group.far = false;
            } else if !freeze {
                let range = group.distance * if group.far { 0.90 } else { 1.0 };
                group.far = eye.distance_squared(group.origin) > range * range;
            }
        }
        for id in selection.iter().copied().chain(editing) {
            if let Some(&index) = self.members.get(&id) {
                self.groups[index].editing = true;
            }
        }
    }

    // Retain the authored detail in the shadow cache regardless of distance.
    // A camera transition must never submit both silhouettes.
    #[inline]
    pub fn is_proxy(&self, id: SceneNodeId) -> bool {
        !self.groups.is_empty()
            && self
                .members
                .get(&id)
                .is_some_and(|&i| self.groups[i].proxy == id)
    }

    #[inline]
    pub fn hidden(&self, id: SceneNodeId) -> bool {
        if self.groups.is_empty() {
            return false;
        }
        let Some(&index) = self.members.get(&id) else {
            return false;
        };
        let group = &self.groups[index];
        (group.far && !group.editing) != (group.proxy == id)
    }
}

#[test]
fn authored_hlod_hysteresis_selection_and_detail() {
    let mut scene = SceneGraph::new();
    let parent = scene.add_root_with_primitive("group", Primitive::Empty);
    let detail = scene.add_child_with_primitive(parent, "detail", Primitive::Sphere);
    let proxy = scene.add_child_with_primitive(parent, "proxy", Primitive::Cube);
    scene
        .get_mut(parent)
        .unwrap()
        .set_variable("hlod_distance", VariableValue::Number(10.));
    scene
        .get_mut(proxy)
        .unwrap()
        .set_variable("hlod_proxy", VariableValue::Bool(true));
    let mut groups = Groups::default();
    groups.rebuild(&scene, &WorldTransformCache::build(&scene));
    for (z, far) in [(8., false), (11., true), (9.5, true), (8., false)] {
        groups.update(
            Vec3::Z * z,
            GeometryDetailMode::Adaptive,
            false,
            &HashSet::new(),
            None,
        );
        assert_eq!(groups.hidden(detail), far);
        assert_eq!(groups.hidden(proxy), !far);
    }
    groups.update(
        Vec3::Z * 20.,
        GeometryDetailMode::Adaptive,
        false,
        &HashSet::from([detail]),
        None,
    );
    assert!(!groups.hidden(detail) && groups.hidden(proxy));
    groups.update(
        Vec3::Z * 20.,
        GeometryDetailMode::Detailed,
        false,
        &HashSet::new(),
        None,
    );
    assert!(!groups.hidden(detail) && groups.hidden(proxy));
}
