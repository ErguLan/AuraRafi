use std::cell::RefCell;
use std::mem::{offset_of, size_of};
use std::rc::Rc;

use super::*;

#[derive(Default)]
struct LayerProbeState {
    draws: u32,
}

struct LayerProbe {
    info: AdapterInfo,
    state: Rc<RefCell<LayerProbeState>>,
}

impl Backend for LayerProbe {
    type Resident = u32;

    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn configure(&mut self, _: &FramePlan) -> Result<()> {
        Ok(())
    }

    fn upload(&mut self, _: &Workload) -> Result<u32> {
        Ok(0)
    }

    fn draw(&mut self, _: &u32, _: &FramePlan, _: &Frame) -> Result<FrameMetrics> {
        self.state.borrow_mut().draws += 1;
        Ok(FrameMetrics {
            draw_calls: 1,
            submits: 1,
            ..Default::default()
        })
    }

    fn wait(&mut self) -> Result<()> {
        Ok(())
    }

    fn capture(&mut self) -> Result<Vec<u8>> {
        Err(Error::Invalid("the layer probe has no pixels"))
    }
}

#[test]
fn uniforms_map_every_lighting_style_channel_to_lighting() {
    let frame = Frame {
        light_color: [0.2, 0.4, 0.6, 1.],
        lighting_style: [1., 0., 4., 0.25],
        ..crate::fixtures::camera([800, 600], 0.)
    };
    let uniforms = frame.uniforms([800, 600]);
    assert_eq!(uniforms.lighting, [1., 0., 4., 0.25]);
    assert_eq!(uniforms.light_color, [0.2, 0.4, 0.6, 1.]);
}

#[test]
fn uniforms_keep_viewport_and_camera_position_out_of_lighting() {
    let frame = Frame {
        viewport: [0.25, 0.1, 0.5, 0.6],
        eye: [1., 2., 3.],
        lighting_style: [1., 1., 6., 1.],
        ..crate::fixtures::camera([1600, 900], 0.)
    };
    let uniforms = frame.uniforms([1600, 900]);
    assert_eq!(uniforms.viewport, [800., 540., 0., 0.]);
    assert_eq!(uniforms.eye, [1., 2., 3., 0.]);
    assert_eq!(uniforms.lighting, [1., 1., 6., 1.]);
}

#[test]
fn default_product_flags_leave_lighting_zeroed() {
    let frame = crate::product::FrameUniforms::default()
        .raster([0.05, 0.07, 0.10, 1.])
        .unwrap();
    let uniforms = frame.uniforms([640, 360]);
    assert_eq!(uniforms.lighting, [0.; 4]);
    assert_eq!(uniforms.light_color[3], 1.);
    assert_eq!(uniforms.viewport, [640., 360., 0., 0.]);
    assert_eq!(uniforms.eye[3], 0.);
    assert_eq!(uniforms.lights, [[0.; 4]; crate::product::LOCAL_LIGHT_VECS]);
    assert_eq!(uniforms.light_counts, [0.; 4]);
}

#[test]
fn uniforms_copy_local_light_payloads_verbatim() {
    let mut lights = [[0.; 4]; crate::product::LOCAL_LIGHT_VECS];
    lights[0] = [1., 2., 3., 10.];
    lights[1] = [0.2, 0.4, 0.6, 3.];
    lights[2] = [0., -1., 0., 1.];
    lights[3] = [0.95, 0.8, 2., 0.];
    lights[4] = [-4., 1., 2., 6.];
    lights[5] = [1., 0.9, 0.7, 1.];
    lights[6] = [0.; 4];
    lights[7] = [0.; 4];
    let frame = Frame {
        lights,
        light_counts: [2., 0., 0., 0.],
        ..crate::fixtures::camera([800, 600], 0.)
    };
    let uniforms = frame.uniforms([800, 600]);
    assert_eq!(uniforms.lights, lights);
    assert_eq!(uniforms.light_counts, [2., 0., 0., 0.]);
}

#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
#[test]
fn scene_shader_validates_with_naga() {
    let module = naga::front::wgsl::parse_str(crate::SHADER).expect("valid scene WGSL");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .expect("valid scene module");
}

#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
#[test]
fn shadow_shader_validates_with_naga() {
    // The shadow source is appended to the scene module, so it shares the
    // frame, material and cluster bindings.
    let source = format!("{}{}", crate::SHADER, crate::SHADOW_SHADER);
    let module = naga::front::wgsl::parse_str(&source).expect("valid shadow WGSL");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .expect("valid shadow module");
}

#[test]
fn raster_uniform_bytes_match_the_shader_frame() {
    let body = crate::SHADER
        .split_once("struct Frame {")
        .and_then(|(_, rest)| rest.split_once("};"))
        .map(|(body, _)| body)
        .expect("scene frame struct");
    let fields: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| line.split_once(':').map(|(name, _)| name))
        .collect();
    assert_eq!(
        fields,
        [
            "view_projection",
            "light",
            "light_color",
            "viewport",
            "eye",
            "environment",
            "lighting",
            "lights",
            "light_counts",
            "cluster_grid",
            "cluster_params",
        ]
    );
    // One mat4, six vec4 controls, 64 local light vec4s, one count vec4 and
    // two cluster vec4 rows.
    assert_eq!(size_of::<RasterUniforms>(), 64 + 6 * 16 + 64 * 16 + 16 + 32);
    assert_eq!(size_of::<RasterUniforms>(), 1232);
    // Direct3D 12 rounds the constant-buffer view to 256-byte alignment.
    assert_eq!(
        ((size_of::<RasterUniforms>() as u64 + 255) / 256) * 256,
        1280
    );
    assert_eq!(offset_of!(RasterUniforms, lighting), 144);
    assert_eq!(offset_of!(RasterUniforms, lights), 160);
    assert_eq!(offset_of!(RasterUniforms, light_counts), 1184);
    assert_eq!(offset_of!(RasterUniforms, cluster_grid), 1200);
    assert_eq!(offset_of!(RasterUniforms, cluster_params), 1216);
    // The browser executor packs the same layout in JavaScript.
    let browser = include_str!("../../web/backend.js");
    assert!(
        browser.contains("const CAMERA_BYTES = 1232;"),
        "web/backend.js must match RasterUniforms"
    );
}

#[test]
fn releasing_a_workload_rejects_stale_handles_and_returns_its_budget() {
    let mut device = Device::new(
        crate::backends::recorder::Recorder::default(),
        GraphicsMemoryBudget::potato(),
    )
    .unwrap();
    device.configure([640, 360], Output::Capture).unwrap();
    let fixture = crate::fixtures::scene(true, 3);
    let frame = crate::fixtures::camera([640, 360], 0.8);
    let before = device.ledger().resident_bytes;
    let handle = device.upload(&fixture).unwrap();
    assert_eq!(device.draw(handle, &frame).unwrap().draw_calls, 3);
    device.release(handle).unwrap();
    assert!(matches!(
        device.draw(handle, &frame),
        Err(Error::Invalid(_))
    ));
    assert_eq!(device.ledger().resident_bytes, before);
    assert_ne!(device.upload(&fixture).unwrap(), handle);
}

#[test]
fn rejects_invalid_geometry_before_admitting_any_bytes() {
    let mut device = Device::new(
        crate::backends::recorder::Recorder::default(),
        GraphicsMemoryBudget::potato(),
    )
    .unwrap();
    let mut fixture = crate::fixtures::scene(false, 3);
    fixture.batches[0].vertices.end += 1;
    assert!(matches!(device.upload(&fixture), Err(Error::Invalid(_))));
    assert_eq!(device.ledger().resident_bytes, 0);
}

#[test]
fn default_layered_draw_delegates_one_layer_and_rejects_more() {
    let state = Rc::new(RefCell::new(LayerProbeState::default()));
    let probe = LayerProbe {
        info: AdapterInfo {
            backend: "layer-probe",
            name: "CPU".into(),
            driver: String::new(),
            hardware: false,
            max_texture: 16384,
            max_buffer: u32::MAX.into(),
            gpu_timestamps: false,
        },
        state: Rc::clone(&state),
    };
    let mut device = Device::new(probe, GraphicsMemoryBudget::potato()).unwrap();
    device.configure([64, 64], Output::Capture).unwrap();
    assert!(!device.supports_layers());
    let first = device.upload(&crate::fixtures::scene(true, 2)).unwrap();
    let second = device.upload(&crate::fixtures::scene(true, 2)).unwrap();
    let frame = crate::fixtures::camera([64, 64], 0.5);

    assert_eq!(device.draw_layers(&[first], &frame).unwrap().draw_calls, 1);
    assert_eq!(state.borrow().draws, 1);
    assert!(matches!(
        device.draw_layers(&[first, second], &frame),
        Err(Error::Unsupported("layered composition"))
    ));
    assert_eq!(
        state.borrow().draws,
        1,
        "a rejected layered draw must not reach the executor"
    );
    assert!(matches!(
        device.draw_layers(&[], &frame),
        Err(Error::Invalid(_))
    ));
}

fn cluster_grid(max_per_cluster: u32) -> crate::product::ClusterGridUniform {
    crate::product::ClusterGridUniform {
        tiles: [1, 1, 2],
        near: 0.5,
        far: 8.0,
        inv_log_ratio: 1.0 / (8.0_f32 / 0.5).ln(),
        max_per_cluster,
        cluster_count: 2,
    }
}

fn cluster_payload() -> crate::product::ClusterLights {
    crate::product::ClusterLights {
        lights: vec![[
            [1., 2., 3., 12.],
            [0.9, 0.7, 0.4, 2.5],
            [0., 0., 0., 0.],
            [0., 0., 0., 0.],
        ]],
        counts: vec![1, 0],
        indices: vec![0, crate::product::CLUSTER_INDEX_SENTINEL],
        grid: Some(cluster_grid(1)),
    }
}

#[test]
fn cluster_uniform_rows_follow_the_bound_grid() {
    let clusters = cluster_payload();
    let frame = Frame {
        clusters: std::sync::Arc::new(clusters.clone()),
        ..crate::fixtures::camera([64, 64], 0.)
    };
    let uniforms = frame.uniforms([64, 64]);
    assert_eq!(uniforms.cluster_grid, [1., 1., 2., 0.5]);
    assert_eq!(
        uniforms.cluster_params,
        [8., clusters.grid.unwrap().inv_log_ratio, 1., 2.]
    );

    // A frame without clusters keeps the shader out of the storage tables.
    let empty = crate::fixtures::camera([64, 64], 0.);
    let uniforms = empty.uniforms([64, 64]);
    assert_eq!(uniforms.cluster_grid, [0.; 4]);
    assert_eq!(uniforms.cluster_params, [0.; 4]);
}

#[test]
fn cluster_payload_accepts_padded_tables_and_rejects_broken_ones() {
    cluster_payload().validate().unwrap();
    crate::product::ClusterLights::default().validate().unwrap();

    let mut missing_grid = cluster_payload();
    missing_grid.grid = None;
    assert!(matches!(missing_grid.validate(), Err(Error::Invalid(_))));

    let mut bad_count = cluster_payload();
    bad_count.counts[0] = 2;
    assert!(matches!(bad_count.validate(), Err(Error::Invalid(_))));

    let mut unpadded = cluster_payload();
    unpadded.indices[1] = 0;
    assert!(matches!(unpadded.validate(), Err(Error::Invalid(_))));

    let mut dangling_index = cluster_payload();
    dangling_index.indices[0] = 7;
    assert!(matches!(dangling_index.validate(), Err(Error::Invalid(_))));

    let mut wrong_len = cluster_payload();
    wrong_len.counts.pop();
    assert!(matches!(wrong_len.validate(), Err(Error::Invalid(_))));

    let mut oversized = cluster_payload();
    oversized.grid = Some(crate::product::ClusterGridUniform {
        tiles: [129, 108, 1],
        cluster_count: 13932,
        ..cluster_grid(1)
    });
    assert!(matches!(oversized.validate(), Err(Error::Invalid(_))));
}

#[test]
fn invalid_cluster_payload_is_rejected_before_the_backend_draws() {
    let state = Rc::new(RefCell::new(LayerProbeState::default()));
    let probe = LayerProbe {
        info: AdapterInfo {
            backend: "layer-probe",
            name: "CPU".into(),
            driver: String::new(),
            hardware: false,
            max_texture: 16384,
            max_buffer: u32::MAX.into(),
            gpu_timestamps: false,
        },
        state: Rc::clone(&state),
    };
    let mut device = Device::new(probe, GraphicsMemoryBudget::potato()).unwrap();
    device.configure([64, 64], Output::Capture).unwrap();
    let handle = device.upload(&crate::fixtures::scene(false, 1)).unwrap();
    let mut frame = crate::fixtures::camera([64, 64], 0.);
    let mut clusters = cluster_payload();
    clusters.indices[0] = crate::product::CLUSTER_INDEX_SENTINEL;
    frame.clusters = std::sync::Arc::new(clusters);
    assert!(matches!(
        device.draw(handle, &frame),
        Err(Error::Invalid(_))
    ));
    assert_eq!(
        state.borrow().draws,
        0,
        "a rejected cluster payload must not reach the executor"
    );
}
