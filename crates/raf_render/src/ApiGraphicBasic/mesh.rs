use glam::Vec3;

/// A standard vertex definition for the basic graphics API.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BasicVertex {
    /// 3D position of the vertex.
    pub position: Vec3,
    /// Normal vector for lighting calculations.
    pub normal: Vec3,
    /// Primary texture mapping coordinates.
    pub uv: [f32; 2],
    /// Secondary texture coordinates used by material occlusion. Imported
    /// meshes without TEXCOORD_1 copy UV0 here, so AO keeps its appearance.
    pub uv1: [f32; 2],
}

impl Default for BasicVertex {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            normal: Vec3::ZERO,
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
        }
    }
}

/// A unified geometry container that holds vertex and index data.
/// Can be drawn on both CPU and GPU backends.
#[derive(Debug, Clone)]
pub struct BasicMesh {
    /// List of vertices.
    pub vertices: Vec<BasicVertex>,
    /// List of indices for triangle indexing.
    pub indices: Vec<u32>,
    /// Optional per-vertex linear RGBA. When present it must match
    /// `vertices.len()`; consumers fall back to the command tint otherwise.
    pub colors: Option<Vec<[f32; 4]>>,
    /// Optional per-vertex terrain layer weights in channel order. When
    /// present it must match `vertices.len()`. A zero vector is the marker
    /// for flat surfaces (for example road ribbons) that live in the same
    /// chunk mesh and keep their vertex color.
    pub layer_weights: Option<Vec<[f32; 4]>>,
}

impl BasicMesh {
    /// Create a new basic mesh without per-vertex colors.
    pub fn new(vertices: Vec<BasicVertex>, indices: Vec<u32>) -> Self {
        Self {
            vertices,
            indices,
            colors: None,
            layer_weights: None,
        }
    }

    /// Attach per-vertex terrain layer weights. A length mismatch is rejected
    /// instead of leaving a partially addressable weight buffer.
    pub fn with_layer_weights(mut self, weights: Vec<[f32; 4]>) -> Self {
        if weights.len() == self.vertices.len() {
            self.layer_weights = Some(weights);
        }
        self
    }

    /// True when a layer-weight attribute exists and covers every vertex.
    pub fn has_layer_weights(&self) -> bool {
        self.layer_weights
            .as_ref()
            .is_some_and(|weights| weights.len() == self.vertices.len())
    }

    /// Per-vertex terrain layer weights when the attribute is fully
    /// addressable. Non-terrain meshes return `None`.
    pub fn layer_weights_at(&self, index: usize) -> Option<[f32; 4]> {
        self.layer_weights.as_ref()?.get(index).copied()
    }

    /// Attach per-vertex colors. A length mismatch is rejected instead of
    /// leaving a partially addressable color buffer.
    pub fn with_colors(mut self, colors: Vec<[f32; 4]>) -> Self {
        if colors.len() == self.vertices.len() {
            self.colors = Some(colors);
        }
        self
    }

    /// Create a mesh with optional per-vertex colors already validated.
    pub fn new_with_colors(
        vertices: Vec<BasicVertex>,
        indices: Vec<u32>,
        colors: Vec<[f32; 4]>,
    ) -> Self {
        Self::new(vertices, indices).with_colors(colors)
    }

    /// Replace the per-vertex colors. Returns `false` and keeps the current
    /// state when the sample count does not match the vertex count.
    pub fn set_colors(&mut self, colors: Vec<[f32; 4]>) -> bool {
        if colors.len() != self.vertices.len() {
            return false;
        }
        self.colors = Some(colors);
        true
    }

    /// Per-vertex color when the attribute exists and is fully addressable.
    pub fn color(&self, index: usize) -> Option<[f32; 4]> {
        self.colors.as_ref()?.get(index).copied()
    }

    /// True when a color attribute exists and covers every vertex.
    pub fn has_vertex_colors(&self) -> bool {
        self.colors
            .as_ref()
            .is_some_and(|colors| colors.len() == self.vertices.len())
    }

    /// Three collapsed vertices and one degenerate triangle.
    ///
    /// Fixed-slot producers upload this payload for an unassigned slot: the
    /// slot stays drawable and patchable without rasterizing anything, so
    /// chunk residency never changes the retained packet topology.
    pub fn degenerate() -> Self {
        let vertex = BasicVertex {
            position: Vec3::ZERO,
            normal: Vec3::Y,
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
        };
        Self::new(vec![vertex; 3], vec![0, 0, 0])
    }

    /// Helper to construct a mesh from raw positions and indices (generating flat normals).
    pub fn from_positions(positions: &[Vec3], indices: &[u32]) -> Self {
        let mut vertices = Vec::with_capacity(positions.len());
        for &pos in positions {
            vertices.push(BasicVertex {
                position: pos,
                normal: Vec3::ZERO,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
            });
        }

        // Recompute flat normals
        for chunk in indices.chunks_exact(3) {
            let i0 = chunk[0] as usize;
            let i1 = chunk[1] as usize;
            let i2 = chunk[2] as usize;

            if i0 < vertices.len() && i1 < vertices.len() && i2 < vertices.len() {
                let p0 = vertices[i0].position;
                let p1 = vertices[i1].position;
                let p2 = vertices[i2].position;

                let u = p1 - p0;
                let v = p2 - p0;
                let normal = u.cross(v).normalize_or_zero();

                vertices[i0].normal += normal;
                vertices[i1].normal += normal;
                vertices[i2].normal += normal;
            }
        }

        for v in &mut vertices {
            v.normal = v.normal.normalize_or_zero();
        }

        Self {
            vertices,
            indices: indices.to_vec(),
            colors: None,
            layer_weights: None,
        }
    }
}
