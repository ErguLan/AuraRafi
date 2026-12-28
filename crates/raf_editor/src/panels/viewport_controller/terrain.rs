use super::*;

impl NativeGameViewportController {
    /// Physical/adaptive scene pixels per logical authoring point.
    pub fn set_camera_helper_pixel_scale(&mut self, scale: f32) {
        self.camera_helper_pixel_scale = scale.clamp(0.1, 8.0);
    }
    pub fn set_project_asset_root(&mut self, project_root: Option<&Path>) {
        let root = project_root.map(Path::to_path_buf);
        if self.project_root != root {
            self.project_root = root;
            self.reset_terrain_preview();
        }
        self.bridge.set_project_asset_root(project_root);
    }

    pub fn set_particle_preview_override(
        &mut self,
        preview: Option<raf_render::particles::ParticlePreviewOverride>,
    ) {
        self.bridge.set_particle_preview_override(preview);
    }

    /// Forces the editor terrain preview to rebuild its node set.
    ///
    /// Reserved for structural changes (project switch, node set, bake,
    /// migration). Authored edits use the narrow page paths below so worker
    /// pools and unrelated resident pages stay alive.
    pub fn invalidate_terrain_preview(&mut self) {
        self.reset_terrain_preview();
    }

    /// Push authored height pages into the live preview.
    ///
    /// Interactive sculpt calls this with the pages it just edited in memory,
    /// so the surface updates before the queued atomic write lands.
    pub(crate) fn apply_terrain_page_edits(
        &mut self,
        reference: &str,
        edits: &[crate::commands::terrain::stroke::TerrainHeightPageEdit],
    ) -> usize {
        if edits.is_empty() {
            return 0;
        }
        let edits: Vec<RuntimeTerrainPageEdit> = edits
            .iter()
            .map(|edit| RuntimeTerrainPageEdit {
                chunk: edit.chunk,
                lod: edit.lod,
                height: edit.page.clone(),
                layers: None,
            })
            .collect();
        let applied = self.terrain_preview.apply_edited_pages(reference, &edits);
        if applied > 0 {
            self.terrain_last_update = Some(Instant::now());
        }
        applied
    }

    /// Reload specific chunks on the worker-first streaming path.
    ///
    /// The previous page stays visible until the replacement arrives, and the
    /// worker pool is reused. Used after paint and other written-page edits.
    pub fn refresh_terrain_pages(&mut self, reference: &str, chunks: &[ChunkCoord]) -> usize {
        let refreshed = self.terrain_preview.refresh_chunks(reference, chunks);
        if refreshed > 0 {
            self.terrain_last_update = Some(Instant::now());
        }
        refreshed
    }

    /// Asset-scoped raycast against the resident preview pages.
    pub fn terrain_raycast_asset(
        &self,
        reference: &str,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> TerrainAssetRaycast {
        self.terrain_preview
            .raycast_asset_local(reference, origin, direction, max_distance_m)
    }

    pub(crate) fn set_terrain_brush(
        &mut self,
        cursor: Option<crate::terrain_workspace::TerrainBrushCursor>,
        viewport: [f32; 2],
    ) -> bool {
        let next = cursor
            .filter(|cursor| cursor.has_surface_footprint())
            .map(|cursor| (cursor, viewport));
        if self.terrain_brush == next {
            return false;
        }
        self.terrain_brush = next;
        true
    }

    /// Raycasts the live terrain preview.
    ///
    /// The editor uses this for the sculpt brush cursor: the cursor must sit
    /// on a real terrain hit, never on an invented position.
    pub fn terrain_raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
    ) -> Option<raf_runtime::terrain::TerrainRayHit> {
        self.terrain_preview
            .raycast(origin, direction, TERRAIN_RAYCAST_DISTANCE_M)
    }

    pub(super) fn reset_terrain_preview(&mut self) {
        self.terrain_preview = RuntimeTerrainSet::default();
        self.terrain_frame_cache.clear();
        self.terrain_signature = None;
        self.terrain_last_update = None;
    }

    /// Reconcile the editor terrain preview with the current scene.
    ///
    /// Preparing reloads node documents and builds the bounded spawn-critical
    /// ring, so it only runs when the terrain node set, their placement or the
    /// project root changes. Steady-state frames advance streaming at most once
    /// every [`TERRAIN_PREVIEW_UPDATE_INTERVAL`]; the runtime keeps the hard
    /// two-page-per-update build budget in either path.
    pub(super) fn sync_terrain_preview(&mut self, scene: &SceneGraph, focus: Vec3) {
        if !self.viewport_active {
            return;
        }
        let Some(root) = self.project_root.clone() else {
            if self.terrain_signature.is_some() || self.terrain_preview.has_nodes() {
                self.reset_terrain_preview();
            }
            return;
        };
        let Some(signature) = terrain_preview_signature(scene, &root) else {
            if self.terrain_signature.is_some() || self.terrain_preview.has_nodes() {
                self.reset_terrain_preview();
            }
            return;
        };
        if self.terrain_signature != Some(signature) {
            self.terrain_preview.prepare(scene, &root, focus);
            self.terrain_signature = Some(signature);
            self.terrain_last_update = Some(Instant::now());
            return;
        }
        let now = Instant::now();
        let due = self.terrain_last_update.is_none_or(|last| {
            now.saturating_duration_since(last) >= TERRAIN_PREVIEW_UPDATE_INTERVAL
        });
        if due {
            self.terrain_preview.update(scene, focus);
            self.terrain_last_update = Some(now);
        }
    }
}
