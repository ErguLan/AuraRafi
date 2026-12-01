//! Fixed baked-lightmap page slots and probe tables for the Vulkan executor.
//!
//! Page images stay resident per slot; a new bake replaces only the layers
//! whose content hash changed. Unused slots keep a one-texel dummy image so
//! the shader never reads an unbound resource. The resource layout is fixed,
//! so streaming a bake never changes a pipeline or packet topology.

use std::rc::Rc;

use ash::vk;

use crate::product::{
    BakedLighting, BAKED_PAGE_BYTES, BAKED_PAGE_DIMENSION, BAKED_PROBE_VECS,
    BAKED_SLOT_TABLE_BYTES, MAX_BAKED_PAGES, MAX_BAKED_PROBE_RECORDS, MAX_BAKED_PROBE_VOLUMES,
};

use super::{
    context::Gpu,
    memory::{Buffer, Image},
};

const PAGE_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

struct PageSlot {
    image: Rc<Image>,
    hash: u64,
}

pub(super) struct BakedPass {
    gpu: Rc<Gpu>,
    radiance: [Option<PageSlot>; MAX_BAKED_PAGES],
    visibility: [Option<PageSlot>; MAX_BAKED_PAGES],
    dummy: Rc<Image>,
    slots: Buffer,
    probes: Buffer,
    bytes: u64,
    pub revision: u64,
}

impl BakedPass {
    pub fn new(gpu: &Rc<Gpu>) -> super::Result<Self> {
        let dummy = Rc::new(Image::new(
            gpu,
            [1, 1],
            PAGE_FORMAT,
            vk::ImageUsageFlags::SAMPLED,
            vk::ImageAspectFlags::COLOR,
        )?);
        let mut slots = Buffer::host(
            gpu,
            BAKED_SLOT_TABLE_BYTES,
            vk::BufferUsageFlags::STORAGE_BUFFER,
        )?;
        let probe_bytes = (MAX_BAKED_PROBE_VOLUMES
            * MAX_BAKED_PROBE_RECORDS
            * BAKED_PROBE_VECS
            * std::mem::size_of::<[f32; 4]>()) as u64;
        let mut probes = Buffer::host(gpu, probe_bytes, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        slots.write(0, &vec![0u8; BAKED_SLOT_TABLE_BYTES as usize]);
        probes.write(0, &vec![0u8; probe_bytes as usize]);
        Ok(Self {
            gpu: Rc::clone(gpu),
            radiance: std::array::from_fn(|_| None),
            visibility: std::array::from_fn(|_| None),
            dummy,
            slots,
            probes,
            bytes: 0,
            revision: u64::MAX,
        })
    }

    /// Binds the fixed baked slots into one scene descriptor set. Called for
    /// every resident set at creation and again whenever the bake revision
    /// changes.
    pub fn write(&self, set: vk::DescriptorSet) -> super::Result<()> {
        for slot in 0..MAX_BAKED_PAGES {
            let radiance = self.radiance[slot]
                .as_ref()
                .map_or(self.dummy.view, |page| page.image.view);
            let visibility = self.visibility[slot]
                .as_ref()
                .map_or(self.dummy.view, |page| page.image.view);
            let image_info = [vk::DescriptorImageInfo::default()
                .image_view(radiance)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let visibility_info = [vk::DescriptorImageInfo::default()
                .image_view(visibility)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let writes = [
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(11 + (slot as u32) * 2)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&image_info),
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(12 + (slot as u32) * 2)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&visibility_info),
            ];
            unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
        }
        let buffers = [
            vk::DescriptorBufferInfo::default()
                .buffer(self.slots.raw)
                .range(self.slots.size),
            vk::DescriptorBufferInfo::default()
                .buffer(self.probes.raw)
                .range(self.probes.size),
        ];
        let writes = [
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(19)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&buffers[..1]),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(20)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&buffers[1..2]),
        ];
        unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
        Ok(())
    }

    /// Writes changed pages and tables. Returns the number of uploaded bytes.
    /// Staging buffers stay alive through the caller-owned list until it waits.
    pub fn prepare(
        &mut self,
        cmd: vk::CommandBuffer,
        baked: &BakedLighting,
        staging: &mut Vec<Buffer>,
    ) -> super::Result<u64> {
        let mut uploaded = 0u64;
        self.slots.write(0, bytemuck::cast_slice(&baked.slots));
        let probe_stride = (MAX_BAKED_PROBE_RECORDS
            * BAKED_PROBE_VECS
            * std::mem::size_of::<[f32; 4]>()) as u64;
        for (index, volume) in baked.probes.iter().enumerate() {
            let Some(volume) = volume else {
                continue;
            };
            let bytes = bytemuck::cast_slice(volume.records.as_slice());
            if bytes.len() as u64 > probe_stride {
                return Err(super::Error::Invalid("baked probe volume exceeds its slot"));
            }
            self.probes.write(index as u64 * probe_stride, bytes);
        }
        for slot in 0..MAX_BAKED_PAGES {
            let next = baked.radiance[slot].as_ref();
            let next_hash = next.map(|page| page.content_hash);
            let current_hash = self.radiance[slot].as_ref().map(|page| page.hash);
            if current_hash != next_hash {
                match next {
                    Some(page) => {
                        let image = Rc::new(Image::with_levels(
                            &self.gpu,
                            [BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION],
                            PAGE_FORMAT,
                            vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
                            vk::ImageAspectFlags::COLOR,
                            1,
                        )?);
                        let mut buffer = Buffer::host(
                            &self.gpu,
                            BAKED_PAGE_BYTES,
                            vk::BufferUsageFlags::TRANSFER_SRC,
                        )?;
                        buffer.write(0, &page.rgba);
                        unsafe {
                            super::memory::upload_texture(
                                &self.gpu.device,
                                cmd,
                                buffer.raw,
                                0,
                                image.raw,
                                &[([BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION], 0)],
                                1,
                            );
                        }
                        staging.push(buffer);
                        uploaded = uploaded.saturating_add(BAKED_PAGE_BYTES);
                        self.radiance[slot] = Some(PageSlot {
                            image,
                            hash: page.content_hash,
                        });
                    }
                    None => self.radiance[slot] = None,
                }
            }
            let next = baked.visibility[slot].as_ref();
            let next_hash = next.map(|page| page.content_hash);
            let current_hash = self.visibility[slot].as_ref().map(|page| page.hash);
            if current_hash != next_hash {
                match next {
                    Some(page) => {
                        let image = Rc::new(Image::with_levels(
                            &self.gpu,
                            [BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION],
                            PAGE_FORMAT,
                            vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
                            vk::ImageAspectFlags::COLOR,
                            1,
                        )?);
                        let mut buffer = Buffer::host(
                            &self.gpu,
                            BAKED_PAGE_BYTES,
                            vk::BufferUsageFlags::TRANSFER_SRC,
                        )?;
                        buffer.write(0, &page.rgba);
                        unsafe {
                            super::memory::upload_texture(
                                &self.gpu.device,
                                cmd,
                                buffer.raw,
                                0,
                                image.raw,
                                &[([BAKED_PAGE_DIMENSION, BAKED_PAGE_DIMENSION], 0)],
                                1,
                            );
                        }
                        staging.push(buffer);
                        uploaded = uploaded.saturating_add(BAKED_PAGE_BYTES);
                        self.visibility[slot] = Some(PageSlot {
                            image,
                            hash: page.content_hash,
                        });
                    }
                    None => self.visibility[slot] = None,
                }
            }
        }
        self.bytes = (self.radiance.iter().flatten().count()
            + self.visibility.iter().flatten().count()) as u64
            * BAKED_PAGE_BYTES
            + baked
                .probes
                .iter()
                .flatten()
                .count()
                .saturating_mul(probe_stride as usize) as u64;
        Ok(uploaded)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}
