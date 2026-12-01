//! Per-project rendering configuration.
//!
//! ALL advanced features are OFF by default (potato mode).
//! Users opt-in via project settings. Zero cost when disabled:
//! no GPU memory, no extra draw calls, no shader compilation.
//!
//! The engine now follows the global render execution policy. GPU-backed
//! surfaces are preferred in Auto/GPU-first modes, but project-level GPU
//! toggles still gate heavier advanced features.

use raf_core::config::{RenderExecutionPolicy, RenderPreset};
use serde::{Deserialize, Serialize};

/// Complete rendering configuration for a project.
/// Serialized alongside project settings.
/// DEFAULT = everything off = potato mode = fast startup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderConfig {
    // -- Backend selection --
    /// Project preference for GPU-backed rendering work.
    ///
    /// This does **not** select the process backend. Backend selection is the
    /// global `RenderExecutionPolicy` (Auto/GpuPreferred => GPU, CpuOnly =>
    /// CPU recovery). `use_gpu = false` only keeps optional GPU-heavy project
    /// features off (potato / advanced-feature gate).
    /// Default: false (potato mode).
    pub use_gpu: bool,

    // -- Lighting --
    /// Enable specular highlights on surfaces.
    /// Cost: negligible (one dot product per face). Default: false.
    pub specular_enabled: bool,
    /// Maximum number of point lights evaluated per frame.
    /// 0 = only directional light. Default: 0.
    pub max_point_lights: u32,
    /// Ambient light intensity (0.0 = pitch black, 1.0 = fully lit).
    /// Default: 0.3.
    pub ambient_intensity: f32,

    // -- Shadows --
    /// Enable shadow mapping. Requires GPU backend.
    /// Default: false.
    pub shadows_enabled: bool,
    /// Shadow map resolution (256, 512, 1024, 2048).
    /// Higher = sharper shadows, more VRAM. Default: 512.
    pub shadow_resolution: u32,

    // -- Post-processing --
    /// Enable bloom/glow effect.
    /// Cost: low (additive blend pass). Default: false.
    pub bloom_enabled: bool,
    /// Bloom intensity (0.0 - 1.0). Default: 0.3.
    pub bloom_intensity: f32,
    /// Enable screen-space ambient occlusion.
    /// Cost: medium (requires depth buffer). Default: false.
    pub ssao_enabled: bool,
    /// SSAO radius. Default: 0.5.
    pub ssao_radius: f32,
    /// Enable fog (distance-based color blending).
    /// Cost: negligible. Default: false.
    pub fog_enabled: bool,
    /// Fog color [R, G, B]. Default: dark gray.
    pub fog_color: [f32; 3],
    /// Fog start distance. Default: 20.0.
    pub fog_start: f32,
    /// Fog end distance (fully opaque). Default: 50.0.
    pub fog_end: f32,

    // -- Anti-aliasing --
    /// Anti-aliasing mode. Default: None.
    pub anti_aliasing: AntiAliasingMode,

    // -- Textures --
    /// Enable texture loading and UV mapping.
    /// Cost: memory for loaded images. Default: false.
    pub textures_enabled: bool,
    /// Maximum texture resolution (auto-downscale if larger).
    /// Default: 512 (potato-friendly).
    pub max_texture_size: u32,

    // -- Advanced (future) --
    /// Enable PBR materials (metallic/roughness).
    /// Requires GPU backend. Default: false.
    pub pbr_enabled: bool,
    /// Enable real-time reflections.
    /// Heavy. Requires GPU backend. Default: false.
    pub reflections_enabled: bool,
    /// Enable ray-tracing features (Complement Trace).
    /// Very heavy. Requires RTX hardware. Default: false.
    pub raytrace_enabled: bool,
    /// Enable GPU vertex deformation (cloth, hair, vegetation).
    /// Requires GPU backend. Default: false.
    pub gpu_deform_enabled: bool,

    // -- Performance limits --
    /// Advisory triangle workload used to size optional systems and tooling.
    /// It is never permission to discard visible editor geometry.
    pub max_triangles: u32,
    /// Work budget in milliseconds for rendering detail.
    ///
    /// Exceeding it auto-reduces quality (scale, picking, LOD). It is not a
    /// presentation FPS cap: FrameScheduler / `fps_limit` own pacing. Potato
    /// may use a larger work budget without lowering interactive FPS targets.
    /// Default: 33 (quality reduction threshold, not a 30 FPS product target).
    pub frame_budget_ms: f32,

    // -- Depth accuracy (v0.8.0) --
    /// Use software Z-buffer instead of painter's algorithm.
    /// Eliminates interpenetration artifacts.
    /// Cost: CPU rasterization per pixel. Default: false.
    pub depth_accurate: bool,
    /// Resolution scale for software Z-buffer (0.25 - 1.0).
    /// 0.5 = half resolution, 4x fewer pixels. Default: 0.5.
    pub depth_resolution_scale: f32,

    // -- Selection (v0.8.0) --
    /// Show selection outline on selected entities.
    /// Default: true (always on, lightweight).
    pub selection_outline: bool,
    /// Selection outline color [R, G, B, A]. Default: orange.
    pub selection_outline_color: [u8; 4],
}

/// Anti-aliasing modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AntiAliasingMode {
    /// No anti-aliasing. Fastest. Default.
    None,
    /// Fast approximate anti-aliasing (post-process).
    /// Cost: low.
    Fxaa,
    /// Multi-sample anti-aliasing (4x).
    /// Cost: medium (4x framebuffer memory).
    Msaa4x,
}

/// Lightweight resource profile derived from a render config.
///
/// This is intentionally advisory. It gives editor UI, runtime scheduling, and
/// future systems one place to ask "how much should this tier spend?" without
/// duplicating renderer flags across panels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderResourceProfile {
    pub max_triangles: u32,
    pub frame_budget_ms: f32,
    pub preferred_surface_scale: f32,
    pub max_texture_size: u32,
    pub shadow_resolution: u32,
    pub max_point_lights: u32,
    pub post_process_passes: u8,
    pub gpu_feature_passes: u8,
    pub particle_budget: u32,
    pub skeletal_animation_budget: u32,
    pub pbr_enabled: bool,
    pub requires_gpu: bool,
}

impl RenderResourceProfile {
    pub fn estimated_surface_pixels(&self, width: u32, height: u32) -> u64 {
        let scale = self.preferred_surface_scale.clamp(0.25, 1.0);
        let scaled_width = ((width as f32) * scale).ceil().max(1.0) as u64;
        let scaled_height = ((height as f32) * scale).ceil().max(1.0) as u64;
        scaled_width * scaled_height
    }
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            // Everything OFF = potato mode.
            use_gpu: false,
            specular_enabled: false,
            max_point_lights: 0,
            ambient_intensity: 0.3,
            shadows_enabled: false,
            shadow_resolution: 512,
            bloom_enabled: false,
            bloom_intensity: 0.3,
            ssao_enabled: false,
            ssao_radius: 0.5,
            fog_enabled: false,
            fog_color: [0.15, 0.15, 0.18],
            fog_start: 20.0,
            fog_end: 50.0,
            anti_aliasing: AntiAliasingMode::None,
            textures_enabled: false,
            max_texture_size: 512,
            pbr_enabled: false,
            reflections_enabled: false,
            raytrace_enabled: false,
            gpu_deform_enabled: false,
            max_triangles: 10_000,
            frame_budget_ms: 33.0,
            depth_accurate: false,
            depth_resolution_scale: 0.5,
            selection_outline: true,
            selection_outline_color: [255, 160, 40, 255],
        }
    }
}

impl RenderConfig {
    /// Fixed lightweight profile for the active editor stabilization path.
    ///
    /// GPU hardware remains the preferred ApiGraphicBasic executor, including
    /// integrated GPUs. This profile only disables optional expensive work and
    /// lowers the preferred surface scale; it does not cap scene visibility.
    pub fn editor_lightweight() -> Self {
        Self::potato()
    }

    /// Build a config from the persisted project preset.
    pub fn for_preset(preset: RenderPreset) -> Self {
        match preset {
            RenderPreset::Potato => Self::potato(),
            RenderPreset::Low => Self::low(),
            RenderPreset::Medium => Self::medium(),
            RenderPreset::High => Self::high(),
        }
    }

    fn disable_gpu_only_features(&mut self) {
        self.use_gpu = false;
        self.shadows_enabled = false;
        self.ssao_enabled = false;
        self.pbr_enabled = false;
        self.reflections_enabled = false;
        self.raytrace_enabled = false;
        self.gpu_deform_enabled = false;

        if self.anti_aliasing == AntiAliasingMode::Msaa4x {
            self.anti_aliasing = AntiAliasingMode::Fxaa;
        }
    }

    /// Potato preset: absolute minimum optional work; presentation FPS stays free.
    pub fn potato() -> Self {
        Self {
            max_triangles: 2_000,
            frame_budget_ms: 50.0, // quality reduction threshold, not an FPS cap
            max_texture_size: 256,
            ambient_intensity: 0.4,
            ..Default::default()
        }
    }

    /// Low preset: specular lighting, fog, basic textures.
    pub fn low() -> Self {
        Self {
            specular_enabled: true,
            fog_enabled: true,
            textures_enabled: true,
            max_texture_size: 512,
            max_point_lights: 8,
            max_triangles: 20_000,
            frame_budget_ms: 33.0,
            ambient_intensity: 0.25,
            depth_accurate: true,
            ..Default::default()
        }
    }

    /// Medium preset: GPU rendering, shadows, bloom, FXAA.
    pub fn medium() -> Self {
        Self {
            use_gpu: true,
            specular_enabled: true,
            max_point_lights: 12,
            shadows_enabled: true,
            shadow_resolution: 1024,
            bloom_enabled: true,
            bloom_intensity: 0.3,
            fog_enabled: true,
            anti_aliasing: AntiAliasingMode::Fxaa,
            textures_enabled: true,
            max_texture_size: 1024,
            pbr_enabled: true,
            max_triangles: 100_000,
            frame_budget_ms: 16.6,
            ambient_intensity: 0.15,
            depth_accurate: true,
            depth_resolution_scale: 0.75,
            ..Default::default()
        }
    }

    /// High preset: everything on, RTX-ready.
    pub fn high() -> Self {
        Self {
            use_gpu: true,
            specular_enabled: true,
            max_point_lights: 16,
            shadows_enabled: true,
            shadow_resolution: 2048,
            bloom_enabled: true,
            bloom_intensity: 0.4,
            ssao_enabled: true,
            ssao_radius: 0.5,
            fog_enabled: true,
            anti_aliasing: AntiAliasingMode::Msaa4x,
            textures_enabled: true,
            max_texture_size: 2048,
            pbr_enabled: true,
            reflections_enabled: true,
            raytrace_enabled: false, // Requires explicit RTX opt-in
            gpu_deform_enabled: true,
            max_triangles: 500_000,
            frame_budget_ms: 16.6,
            ambient_intensity: 0.1,
            depth_accurate: true,
            depth_resolution_scale: 1.0,
            ..Default::default()
        }
    }

    /// Clamp GPU-dependent options according to the engine execution policy.
    pub fn apply_execution_policy(&mut self, policy: RenderExecutionPolicy) {
        if matches!(policy, RenderExecutionPolicy::CpuOnly) {
            self.disable_gpu_only_features();
        }
    }

    /// Clamp advanced GPU-heavy project options when the project disallows them.
    pub fn apply_project_gpu_gate(&mut self, allow_advanced_gpu_features: bool) {
        if !allow_advanced_gpu_features {
            self.disable_gpu_only_features();
        }
    }

    /// Check if any GPU-dependent feature is enabled.
    pub fn requires_gpu(&self) -> bool {
        self.use_gpu
            || self.shadows_enabled
            || self.ssao_enabled
            || self.pbr_enabled
            || self.reflections_enabled
            || self.raytrace_enabled
            || self.gpu_deform_enabled
    }

    /// Count how many expensive features are active (for status display).
    pub fn active_feature_count(&self) -> u32 {
        let mut count = 0;
        if self.use_gpu {
            count += 1;
        }
        if self.specular_enabled {
            count += 1;
        }
        if self.max_point_lights > 0 {
            count += 1;
        }
        if self.shadows_enabled {
            count += 1;
        }
        if self.bloom_enabled {
            count += 1;
        }
        if self.ssao_enabled {
            count += 1;
        }
        if self.fog_enabled {
            count += 1;
        }
        if self.anti_aliasing != AntiAliasingMode::None {
            count += 1;
        }
        if self.textures_enabled {
            count += 1;
        }
        if self.pbr_enabled {
            count += 1;
        }
        if self.reflections_enabled {
            count += 1;
        }
        if self.raytrace_enabled {
            count += 1;
        }
        if self.gpu_deform_enabled {
            count += 1;
        }
        if self.depth_accurate {
            count += 1;
        }
        count
    }

    /// Derive the resource budget implied by the current config.
    pub fn resource_profile(&self) -> RenderResourceProfile {
        let post_process_passes = u8::from(self.bloom_enabled)
            + u8::from(self.ssao_enabled)
            + u8::from(self.anti_aliasing != AntiAliasingMode::None);

        let gpu_feature_passes = u8::from(self.shadows_enabled)
            + u8::from(self.pbr_enabled)
            + u8::from(self.reflections_enabled)
            + u8::from(self.raytrace_enabled)
            + u8::from(self.gpu_deform_enabled);

        let preferred_surface_scale = if self.frame_budget_ms >= 45.0 {
            0.75
        } else if self.max_triangles <= 20_000 {
            0.9
        } else {
            1.0
        };

        let particle_budget = if self.max_triangles <= 2_000 {
            0
        } else if self.requires_gpu() {
            (self.max_triangles / 20).min(20_000)
        } else {
            (self.max_triangles / 50).min(1_000)
        };

        let skeletal_animation_budget = if self.pbr_enabled || self.gpu_deform_enabled {
            (self.max_triangles / 10_000).clamp(1, 64)
        } else if self.max_triangles >= 20_000 {
            4
        } else {
            0
        };

        RenderResourceProfile {
            max_triangles: self.max_triangles,
            frame_budget_ms: self.frame_budget_ms,
            preferred_surface_scale,
            max_texture_size: self.max_texture_size,
            shadow_resolution: if self.shadows_enabled {
                self.shadow_resolution
            } else {
                0
            },
            max_point_lights: self.max_point_lights,
            post_process_passes,
            gpu_feature_passes,
            particle_budget,
            skeletal_animation_budget,
            pbr_enabled: self.pbr_enabled,
            requires_gpu: self.requires_gpu(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lighting_profiles_are_exact_and_monotonic() {
        let potato = RenderConfig::potato().resource_profile();
        let low = RenderConfig::low().resource_profile();
        let medium = RenderConfig::medium().resource_profile();
        let high = RenderConfig::high().resource_profile();

        assert_eq!(potato.max_point_lights, 0);
        assert_eq!(low.max_point_lights, 8);
        assert_eq!(medium.max_point_lights, 12);
        assert_eq!(high.max_point_lights, 16);
        assert!(potato.max_point_lights <= low.max_point_lights);
        assert!(low.max_point_lights <= medium.max_point_lights);
        assert!(medium.max_point_lights <= high.max_point_lights);
        assert_eq!(high.max_point_lights, 16);
    }

    #[test]
    fn cpu_policy_disables_gpu_features() {
        let mut config = RenderConfig::high();
        config.apply_execution_policy(RenderExecutionPolicy::CpuOnly);

        assert!(!config.requires_gpu());
        assert_eq!(config.anti_aliasing, AntiAliasingMode::Fxaa);
    }

    #[test]
    fn project_gpu_gate_disables_advanced_gpu_features() {
        let mut config = RenderConfig::medium();
        config.apply_project_gpu_gate(false);

        assert!(!config.use_gpu);
        assert!(!config.pbr_enabled);
        assert!(!config.gpu_deform_enabled);
    }

    #[test]
    fn preset_constructor_matches_named_presets() {
        assert_eq!(
            RenderConfig::for_preset(RenderPreset::Potato).max_triangles,
            2_000
        );
        assert_eq!(
            RenderConfig::for_preset(RenderPreset::Low).max_texture_size,
            512
        );
        assert_eq!(
            RenderConfig::for_preset(RenderPreset::Medium).shadow_resolution,
            1024
        );
        assert_eq!(
            RenderConfig::for_preset(RenderPreset::High).max_texture_size,
            2048
        );
    }

    #[test]
    fn potato_profile_has_no_gpu_cost() {
        let profile = RenderConfig::potato().resource_profile();

        assert!(!profile.requires_gpu);
        assert_eq!(profile.shadow_resolution, 0);
        assert_eq!(profile.post_process_passes, 0);
        assert_eq!(profile.particle_budget, 0);
        assert_eq!(profile.estimated_surface_pixels(100, 80), 60 * 75);
    }

    #[test]
    fn editor_lightweight_profile_keeps_optional_work_disabled() {
        let config = RenderConfig::editor_lightweight();
        let profile = config.resource_profile();

        assert!(!config.shadows_enabled);
        assert!(!config.bloom_enabled);
        assert!(!config.pbr_enabled);
        assert_eq!(profile.preferred_surface_scale, 0.75);
    }

    #[test]
    fn medium_profile_exposes_gpu_budget() {
        let profile = RenderConfig::medium().resource_profile();

        assert!(profile.requires_gpu);
        assert_eq!(profile.shadow_resolution, 1024);
        assert!(profile.post_process_passes >= 2);
        assert!(profile.particle_budget > 0);
        assert!(profile.pbr_enabled);
    }
}
