//! Analytic overlay encoding. Plain panels share instance zero, including
//! consecutive radii of different sizes. No per-corner vertex fans or mask atlas.
use super::{
    image,
    path::{self, sample_quad, Shape},
    reject_image_layout, Encoder,
};
use crate::product::{Paint, PaintQuad, PaintStyle, RoundedClip};
use crate::{DrawMode, Instance, Result};
use glam::Vec2;

const MASK_KIND: u32 = 4;

impl Shape {
    // RafUI scales each radius by the same target aspect. Preserve the fully
    // general polygon encoder for non-proportional authored ellipses.
    fn aspect(self) -> Option<f32> {
        let mut aspect = None;
        for r in self.radii {
            if r == Vec2::ZERO {
                continue;
            }
            if r.min_element() <= 0. {
                return None;
            }
            let ratio = r.y / r.x;
            if !ratio.is_finite()
                || ratio > 1024.
                || aspect.is_some_and(|a: f32| (a - ratio).abs() > ratio * 0.0001)
            {
                return None;
            }
            aspect = Some(ratio);
        }
        Some(aspect.unwrap_or(1.))
    }
    fn contains_box(self, other: Self) -> bool {
        let inset = self.radii.into_iter().fold(Vec2::ZERO, Vec2::max);
        (other.low - self.low).cmpge(inset).all() && (self.high - other.high).cmpge(inset).all()
    }
}

impl Encoder<'_> {
    pub(super) fn analytic(&mut self, paint: Paint, style: &PaintStyle, tail: Option<[f32; 2]>) -> Result<bool> {
        if style.border.is_some_and(|b| !b.is_uniform_color()) {
            return Ok(false);
        }
        if !matches!(paint, Paint::Image { .. }) {
            reject_image_layout(style)?;
        }
        let mut mask: Option<Shape> = None;
        // Remove redundant ancestors, retain the exact intersection path for
        // overlapping corner arcs which cannot share one distance field.
        for clip in &style.clips {
            let shape = Shape::try_from(*clip)?;
            if shape.aspect().is_none() {
                return Ok(false);
            }
            if let Some(old) = mask {
                if shape.contains_box(old) {
                    continue;
                }
                if !old.contains_box(shape) {
                    return Ok(false);
                }
            }
            mask = Some(shape);
        }
        let (quad, texture) = match paint {
            Paint::Solid(q) => (q, self.white),
            Paint::Text { quad, atlas } => (quad, self.texture(atlas)?),
            Paint::Image { quad, texture } => (quad, self.texture(texture)?),
            Paint::Stroke(s)
                if style.border.is_none()
                    && style.radii == [[0.; 2]; 4]
                    && style.softness == [0.; 2] =>
            {
                let instance = self.mask_instance(style, mask, [0.; 4])?;
                self.stroke_masked(s, tail, instance, style.gradient)?;
                return Ok(true);
            }
            _ => return Ok(false),
        };
        if style.image.is_some()
            && (style.gradient.is_some() || style.border.is_some() || style.softness != [0.; 2])
        {
            return Ok(false);
        }
        super::super::validate_color(quad.color)?;
        path::validate_uv(quad)?;
        let shape = Shape::try_from(RoundedClip {
            rect: quad.rect,
            radii: style.radii,
        })?;
        let clip = Shape::try_from(RoundedClip::square(quad.clip))?;
        let Some(aspect) = shape.aspect() else {
            return Ok(false);
        };
        if shape.empty() || clip.empty() {
            return Ok(true);
        }
        let visible = shape.intersect(clip);
        let mask = mask.filter(|m| !m.contains_box(visible) || style.softness != [0.; 2]);
        let soft = Vec2::from_array(style.softness).min(shape.size() * 0.98);
        if soft != Vec2::ZERO
            && (style.gradient.is_some() || texture != self.white || style.border.is_some())
        {
            return Ok(false);
        }
        let instance = self.mask_instance(style, mask, quad.rect)?;
        let group = self.white_group_with(texture)?;
        let texture_size = self.workload.textures[texture as usize].size;
        let mut emit = |sample: PaintQuad| -> Result<()> {
            let patch = Shape::try_from(RoundedClip::square(sample.rect))?;
            if patch.empty() {
                return Ok(());
            }
            let mut bounds = patch.expanded(soft * 0.5).intersect(clip);
            if let Some(m) = mask {
                bounds = bounds.intersect(m);
            }
            if bounds.empty() {
                return Ok(());
            }
            let lo = bounds.low;
            let hi = bounds.high;
            let [a, b, c, d] = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)].map(|p| {
                let s = sample_quad(p, patch, sample, style.gradient);
                let mut v = super::super::vertex(p.to_array(), s.uv.to_array(), s.color);
                v.normal = [shape.low.x, shape.low.y, -2. - aspect];
                v.uv1 = shape.high.to_array();
                v.layer_weights = shape.radii.map(|r| r.x);
                v
            });
            self.screen_batch_with(&[a, b, c, a, c, d], group, DrawMode::Overlay, instance)
        };
        if let Some(layout) = style.image {
            image::emit(quad, texture_size, layout, |p| {
                emit(PaintQuad {
                    rect: p.rect,
                    uv_rect: p.uv,
                    ..quad
                })
            })?;
        } else {
            emit(quad)?;
        }
        Ok(true)
    }

    fn mask_instance(
        &mut self,
        style: &PaintStyle,
        mask: Option<Shape>,
        rect: [f32; 4],
    ) -> Result<u32> {
        let border = style
            .border
            .filter(|b| b.is_visible())
            .map(|b| b.clamped(rect));
        if border.is_none() && mask.is_none() && style.softness == [0.; 2] {
            return Ok(0);
        }
        let mut payload = Instance::new(glam::Mat4::ZERO, [0.; 4]);
        payload.raster_kind = MASK_KIND;
        if let Some(b) = border {
            payload.transform[0] = b.widths;
            payload.transform[1] = b.color;
        }
        if let Some(m) = mask {
            payload.transform[2] = [m.low.x, m.low.y, m.high.x, m.high.y];
            payload.transform[3] = m.radii.map(|r| r.x);
            payload.tint[0] = m.aspect().unwrap_or(1.);
        }
        payload.tint[1] = style.softness[0].min(rect[2] * 0.98);
        payload.tint[2] = style.softness[1].min(rect[3] * 0.98);
        if let Some(i) = self.last_mask {
            let prev = &self.workload.instances[i as usize];
            if prev.transform == payload.transform && prev.tint == payload.tint {
                return Ok(i);
            }
        }
        self.reserve(std::mem::size_of::<Instance>() as u64)?;
        let id = super::super::stream_range(self.workload.instances.len(), 1)?.start;
        self.workload.instances.push(payload);
        self.last_mask = Some(id);
        Ok(id)
    }
}
