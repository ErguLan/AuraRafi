use glam::Vec2;

use crate::{Error, Result};

use super::{unsupported, validate_color, vertex, Encoder};
use crate::product::{Paint, PaintQuad, PaintStroke};

impl Encoder<'_> {
    pub(super) fn paint(&mut self, paint: Paint) -> Result<()> {
        match paint {
            Paint::Solid(quad) => self.quad(quad, self.white),
            Paint::Stroke(stroke) => self.stroke_pair(stroke, None),
            Paint::Text { quad, atlas } => self.quad(quad, self.texture(atlas)?),
            Paint::Image { quad, texture } => self.quad(quad, self.texture(texture)?),
            Paint::Effect(feature) => unsupported(feature),
        }
    }

    fn quad(&mut self, quad: PaintQuad, texture: u32) -> Result<()> {
        let rect = Bounds::from_rect(quad.rect)?;
        let clip = Bounds::from_rect(quad.clip)?;
        let uv = Bounds::from_rect(quad.uv_rect)?;
        validate_color(quad.color)?;
        let low = rect.low.max(clip.low);
        let high = rect.high.min(clip.high);
        if low.x >= high.x || low.y >= high.y {
            return Ok(());
        }
        let mapped = |xy: Vec2| {
            let relative = (xy - rect.low) / (rect.high - rect.low);
            let uv = uv.low + relative * (uv.high - uv.low);
            vertex(xy.to_array(), uv.to_array(), quad.color)
        };
        let [a, b, c, d] = [
            low,
            Vec2::new(high.x, low.y),
            high,
            Vec2::new(low.x, high.y),
        ]
        .map(mapped);
        self.overlay_triangles(&[a, b, c, a, c, d], texture)
    }

    pub(super) fn stroke_pair(
        &mut self,
        stroke: PaintStroke,
        tail: Option<[f32; 2]>,
    ) -> Result<()> {
        self.stroke_masked(stroke, tail, 0, None)
    }

    pub(super) fn stroke_masked(
        &mut self,
        stroke: PaintStroke,
        tail: Option<[f32; 2]>,
        mask: u32,
        gradient: Option<crate::product::LinearGradient>,
    ) -> Result<()> {
        let clip = Bounds::from_rect(stroke.clip)?;
        let start = Vec2::from(stroke.start);
        let end = Vec2::from(stroke.end);
        let width = Vec2::from(stroke.width);
        validate_color(stroke.color)?;
        if !start.is_finite() || !end.is_finite() || !width.is_finite() || width.min_element() <= 0.
        {
            return Err(Error::Invalid("invalid stroke geometry"));
        }
        let Some(direction) = ((end - start) / width).try_normalize() else {
            return Err(Error::Invalid("degenerate stroke"));
        };
        // The fragment evaluates both legs of a small tick in one pass.
        // Long strokes keep a tight oriented quad even on the diagonal.
        let tip = tail.map(Vec2::from).unwrap_or(end);
        let pad = width * 1.5;
        let side = Vec2::new(-direction.y, direction.x) * pad;
        let mut a = [Vec2::ZERO; 8];
        let mut b = [Vec2::ZERO; 8];
        if tail.is_some() {
            let lo = start.min(end).min(tip) - pad;
            let hi = start.max(end).max(tip) + pad;
            a[..4].copy_from_slice(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]);
        } else {
            let p = start - direction * pad;
            let q = end + direction * pad;
            a[..4].copy_from_slice(&[p - side, q - side, q + side, p + side]);
        }
        let mut count = 4;
        for (axis, edge, lower) in [
            (0, clip.low.x, true),
            (0, clip.high.x, false),
            (1, clip.low.y, true),
            (1, clip.high.y, false),
        ] {
            count = clip_polygon(&a[..count], &mut b, axis, edge, lower);
            if count < 3 {
                return Ok(());
            }
            std::mem::swap(&mut a, &mut b);
        }
        let make_vertex = |point: Vec2| {
            let color = gradient.map_or(stroke.color, |g| {
                let offset = side.abs() / 3.;
                let low = start.min(end) - offset;
                let size = (end - start).abs() + 2. * offset;
                let local = ((point - low) / size.max(Vec2::splat(f32::EPSILON)))
                    .clamp(Vec2::ZERO, Vec2::ONE);
                let axis = Vec2::from_array(g.direction);
                let span = axis.abs().element_sum();
                let t = if span > 0. {
                    ((local - Vec2::splat(0.5)).dot(axis) / span + 0.5).clamp(0., 1.)
                } else {
                    0.
                };
                std::array::from_fn(|i| g.start[i] + (g.end[i] - g.start[i]) * t)
            });
            let mut v = vertex(point.to_array(), [0.5; 2], color);
            v.normal = [start.x, start.y, -1.];
            v.uv1 = stroke.end;
            v.layer_weights = [width.x, width.y, tip.x, tip.y];
            v
        };
        let anchor = make_vertex(a[0]);
        // At most six triangles for a clipped quad.
        let mut triangles = [anchor; 18];
        for (index, edge) in a[1..count].windows(2).enumerate() {
            triangles[index * 3 + 1] = make_vertex(edge[0]);
            triangles[index * 3 + 2] = make_vertex(edge[1]);
        }
        let group = self.white_group()?;
        self.overlay = true;
        self.screen_batch_with(
            &triangles[..(count - 2) * 3],
            group,
            crate::DrawMode::Overlay,
            mask,
        )
    }
}

pub(super) fn can_join(a: &PaintStroke, b: &PaintStroke) -> bool {
    a.end == b.start
        && b.start != b.end
        && a.width == b.width
        && a.clip == b.clip
        && a.color == b.color
        && [0, 1].into_iter().all(|i| {
            b.end[i].is_finite()
                && (a.start[i] - a.end[i])
                    .abs()
                    .max((b.start[i] - b.end[i]).abs())
                    <= a.width[i] * 4.
        })
}

struct Bounds {
    low: Vec2,
    high: Vec2,
}

impl Bounds {
    fn from_rect([x, y, w, h]: [f32; 4]) -> Result<Self> {
        let low = Vec2::new(x, y);
        let high = low + Vec2::new(w, h);
        if !low.is_finite() || !high.is_finite() || w < 0. || h < 0. {
            return Err(Error::Invalid("invalid paint rectangle"));
        }
        Ok(Self { low, high })
    }
}

fn clip_polygon(
    input: &[Vec2],
    output: &mut [Vec2; 8],
    axis: usize,
    edge: f32,
    lower: bool,
) -> usize {
    let inside = |point: Vec2| {
        if lower {
            point[axis] >= edge
        } else {
            point[axis] <= edge
        }
    };
    let mut count = 0;
    let mut previous = input[input.len() - 1];
    for &current in input {
        let was_inside = inside(previous);
        let is_inside = inside(current);
        if was_inside != is_inside && previous[axis] != edge && current[axis] != edge {
            let t = (edge - previous[axis]) / (current[axis] - previous[axis]);
            let mut crossing = previous.lerp(current, t);
            crossing[axis] = edge;
            output[count] = crossing;
            count += 1;
        }
        if is_inside {
            output[count] = current;
            count += 1;
        }
        previous = current;
    }
    count
}
