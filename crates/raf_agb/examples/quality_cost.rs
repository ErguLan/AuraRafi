//! Repeatable, offscreen GPU timestamps for the resolve variants.
//! Run with: cargo run -p raf_agb --features vulkan --example quality_cost
//! For material comparisons add --features desktop and pass -- --showcase --out=target_gnu/debug
//! No editor, presentation, scene import, or CPU raster time is measured.
#[cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]
fn main() -> raf_agb::Result<()> {
    use raf_agb::{
        backends::vulkan::Vulkan, capabilities::GraphicsMemoryBudget, fixtures, Device, Output,
    };
    let mut device = Device::new(Vulkan::headless()?, GraphicsMemoryBudget::potato())?;
    let extent = [1280, 720];
    device.configure(extent, Output::Capture)?;
    let showcase = std::env::args().any(|arg| arg == "--showcase");
    let scene = device.upload(&if showcase {
        fixtures::material_scene()
    } else {
        fixtures::scene(false, 1)
    })?;
    #[cfg(feature = "desktop")]
    let directory =
        std::env::args().find_map(|arg| arg.strip_prefix("--out=").map(std::path::PathBuf::from));
    println!(
        "{} 1280x720 (GPU timestamps, capture target)",
        device.info().name
    );
    if !device.info().gpu_timestamps {
        return Err(raf_agb::Error::Unsupported("GPU timestamps"));
    }
    for (name, grade, edge, temporal, effects) in [
        ("base", false, false, false, 0u8),
        ("filmic", true, false, false, 0u8),
        ("spatial", true, true, false, 0u8),
        ("temporal", true, true, true, 0u8),
        ("ssao", true, true, false, 1),
        ("ssao_gi", true, true, false, 3),
        ("ssao_gi_fog", true, true, false, 7),
        ("temporal_ssao_gi_fog", true, true, true, 7),
        ("floor", true, true, false, 8),
        ("bloom", true, true, false, 16),
        ("floor_bloom_fog_gi_ao", true, true, false, 31),
        ("base_repeat", false, false, false, 0u8),
    ] {
        let mut times = Vec::with_capacity(64);
        let mut history = 0;
        for i in 0..80 {
            let mut frame = fixtures::camera(extent, 0.4 + 0.001 * i as f32);
            frame.lighting_style = [1., 1., 0., 0.];
            if grade {
                frame.color_grade = [0xa3908d as f32, 0x86007b as f32];
            }
            if showcase {
                frame.light = [0.48, 0.8, 0.36, 0.36];
                frame.light_counts = [1., 0., 0x709bcc as f32, 0x293241 as f32];
                frame.lights[0] = [0., 2., 0., 5.];
                frame.lights[1] = [1., 0.48, 0.21, 2.];
            }
            if effects & 16 != 0 {
                frame.color_grade[1] = 0x86707b as f32;
            }
            frame.scene_filter = edge;
            frame.temporal = temporal;
            frame.auto_exposure = temporal;
            frame.screen_lighting = raf_agb::ScreenLighting {
                floor_mm: (effects & 8 != 0).then_some(0),
                ssao: effects & 1 != 0,
                screen_gi: effects & 2 != 0,
                volumetric_fog: effects & 4 != 0,
            };
            let metrics = match device.draw(scene, &frame) {
                Err(raf_agb::Error::Unsupported(reason)) if temporal || effects != 0 => {
                    println!("temporal unavailable: {reason}");
                    break;
                }
                other => other?,
            };
            if !metrics.hdr_output {
                return Err(raf_agb::Error::Unsupported("linear HDR"));
            }
            history = metrics.temporal_bytes;
            if i >= 16 {
                if let Some(ms) = metrics.gpu_ms {
                    times.push(ms);
                }
            }
        }
        device.wait()?;
        #[cfg(feature = "desktop")]
        if let Some(path) = &directory {
            let output = std::fs::File::create_new(path.join(format!("quality_{name}.png")))
                .expect("use an existing output directory without prior captures");
            let mut encoder = png::Encoder::new(output, extent[0], extent[1]);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&device.capture()?)
                .unwrap();
        }
        if times.is_empty() {
            continue;
        }
        times.sort_by(f64::total_cmp);
        let quantile = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
        println!(
            "{name} samples={} p50={:.3}ms p95={:.3}ms p99={:.3}ms history={}B",
            times.len(),
            quantile(50),
            quantile(95),
            quantile(99),
            history
        );
    }
    Ok(())
}

#[cfg(any(not(feature = "vulkan"), target_arch = "wasm32"))]
fn main() {
    eprintln!("quality_cost requires a native target and --features vulkan");
    std::process::exit(2);
}
