//! Common ABI and camera history for depth-aware HDR output.
use crate::{Frame, RasterUniforms};
use glam::{Mat4, Vec3};
pub(super) const SOURCE: &str = concat!(
    include_str!("../shaders/tonemap.wgsl"),
    include_str!("../shaders/edge_resolve.wgsl"),
    include_str!("../shaders/temporal.wgsl"),
    include_str!("../shaders/screen_lighting.wgsl"),
);

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ResolveParams {
    to_previous: [f32; 16],
    viewport: [f32; 4],
    control: [u32; 4],
    inverse_vp: [f32; 16],
    eye: [f32; 4],
    sun: [f32; 4],
    sunlight: [f32; 4],
    effects: [u32; 4],
    vp: [f32; 16],
    lamps: [[f32; 4]; 8],
}

#[derive(Default)]
pub(super) struct ResolveState {
    previous: Option<(Mat4, [u32; 4], crate::ScreenLighting)>,
    phase: usize,
    last_sample: Option<std::time::Instant>,
}

impl ResolveState {
    pub fn prepare(
        &mut self,
        frame: &Frame,
        extent: [u32; 2],
        uniforms: &mut RasterUniforms,
        temporal: bool,
    ) -> ResolveParams {
        const JITTER: [[f32; 2]; 4] = [
            [-0.375, -0.125],
            [0.125, -0.375],
            [0.375, 0.125],
            [-0.125, 0.375],
        ];
        let viewport = frame.viewport_rect(extent);
        let [x, y] = if temporal {
            JITTER[self.phase]
        } else {
            [0.; 2]
        };
        let m = Mat4::from_cols_array_2d(&frame.view_projection);
        let vp = Mat4::from_translation(Vec3::new(
            2. * x / viewport.width.max(1.),
            2. * y / viewport.height.max(1.),
            0.,
        )) * m;
        uniforms.view_projection = vp.to_cols_array_2d();
        // Exact signed eighth-pixel offsets in two biased 3-bit fields.
        // The overlay vertex path cancels the camera phase after resolve.
        uniforms.eye[3] = if temporal {
            (x * 8. + 4.) + (y * 8. + 4.) * 8.
        } else {
            0.
        };
        let effects = frame.screen_lighting;
        let inverse = vp.inverse();
        let previous = self
            .previous
            .filter(|(_, rect, mode)| *rect == viewport.pixels && *mode == effects);
        let enabled = if inverse.is_finite() {
            effects
        } else {
            Default::default()
        };
        let reproject = previous.map_or(Mat4::IDENTITY, |(last, _, _)| last * inverse);
        let valid = previous.is_some() && reproject.is_finite();
        let now = std::time::Instant::now();
        let last_sample = self.last_sample;
        let meter_enabled = temporal && frame.auto_exposure;
        self.last_sample = meter_enabled.then_some(now);
        let dt = last_sample.map_or(0., |last| now.duration_since(last).as_secs_f32().min(0.1));
        let meter = if !meter_enabled {
            0u32
        } else if !valid || last_sample.is_none() {
            1
        } else {
            2
        };
        let mut lamps = [[0.; 4]; 8];
        if enabled.volumetric_fog {
            let count = (frame.light_counts[0] as usize).min(2) * 4;
            lamps[..count].copy_from_slice(&frame.lights[..count]);
        }
        let params = ResolveParams {
            lamps,
            to_previous: reproject.to_cols_array(),
            viewport: [viewport.x, viewport.y, viewport.width, viewport.height],
            control: [
                (self.phase % 2) as u32,
                u32::from(valid),
                meter,
                dt.to_bits(),
            ],
            inverse_vp: inverse.to_cols_array(),
            eye: Vec3::from(frame.eye)
                .extend(enabled.floor_mm.unwrap_or(0) as f32 * 0.001)
                .to_array(),
            sun: frame.light,
            sunlight: frame.light_color,
            effects: [
                enabled.ssao as u32,
                enabled.screen_gi as u32,
                enabled.volumetric_fog as u32 | ((enabled.floor_mm.is_some() as u32) << 1),
                temporal as u32,
            ],
            vp: vp.to_cols_array(),
        };
        self.previous = Some((vp, viewport.pixels, effects));
        self.phase = (self.phase + 1) % 4;
        params
    }
}
