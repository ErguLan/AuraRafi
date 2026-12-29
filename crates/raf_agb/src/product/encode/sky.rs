use crate::product::SkyBackdrop;
use crate::{Batch, DrawMode, Error, Result, Vertex};

use super::Encoder;

const SKY_KIND: u32 = 3;

impl Encoder<'_> {
    pub(super) fn sky(&mut self, command: usize, sky: SkyBackdrop) -> Result<()> {
        if !self.workload.batches.is_empty() {
            return Err(Error::Invalid("draw sky before scene geometry and paint"));
        }
        if [sky.zenith, sky.horizon, sky.ground]
            .into_iter()
            .any(|color| {
                color[..3].iter().any(|value| !(0. ..=4.).contains(value)) || color[3] != 1.0
            })
            || !(0. ..=1.).contains(&sky.cloud_cover)
            || !(0. ..=1.).contains(&sky.haze)
            || !(-1. ..=1.).contains(&sky.sun_disk_cos)
            || !(-1. ..=1.).contains(&sky.halo_cos)
            || !(0. ..=1.).contains(&sky.halo)
            || !(0. ..=1.).contains(&sky.stars_density)
            || !(0. ..=4.).contains(&sky.stars_intensity)
            || !(-1.0..=1.0).contains(&sky.moon_cos)
            || sky.moon_direction.iter().any(|v| !v.is_finite())
            || sky.moon_radiance.iter().any(|v| !(0.0..=4.0).contains(v))
        {
            return Err(Error::Invalid("invalid sky lighting parameters"));
        }
        let texture = sky.texture.map(|index| self.texture(index)).transpose()?;
        let base = texture.unwrap_or(self.white);
        let group = self.white_group_with(base)?;
        let triangle = [[-1., -1.], [3., -1.], [-1., 3.]].map(|[x, y]| Vertex {
            position: [x, y, 0.],
            uv: [0.; 2],
            rgba: [1.; 4],
            // The fullscreen triangle carries constant lunar data in unused vertex slots.
            normal: sky.moon_direction,
            uv1: [0.; 2],
            layer_weights: [sky.moon_radiance[0], sky.moon_radiance[1], sky.moon_radiance[2], sky.moon_cos],
        });
        let vertices = self.add_vertices(&triangle)?;
        // The sky batch reuses the instance stream. The columns are payload
        // rather than a transform when the shader sees SKY_KIND.
        let index = self.raster_instance(
            SKY_KIND,
            [
                sky.stars_density,
                sky.stars_intensity,
                f32::from(texture.is_some()),
                sky.cloud_cover,
            ],
        )?;
        self.workload.instances[index as usize].transform = [
            sky.zenith,
            sky.horizon,
            sky.ground,
            [sky.haze, sky.sun_disk_cos, sky.halo, sky.halo_cos],
        ];
        // Sky colors, sun disk, halo, stars and clouds live in this single
        // instance; frame patches can replace them without rebuilding the
        // packet. The retained style keeps the sky raster kind and a neutral
        // tint so a patched instance arrives with its exact payload.
        self.instance_styles.insert(
            command,
            super::InstanceStyle {
                raster_kind: SKY_KIND,
                tint: [1.0; 4],
            },
        );
        self.instance_ranges.insert(command, index..index + 1);
        self.batch(Batch {
            mode: DrawMode::SceneNoDepth,
            vertices,
            indices: None,
            instances: index..index + 1,
            texture: base,
            texture_group: group,
        })
    }
}
