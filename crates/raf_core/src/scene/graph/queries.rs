//! Read-only scene graph queries, node lookup, and render fingerprints.

use super::{Primitive, SceneGraph, SceneNode, SceneNodeId};

impl SceneGraph {
    /// Get a reference to a node.
    pub fn get(&self, id: SceneNodeId) -> Option<&SceneNode> {
        self.nodes.get(id.0)
    }

    /// Check if an id points to an active node.
    pub fn is_valid_node(&self, id: SceneNodeId) -> bool {
        self.nodes
            .get(id.0)
            .map(|node| !node.name.is_empty())
            .unwrap_or(false)
    }

    /// Find first active node by exact name.
    pub fn find_node_by_name(&self, name: &str) -> Option<SceneNodeId> {
        self.nodes
            .iter()
            .enumerate()
            .find(|(_, node)| !node.name.is_empty() && node.name == name)
            .map(|(index, _)| SceneNodeId(index))
    }

    pub fn node_path(&self, id: SceneNodeId) -> Option<String> {
        if !self.is_valid_node(id) {
            return None;
        }

        let mut segments = Vec::new();
        let mut seen = Vec::new();
        let mut current = Some(id);
        while let Some(node_id) = current {
            if seen.contains(&node_id) {
                return None;
            }
            seen.push(node_id);
            let node = self.nodes.get(node_id.0)?;
            if node.name.is_empty() {
                return None;
            }
            segments.push(node.name.clone());
            current = node.parent;
        }
        segments.reverse();
        Some(format!("/{}", segments.join("/")))
    }

    pub fn find_node_by_path(&self, path: &str) -> Option<SceneNodeId> {
        let normalized = path.trim().trim_matches('/');
        if normalized.is_empty() {
            return None;
        }

        self.iter().find_map(|(id, _)| {
            self.node_path(id)
                .filter(|candidate| candidate.trim_matches('/') == normalized)
                .map(|_| id)
        })
    }

    /// All root node ids.
    pub fn roots(&self) -> &[SceneNodeId] {
        &self.roots
    }

    /// Total node count.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Check if the graph is empty.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Hashes only the scene fields that can change the rendered frame.
    ///
    /// This is deliberately not a persistence hash. It excludes editor-only
    /// metadata such as scripts and variables so an idle viewport can reuse
    /// its retained frame without treating unrelated authoring changes as
    /// renderer invalidations.
    pub fn render_fingerprint(&self) -> u64 {
        // Geometry caching is independent of the small, frequently changing environment.
        self.geometry_render_fingerprint() ^ self.environment.render_fingerprint().rotate_left(17)
    }

    fn geometry_render_fingerprint(&self) -> u64 {
        if let Some(cached) = self.render_cache.get() {
            return cached;
        }
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        mix_render_fingerprint(&mut hash, self.nodes.len() as u64);
        mix_render_fingerprint(&mut hash, self.roots.len() as u64);
        for root in &self.roots {
            mix_render_fingerprint(&mut hash, root.0 as u64);
        }
        for (index, node) in self.nodes.iter().enumerate() {
            mix_node_render_fingerprint(&mut hash, index, node);
        }
        self.render_cache.set(Some(hash));
        hash
    }

    /// Visual fingerprint of one node. Retained editor surfaces use this for
    /// the selected inspector only, so animation of unselected objects no
    /// longer invalidates the whole workbench document.
    pub fn node_render_fingerprint(&self, id: SceneNodeId) -> u64 {
        let Some(node) = self.nodes.get(id.0) else {
            return 0;
        };
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        mix_node_render_fingerprint(&mut hash, id.0, node);
        hash
    }

    /// Fingerprint of hierarchy/authoring structure without animation fields.
    ///
    /// Position, rotation, scale, color, surface and mesh topology are excluded
    /// on purpose: scripts that move vehicles every tick must not rebuild the
    /// editor hierarchy, inspector and its GPU texture table every frame.
    pub fn hierarchy_fingerprint(&self) -> u64 {
        let revision = self.document_revision.get();
        let (cached_revision, cached_hash) = self.hierarchy_cache.get();
        if cached_revision == revision && cached_hash != 0 {
            return cached_hash;
        }
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        mix_render_fingerprint(&mut hash, self.nodes.len() as u64);
        mix_render_fingerprint(&mut hash, self.roots.len() as u64);
        for root in &self.roots {
            mix_render_fingerprint(&mut hash, root.0 as u64);
        }
        for (index, node) in self.nodes.iter().enumerate() {
            mix_render_fingerprint(&mut hash, index as u64);
            mix_render_fingerprint(&mut hash, node.name.len() as u64);
            for byte in node.name.as_bytes() {
                mix_render_fingerprint(&mut hash, u64::from(*byte));
            }
            mix_render_fingerprint(&mut hash, node.visible as u64);
            mix_render_fingerprint(&mut hash, node.is_folder as u64);
            mix_render_fingerprint(&mut hash, node.locked as u64);
            mix_render_fingerprint(&mut hash, primitive_fingerprint(node.primitive));
            mix_render_fingerprint(
                &mut hash,
                node.parent.map(|id| id.0 as u64).unwrap_or(u64::MAX),
            );
            mix_render_fingerprint(&mut hash, node.children.len() as u64);
            for child in &node.children {
                mix_render_fingerprint(&mut hash, child.0 as u64);
            }
            mix_render_fingerprint(
                &mut hash,
                node.entity_index.map(u64::from).unwrap_or(u64::MAX),
            );
            for script in &node.scripts {
                mix_render_fingerprint(&mut hash, script.len() as u64);
                for byte in script.as_bytes() {
                    mix_render_fingerprint(&mut hash, u64::from(*byte));
                }
            }
            mix_render_fingerprint(&mut hash, u64::from(!node.scripts.is_empty()));
            if let Some(mesh) = &node.mesh_asset {
                mix_render_fingerprint(&mut hash, 1);
                mix_render_fingerprint(
                    &mut hash,
                    mesh.node.map(|node| node as u64).unwrap_or(u64::MAX),
                );
                for byte in mesh.path.as_bytes() {
                    mix_render_fingerprint(&mut hash, u64::from(*byte));
                }
            } else {
                mix_render_fingerprint(&mut hash, 0);
            }
            if let Some(mesh) = &node.editable_mesh {
                mix_render_fingerprint(&mut hash, 1);
                mix_render_fingerprint(&mut hash, mesh.revision);
            } else {
                mix_render_fingerprint(&mut hash, 0);
            }
            mix_render_fingerprint(&mut hash, u64::from(node.game_camera.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.light.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.skin.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.animation.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.particle_system.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.audio_source.enabled));
            mix_render_fingerprint(&mut hash, u64::from(node.spawn_marker.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.linked_assembly.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.material.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.terrain.is_some()));
            mix_render_fingerprint(&mut hash, u64::from(node.vehicle.is_some()));
            if let Some(asset) = node.source_asset.as_deref() {
                mix_render_fingerprint(&mut hash, asset.len() as u64);
                for byte in asset.as_bytes() {
                    mix_render_fingerprint(&mut hash, u64::from(*byte));
                }
            }
        }
        self.hierarchy_cache.set((revision, hash));
        hash
    }

    /// Iterate all nodes (flat).
    pub fn iter(&self) -> impl Iterator<Item = (SceneNodeId, &SceneNode)> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (SceneNodeId(i), n))
    }

    /// Collect all valid (visible, non-empty name) node ids.
    pub fn all_valid_ids(&self) -> Vec<SceneNodeId> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.name.is_empty() && n.visible)
            .map(|(i, _)| SceneNodeId(i))
            .collect()
    }

    /// Collect all live node ids, including nodes hidden in the editor.
    ///
    /// A removed node keeps its slot for stable ids but clears its name. This
    /// helper is the shared semantic count used by authoring, Agent context,
    /// CLI and MCP; callers that specifically need renderable nodes should use
    /// all_valid_ids instead.
    pub fn all_live_ids(&self) -> Vec<SceneNodeId> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| !node.name.is_empty())
            .map(|(index, _)| SceneNodeId(index))
            .collect()
    }
}

fn mix_node_render_fingerprint(hash: &mut u64, index: usize, node: &SceneNode) {
    mix_render_fingerprint(hash, index as u64);
    mix_render_fingerprint(hash, (!node.name.is_empty()) as u64);
    if let Some(skin) = &node.skin {
        mix_render_fingerprint(hash, 1);
        mix_render_fingerprint(hash, skin.joints.len() as u64);
        for path in &skin.joints {
            mix_render_fingerprint(hash, path.len() as u64);
            for name in path {
                mix_string_fingerprint(hash, name);
            }
        }
        mix_render_fingerprint(hash, skin.morphs.len() as u64);
        for morph in &skin.morphs {
            mix_string_fingerprint(hash, &morph.name);
            mix_render_fingerprint(hash, u64::from(morph.weight.to_bits()));
        }
    } else {
        mix_render_fingerprint(hash, 0);
    }
    if let Some(grid) = crate::scene::instance_grid::InstanceGrid::from_node(node) {
        for word in [grid.columns,grid.rows,grid.step_x.to_bits(),grid.step_z.to_bits()] {
            mix_render_fingerprint(hash,word as u64);
        }
    }
    mix_render_fingerprint(hash, node.visible as u64);
    mix_render_fingerprint(hash, node.casts_shadows as u64);
    mix_render_fingerprint(hash, node.receives_shadows as u64);
    mix_render_fingerprint(hash, node.is_folder as u64);
    mix_render_fingerprint(hash, primitive_fingerprint(node.primitive));
    mix_render_fingerprint(hash, node.parent.map(|id| id.0 as u64).unwrap_or(u64::MAX));
    mix_render_fingerprint(hash, node.children.len() as u64);
    for child in &node.children {
        mix_render_fingerprint(hash, child.0 as u64);
    }
    for value in [
        node.position.x,
        node.position.y,
        node.position.z,
        node.rotation.x,
        node.rotation.y,
        node.rotation.z,
        node.scale.x,
        node.scale.y,
        node.scale.z,
    ] {
        mix_render_fingerprint(hash, value.to_bits() as u64);
    }
    for channel in [node.color.r, node.color.g, node.color.b, node.color.a] {
        mix_render_fingerprint(hash, channel as u64);
    }
    if let Some(texture) = node.base_color_texture.as_deref() {
        mix_render_fingerprint(hash, texture.len() as u64);
        for byte in texture.as_bytes() {
            mix_render_fingerprint(hash, u64::from(*byte));
        }
    } else {
        mix_render_fingerprint(hash, u64::MAX);
    }
    match &node.light {
        Some(light) => {
            mix_render_fingerprint(hash, 1);
            mix_render_fingerprint(hash, light.kind as u64);
            mix_render_fingerprint(hash, light.enabled as u64);
            mix_render_fingerprint(hash, light.baked as u64);
            mix_render_fingerprint(hash, light.casts_shadows as u64);
            mix_render_fingerprint(hash, light.intensity.to_bits() as u64);
            mix_render_fingerprint(hash, light.range.to_bits() as u64);
            mix_render_fingerprint(hash, light.inner_cone_degrees.to_bits() as u64);
            mix_render_fingerprint(hash, light.outer_cone_degrees.to_bits() as u64);
            for channel in light.color {
                mix_render_fingerprint(hash, channel as u64);
            }
        }
        None => mix_render_fingerprint(hash, 0),
    }
    if let Some(mesh) = &node.mesh_asset {
        mix_render_fingerprint(hash, 1);
        mix_render_fingerprint(hash, mesh.import_scale.to_bits() as u64);
        mix_render_fingerprint(hash, mesh.node.map(|node| node as u64).unwrap_or(u64::MAX));
        for byte in mesh.path.as_bytes() {
            mix_render_fingerprint(hash, u64::from(*byte));
        }
    } else {
        mix_render_fingerprint(hash, 0);
    }
    match &node.editable_mesh {
        Some(mesh) => {
            mix_render_fingerprint(hash, 1);
            mix_render_fingerprint(hash, mesh.revision);
            mix_render_fingerprint(hash, mesh.vertices.len() as u64);
            mix_render_fingerprint(hash, mesh.indices.len() as u64);
            for material in &mesh.material_slots {
                mix_material_fingerprint(hash, Some(material));
            }
            if let Some((min, max)) = mesh.bounds() {
                for value in [min.x, min.y, min.z, max.x, max.y, max.z] {
                    mix_render_fingerprint(hash, value.to_bits() as u64);
                }
            }
        }
        None => mix_render_fingerprint(hash, 0),
    }
    mix_render_fingerprint(hash, node.surface.texture_tiling[0].to_bits() as u64);
    mix_render_fingerprint(hash, node.surface.texture_tiling[1].to_bits() as u64);
    mix_render_fingerprint(hash, node.surface.unlit as u64);
    mix_render_fingerprint(hash, node.surface.double_sided as u64);
    mix_render_fingerprint(
        hash,
        match node.surface.alpha_mode {
            crate::scene::MaterialAlphaMode::Opaque => 0,
            crate::scene::MaterialAlphaMode::Mask => 1,
            crate::scene::MaterialAlphaMode::Blend => 2,
        },
    );
    mix_render_fingerprint(hash, node.surface.alpha_cutoff.to_bits() as u64);
    mix_render_fingerprint(
        hash,
        match node.pivot {
            crate::scene::PivotMode::Center => 0,
            crate::scene::PivotMode::Base => 1,
            crate::scene::PivotMode::Corner => 2,
        },
    );
    mix_material_fingerprint(hash, node.material.as_ref());
    mix_terrain_fingerprint(hash, node.terrain.as_ref());
    mix_vehicle_fingerprint(hash, node.vehicle.as_ref());
}

fn mix_string_fingerprint(hash: &mut u64, value: &str) {
    mix_render_fingerprint(hash, value.len() as u64);
    for byte in value.as_bytes() {
        mix_render_fingerprint(hash, u64::from(*byte));
    }
}

fn mix_material_fingerprint(hash: &mut u64, material: Option<&crate::scene::MaterialRef>) {
    let Some(material) = material else {
        mix_render_fingerprint(hash, 0);
        return;
    };
    mix_render_fingerprint(hash, 1);
    if let Some(path) = material.path.as_deref() {
        mix_string_fingerprint(hash, path);
    } else {
        mix_render_fingerprint(hash, u64::MAX);
    }
    let asset = &material.asset;
    mix_string_fingerprint(hash, &asset.name);
    for value in asset.albedo {
        mix_render_fingerprint(hash, value.to_bits() as u64);
    }
    for value in [
        asset.metallic,
        asset.roughness,
        asset.reflectance,
        asset.emissive_strength,
        asset.normal_scale,
        asset.occlusion_strength,
        asset.alpha_cutoff,
        asset.texture_tiling[0],
        asset.texture_tiling[1],
    ] {
        mix_render_fingerprint(hash, value.to_bits() as u64);
    }
    for value in asset.emissive {
        mix_render_fingerprint(hash, value.to_bits() as u64);
    }
    mix_render_fingerprint(
        hash,
        match asset.alpha_mode {
            crate::scene::MaterialAlphaMode::Opaque => 0,
            crate::scene::MaterialAlphaMode::Mask => 1,
            crate::scene::MaterialAlphaMode::Blend => 2,
        },
    );
    mix_render_fingerprint(hash, asset.double_sided as u64);
    for texture in [
        asset.base_color_texture.as_deref(),
        asset.metallic_roughness_texture.as_deref(),
        asset.normal_texture.as_deref(),
        asset.emissive_texture.as_deref(),
        asset.occlusion_texture.as_deref(),
    ] {
        if let Some(texture) = texture {
            mix_string_fingerprint(hash, texture);
        } else {
            mix_render_fingerprint(hash, u64::MAX);
        }
    }
    if let Some(content_hash) = asset.content_hash.as_deref() {
        mix_string_fingerprint(hash, content_hash);
    } else {
        mix_render_fingerprint(hash, u64::MAX);
    }
}

fn mix_terrain_fingerprint(hash: &mut u64, terrain: Option<&crate::terrain::TerrainComponent>) {
    let Some(terrain) = terrain else {
        mix_render_fingerprint(hash, 0);
        return;
    };
    mix_render_fingerprint(hash, 1);
    mix_string_fingerprint(hash, &terrain.asset.path);
    mix_render_fingerprint(hash, terrain.seed);
    for value in [
        terrain.lod_bias,
        terrain.view_distance_m,
        terrain.height_exaggeration,
    ] {
        mix_render_fingerprint(hash, value.to_bits() as u64);
    }
    mix_render_fingerprint(hash, terrain.collision as u64);
}

fn mix_vehicle_fingerprint(hash: &mut u64, vehicle: Option<&crate::scene::joint::VehicleConfig>) {
    let Some(vehicle) = vehicle else {
        mix_render_fingerprint(hash, 0);
        return;
    };
    mix_render_fingerprint(hash, 1);
    for value in [
        vehicle.base_torque,
        vehicle.final_drive,
        vehicle.wheelbase,
        vehicle.track,
        vehicle.max_steer_angle,
        vehicle.steer_speed,
        vehicle.brake_torque,
        vehicle.handbrake_torque,
        vehicle.idle_rpm,
        vehicle.max_engine_rpm,
    ] {
        mix_render_fingerprint(hash, value.to_bits() as u64);
    }
    mix_render_fingerprint(hash, vehicle.gears.len() as u64);
    for gear in &vehicle.gears {
        mix_render_fingerprint(hash, gear.to_bits() as u64);
    }
    mix_render_fingerprint(hash, vehicle.torque_curve.len() as u64);
    for point in &vehicle.torque_curve {
        mix_render_fingerprint(hash, point.rpm.to_bits() as u64);
        mix_render_fingerprint(hash, point.torque.to_bits() as u64);
    }
    mix_render_fingerprint(hash, vehicle.wheels.len() as u64);
    for wheel in &vehicle.wheels {
        for value in [
            wheel.local_position.x,
            wheel.local_position.y,
            wheel.local_position.z,
            wheel.radius,
            wheel.suspension_rest_length,
            wheel.suspension_travel,
            wheel.suspension_stiffness,
            wheel.suspension_damping,
            wheel.tire_friction,
            wheel.anti_roll,
        ] {
            mix_render_fingerprint(hash, value.to_bits() as u64);
        }
        mix_render_fingerprint(hash, wheel.steer as u64);
        mix_render_fingerprint(hash, wheel.drive as u64);
        mix_render_fingerprint(hash, wheel.brake as u64);
    }
}

fn mix_render_fingerprint(hash: &mut u64, value: u64) {
    *hash ^= value;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_alpha_changes_invalidate_the_render_fingerprint() {
        let mut scene = SceneGraph::new();
        let node = scene.add_root_with_primitive("Alpha", Primitive::Cube);
        let initial = scene.render_fingerprint();

        scene.get_mut(node).unwrap().surface.alpha_mode = crate::scene::MaterialAlphaMode::Blend;
        let blend = scene.render_fingerprint();
        assert_ne!(blend, initial);

        scene.get_mut(node).unwrap().surface.alpha_cutoff = 0.25;
        assert_ne!(scene.render_fingerprint(), blend);
    }
}

fn primitive_fingerprint(primitive: Primitive) -> u64 {
    match primitive {
        Primitive::Empty => 0,
        Primitive::Cube => 1,
        Primitive::Sphere => 2,
        Primitive::Plane => 3,
        Primitive::Cylinder => 4,
        Primitive::Capsule => 5,
        Primitive::Wedge => 6,
        Primitive::Torus => 7,
        Primitive::Prism => 8,
        Primitive::Sphere2D => 9,
    }
}
