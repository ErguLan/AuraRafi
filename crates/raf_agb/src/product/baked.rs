//! Baked-lightmap and probe resources shared by every scene executor.
//!
//! The runtime decodes at most four radiance and four sky-visibility pages,
//! plus two SH L1 probe volumes, into a fixed slot layout. A frame never
//! changes the binding topology: unused slots keep a one-texel dummy image and
//! the shader stops at the slot mode. That lets a streamed bake replace page
//! content without rebuilding the retained packet.
//!
//! Budgets (all hard caps):
//!
//! - page side: [`BAKED_PAGE_DIMENSION`], RGBA8, 4 MiB per page;
//! - radiance + visibility: [`MAX_BAKED_PAGES`] each, 32 MiB total;
//! - probe volumes: [`MAX_BAKED_PROBE_VOLUMES`], [`MAX_BAKED_PROBE_RECORDS`]
//!   records each, 64 bytes per record (4 MiB total);
//! - slot table: [`MAX_BAKED_SLOTS`] entries of 80 bytes (20 KiB).
//!
//! Slot 0 is always the "no baked data" entry. Probe volumes own slots
//! `1..=MAX_BAKED_PROBE_VOLUMES`; lightmap entries start at
//! `BAKED_SLOT_LIGHTMAP_BASE`.
//!
//! The instance `raster_kind` high byte carries the slot index. Bits 16..23
//! stay owned by the material table, so the two features never collide.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};

use crate::{Error, Result};

/// Fixed GPU page side. The runtime resamples decoded bake pages to this side
/// so a bake at another resolution never changes the binding layout.
pub const BAKED_PAGE_DIMENSION: u32 = 1024;
/// Bytes of one RGBA8 baked page at [`BAKED_PAGE_DIMENSION`].
pub const BAKED_PAGE_BYTES: u64 = (BAKED_PAGE_DIMENSION as u64) * (BAKED_PAGE_DIMENSION as u64) * 4;
/// Fixed number of radiance and visibility page slots.
pub const MAX_BAKED_PAGES: usize = 4;
/// Fixed number of resident probe volumes.
pub const MAX_BAKED_PROBE_VOLUMES: usize = 2;
/// Hard record bound for one probe volume.
pub const MAX_BAKED_PROBE_RECORDS: usize = 32_768;
/// Fixed entry count of the per-frame slot table.
pub const MAX_BAKED_SLOTS: usize = 256;
/// Vec4 words stored per probe record: SH R, SH G, SH B, visibility/meta.
pub const BAKED_PROBE_VECS: usize = 4;
// Capture position and three six-face images, in spare space after SH records.
const REFLECTION_WORDS: usize = 1 + 6 * (16*16 + 8*8 + 4*4);
/// Bytes of one resident probe volume at the hard record bound. Each record
/// is four vec4 words, not four scalars.
pub const BAKED_PROBE_VOLUME_BYTES: u64 =
    (MAX_BAKED_PROBE_RECORDS * BAKED_PROBE_VECS * std::mem::size_of::<[f32; 4]>()) as u64;
/// Bytes of the fixed slot table.
pub const BAKED_SLOT_TABLE_BYTES: u64 = (MAX_BAKED_SLOTS * std::mem::size_of::<BakedSlot>()) as u64;

/// Slot 0 always means "use dynamic lighting only".
pub const BAKED_SLOT_NONE: u32 = 0;
/// First probe-only slot.
pub const BAKED_SLOT_PROBE_BASE: u32 = 1;
/// First lightmap slot; entries below this index are probe volumes.
pub const BAKED_SLOT_LIGHTMAP_BASE: u32 = BAKED_SLOT_PROBE_BASE + MAX_BAKED_PROBE_VOLUMES as u32;

/// Slot mode consumed by `baked_lighting` in the shared scene shader.
pub const BAKED_MODE_NONE: f32 = 0.0;
pub const BAKED_MODE_PROBE: f32 = 1.0;
pub const BAKED_MODE_LIGHTMAP: f32 = 2.0;

/// High byte of `Instance::raster_kind` reserved for the baked slot.
pub const RASTER_BAKED_SHIFT: u32 = 24;
pub const RASTER_BAKED_MASK: u32 = 0xFF00_0000;

/// Pack a baked slot index without touching the material or raster-kind bits.
pub fn with_baked_slot(raster_kind: u32, slot: u32) -> u32 {
    (raster_kind & !RASTER_BAKED_MASK) | ((slot & 0xFF) << RASTER_BAKED_SHIFT)
}

/// Slot index stored in `Instance::raster_kind`.
pub fn baked_slot(raster_kind: u32) -> u32 {
    (raster_kind >> RASTER_BAKED_SHIFT) & 0xFF
}

/// One decoded RGBA8 page resident in a fixed slot.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedPage {
    /// Exactly [`BAKED_PAGE_BYTES`] bytes; RGBM8 radiance or normalized
    /// visibility in the red channel.
    pub rgba: Arc<Vec<u8>>,
    /// Content identity used to skip unchanged uploads.
    pub content_hash: u64,
}

impl BakedPage {
    pub fn new(rgba: Vec<u8>, content_hash: u64) -> Result<Self> {
        if rgba.len() as u64 != BAKED_PAGE_BYTES {
            return Err(Error::Invalid("baked page does not match the fixed size"));
        }
        Ok(Self {
            rgba: Arc::new(rgba),
            content_hash,
        })
    }

    pub fn validate(&self) -> Result<()> {
        if self.rgba.len() as u64 != BAKED_PAGE_BYTES {
            return Err(Error::Invalid("baked page does not match the fixed size"));
        }
        Ok(())
    }
}

/// One decoded SH L1 probe volume in GPU record layout.
///
/// Records are four `vec4` words: SH red, SH green, SH blue (coefficients in
/// `[Y00, Y1-1, Y10, Y11]` order) and `[sky_visibility, valid, sky_transfer_rgb8, 0]`.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedProbeVolume {
    pub dims: [u32; 3],
    pub origin: [f32; 3],
    pub spacing: f32,
    pub records: Arc<Vec<[f32; 4]>>,
    pub content_hash: u64,
}

impl BakedProbeVolume {
    pub fn record_count(&self) -> u32 {
        self.dims[0]
            .saturating_mul(self.dims[1])
            .saturating_mul(self.dims[2])
    }

    pub fn validate(&self) -> Result<()> {
        if self.dims.iter().any(|dim| *dim == 0) {
            return Err(Error::Invalid("baked probe volume has a zero dimension"));
        }
        let count = self
            .dims
            .iter()
            .try_fold(1u64, |value, dim| value.checked_mul(u64::from(*dim)))
            .ok_or(Error::Invalid("baked probe volume dimensions overflow"))?;
        if count == 0 || count > MAX_BAKED_PROBE_RECORDS as u64 {
            return Err(Error::Invalid(
                "baked probe volume exceeds the record bound",
            ));
        }
        let words = count as usize * BAKED_PROBE_VECS;
        if self.records.len() > MAX_BAKED_PROBE_RECORDS * BAKED_PROBE_VECS
            || (self.records.len() != words && self.records.len() != words + REFLECTION_WORDS) {
            return Err(Error::Invalid(
                "baked probe volume record table does not match its dimensions",
            ));
        }
        if !self.spacing.is_finite()
            || self.spacing <= 0.0
            || !self.origin.iter().all(|value| value.is_finite())
            || self
                .records
                .iter()
                .flatten()
                .any(|value| !value.is_finite())
        {
            return Err(Error::Invalid("baked probe volume contains invalid values"));
        }
        Ok(())
    }
}

/// One row of the per-frame baked slot table.
///
/// `pages.x/y` select the radiance and visibility layers, `pages.z` is the
/// mode and `pages.w` the RGBM range. `uv_rect` is `[u0, v0, du, dv]` and
/// `uv_map` is `[origin_u, origin_v, 1/size_u, 1/size_v]`. Probe fields carry
/// the volume origin/spacing and dims/volume index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct BakedSlot {
    pub uv_rect: [f32; 4],
    pub uv_map: [f32; 4],
    pub pages: [f32; 4],
    pub probe_origin: [f32; 4],
    pub probe_dims: [f32; 4],
}

impl BakedSlot {
    pub fn mode(self) -> f32 {
        self.pages[2]
    }

    pub fn validate(&self) -> Result<()> {
        let values = [
            self.uv_rect,
            self.uv_map,
            self.pages,
            self.probe_origin,
            self.probe_dims,
        ];
        if values.into_iter().flatten().any(|value| !value.is_finite()) {
            return Err(Error::Invalid("baked slot contains non-finite values"));
        }
        let mode = self.pages[2];
        if mode != BAKED_MODE_NONE && mode != BAKED_MODE_PROBE && mode != BAKED_MODE_LIGHTMAP {
            return Err(Error::Invalid("baked slot has an unknown mode"));
        }
        let [radiance, visibility, ..] = self.pages;
        if radiance < 0.0
            || radiance >= MAX_BAKED_PAGES as f32
            || visibility < 0.0
            || visibility >= MAX_BAKED_PAGES as f32
        {
            return Err(Error::Invalid("baked slot references a missing page"));
        }
        let range = self.pages[3];
        if !(0.0..=64.0).contains(&range) {
            return Err(Error::Invalid("baked slot has an invalid RGBM range"));
        }
        let [u0, v0, u1, v1] = self.uv_rect;
        if mode == BAKED_MODE_LIGHTMAP
            && (u0 < 0.0
                || v0 < 0.0
                || u1 <= 0.0
                || v1 <= 0.0
                || u0 + u1 > 1.0 + 1.0e-5
                || v0 + v1 > 1.0 + 1.0e-5)
        {
            return Err(Error::Invalid("baked slot UV rect is outside the page"));
        }
        Ok(())
    }
}

/// Fixed-slot baked lighting payload for one frame.
///
/// Revisions are monotonic content identities. Executors upload a slot only
/// when its page hash or the revision changes; an unchanged revision costs no
/// bandwidth. The struct is clone-cheap: pages and probe records share `Arc`
/// storage with the runtime cache.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedLighting {
    pub revision: u64,
    pub radiance: [Option<BakedPage>; MAX_BAKED_PAGES],
    pub visibility: [Option<BakedPage>; MAX_BAKED_PAGES],
    pub probes: [Option<BakedProbeVolume>; MAX_BAKED_PROBE_VOLUMES],
    pub slots: [BakedSlot; MAX_BAKED_SLOTS],
}

impl Default for BakedLighting {
    fn default() -> Self {
        Self {
            revision: 0,
            radiance: std::array::from_fn(|_| None),
            visibility: std::array::from_fn(|_| None),
            probes: std::array::from_fn(|_| None),
            slots: [BakedSlot::default(); MAX_BAKED_SLOTS],
        }
    }
}

impl BakedLighting {
    pub fn is_empty(&self) -> bool {
        self.revision == 0
            && self.radiance.iter().all(Option::is_none)
            && self.visibility.iter().all(Option::is_none)
            && self.probes.iter().all(Option::is_none)
            && self.slots.iter().all(|slot| slot.mode() == BAKED_MODE_NONE)
    }

    pub fn page_count(&self) -> u32 {
        self.radiance.iter().filter(|page| page.is_some()).count() as u32
    }

    pub fn probe_volume_count(&self) -> u32 {
        self.probes.iter().filter(|probe| probe.is_some()).count() as u32
    }

    /// Hard cap for the resident GPU bytes this payload can occupy.
    pub fn resident_bytes(&self) -> u64 {
        let pages = (self.radiance.iter().filter(|page| page.is_some()).count()
            + self.visibility.iter().filter(|page| page.is_some()).count())
            as u64;
        let probes = self.probes.iter().filter(|probe| probe.is_some()).count() as u64;
        pages
            .saturating_mul(BAKED_PAGE_BYTES)
            .saturating_add(probes.saturating_mul(BAKED_PROBE_VOLUME_BYTES))
    }

    pub fn validate(&self) -> Result<()> {
        if self.revision == 0 && !self.is_empty() {
            return Err(Error::Invalid("baked lighting revision is missing"));
        }
        for page in self.radiance.iter().chain(&self.visibility).flatten() {
            page.validate()?;
        }
        for probe in self.probes.iter().flatten() {
            probe.validate()?;
        }
        let capture = self.slots[BAKED_SLOT_PROBE_BASE as usize];
        if capture.mode() == BAKED_MODE_PROBE && capture.uv_rect[3] != 0. {
            let valid = self.probes[0].as_ref().is_some_and(|probe| {
                let words = probe.record_count() as usize * BAKED_PROBE_VECS;
                capture.uv_rect[3] == words as f32 && probe.records.len() == words + REFLECTION_WORDS
            });
            if !valid { return Err(Error::Invalid("invalid reflection capture offset")); }
        }
        for (index, slot) in self.slots.iter().enumerate() {
            slot.validate()
                .map_err(|_| Error::Invalid("baked slot table contains an invalid entry"))?;
            if index == 0 && slot.mode() != BAKED_MODE_NONE {
                return Err(Error::Invalid("baked slot zero must stay unused"));
            }
        }
        Ok(())
    }
}

/// Bytes uploaded by the sample page upload path; useful for diagnostics.
pub fn page_upload_bytes(pages: &[Option<BakedPage>]) -> u64 {
    pages
        .iter()
        .flatten()
        .map(|page| page.rgba.len() as u64)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(value: u8) -> BakedPage {
        BakedPage::new(vec![value; BAKED_PAGE_BYTES as usize], u64::from(value)).unwrap()
    }

    #[test]
    fn default_payload_is_empty_and_valid() {
        let baked = BakedLighting::default();
        baked.validate().unwrap();
        assert!(baked.is_empty());
        assert_eq!(baked.resident_bytes(), 0);
        assert_eq!(baked.slots.len(), MAX_BAKED_SLOTS);
    }

    #[test]
    fn payload_holds_fixed_slots_and_bounded_bytes() {
        let mut baked = BakedLighting {
            revision: 7,
            ..BakedLighting::default()
        };
        baked.radiance[0] = Some(page(1));
        baked.visibility[0] = Some(page(2));
        baked.probes[0] = Some(BakedProbeVolume {
            dims: [2, 2, 2],
            origin: [0.0; 3],
            spacing: 1.0,
            records: Arc::new(vec![[0.0; 4]; 8 * BAKED_PROBE_VECS]),
            content_hash: 9,
        });
        baked.slots[1] = BakedSlot {
            pages: [0.0, 0.0, BAKED_MODE_PROBE, 2.0],
            probe_origin: [0.0, 0.0, 0.0, 1.0],
            probe_dims: [2.0, 2.0, 2.0, 0.0],
            ..BakedSlot::default()
        };
        baked.validate().unwrap();
        assert_eq!(baked.page_count(), 1);
        assert_eq!(baked.probe_volume_count(), 1);
        assert_eq!(
            baked.resident_bytes(),
            2 * BAKED_PAGE_BYTES + BAKED_PROBE_VOLUME_BYTES
        );
    }

    #[test]
    fn malformed_pages_and_slots_are_rejected() {
        let mut baked = BakedLighting::default();
        baked.revision = 1;
        baked.radiance[0] = Some(BakedPage {
            rgba: Arc::new(vec![0; 16]),
            content_hash: 1,
        });
        assert!(baked.validate().is_err());

        let mut baked = BakedLighting {
            revision: 1,
            ..BakedLighting::default()
        };
        baked.slots[0].pages = [0.0, 0.0, BAKED_MODE_PROBE, 2.0];
        assert!(baked.validate().is_err(), "slot zero is reserved");

        let mut baked = BakedLighting {
            revision: 1,
            ..BakedLighting::default()
        };
        baked.probes[0] = Some(BakedProbeVolume {
            dims: [3, 3, 3],
            origin: [0.0; 3],
            spacing: 1.0,
            records: Arc::new(vec![[0.0; 4]; 4]),
            content_hash: 1,
        });
        assert!(baked.validate().is_err(), "record table must match dims");
    }

    #[test]
    fn baked_slot_bits_do_not_collide_with_material_bits() {
        let raster_kind = (3 << 16) | 512 | 0x0000_CDEF;
        let packed = with_baked_slot(raster_kind, 42);
        assert_eq!((packed >> 16) & 0xFF, 3);
        assert_eq!(packed & 0x00FF_FFFF, raster_kind);
        assert_eq!(packed >> 24, 42);
        assert_eq!(baked_slot(packed), 42);
        assert_eq!(baked_slot(with_baked_slot(packed, 0)), 0);
    }
}
