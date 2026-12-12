use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use raf_render::api_graphic_basic::ui_surface::DirectUiSurfaceHost;

use crate::agent_workspace_surface::{
    attachment_image_key, collect_evidence_artifacts, evidence_image_key,
};
use crate::panels::ai_chat::AgentPanel;

const SIZE: [u32; 2] = [160, 90];
const DISPLAY_BUDGET: usize = 64;

type ThumbnailBatch = Vec<(String, Option<Vec<u8>>)>;

#[derive(Default)]
pub(crate) struct AgentThumbnails {
    root: Option<PathBuf>,
    loaded: BTreeMap<String, String>,
    requested: Vec<(String, String)>,
    job: Option<Receiver<ThumbnailBatch>>,
    wanted: BTreeMap<String, String>,
    revision: Option<(u64, u64)>,
}

impl AgentThumbnails {
    pub(crate) fn pending(&self) -> bool {
        self.job.is_some()
    }

    pub(crate) fn sync(
        &mut self,
        host: &mut DirectUiSurfaceHost,
        context: Option<(&Path, &AgentPanel)>,
    ) -> bool {
        let root = context.map(|(root, _)| root);
        let mut changed = false;
        if root != self.root.as_deref() {
            for key in self.loaded.keys() {
                host.images_mut().remove(key);
            }
            self.loaded.clear();
            self.requested.clear();
            self.job = None;
            self.revision = None;
            self.wanted.clear();
            self.root = root.map(Path::to_path_buf);
            changed = true;
        }
        let Some((root, panel)) = context else {
            return changed;
        };
        let revision = (panel.visual_revision(), panel.runtime.message_revision());
        if self.revision != Some(revision) {
            self.wanted = desired_images(panel);
            self.revision = Some(revision);
        } else if self.job.is_none() {
            return changed;
        }
        let wanted = &self.wanted;
        if let Some(job) = &self.job {
            match job.try_recv() {
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => self.job = None,
                Ok(batch) => {
                    self.job = None;
                    for (key, pixels) in batch {
                        if let Some((_, file)) = self.requested.iter().find(|(id, _)| *id == key) {
                            if wanted.get(&key) != Some(file) {
                                continue;
                            }
                            if let Some(pixels) = pixels {
                                changed |= host
                                    .images_mut()
                                    .insert_rgba(key.clone(), SIZE, pixels)
                                    .is_ok();
                            }
                            self.loaded.insert(key, file.clone());
                        }
                    }
                }
            }
        }
        self.loaded.retain(|key, file| {
            let keep = wanted.get(key) == Some(&*file);
            if !keep {
                host.images_mut().remove(key);
                changed = true;
            }
            keep
        });
        let missing: Vec<_> = wanted
            .iter()
            .filter(|(key, _)| !self.loaded.contains_key(*key))
            .map(|(key, file)| (key.clone(), file.clone()))
            .collect();
        if !missing.is_empty() {
            let (tx, rx) = mpsc::sync_channel(1);
            let paths = missing.clone();
            let root = root.to_path_buf();
            std::thread::spawn(move || {
                let thumbnails = paths
                    .into_iter()
                    .map(|(key, file)| {
                        let pixels = raf_ai::chat_media::project_image_path(&root, &file)
                            .ok()
                            .and_then(|path| thumbnail(&path));
                        (key, pixels)
                    })
                    .collect();
                let _ = tx.send(thumbnails);
            });
            self.requested = missing;
            self.job = Some(rx);
        }
        changed
    }
}

fn desired_images(panel: &AgentPanel) -> BTreeMap<String, String> {
    let drafts = panel
        .history
        .active_session()
        .into_iter()
        .flat_map(|session| &session.draft_images);
    let sent = panel
        .runtime
        .messages
        .iter()
        .rev()
        .take(32)
        .flat_map(|message| message.image_delivery.iter().map(|receipt| &receipt.image));
    drafts
        .map(|image| (attachment_image_key(&image.file), image.file.clone()))
        .chain(sent.map(|image| (evidence_image_key(&image.file), image.file.clone())))
        .chain(
            collect_evidence_artifacts(panel)
                .into_iter()
                .map(|artifact| (evidence_image_key(&artifact.uri), artifact.uri)),
        )
        .take(DISPLAY_BUDGET)
        .collect()
}

fn thumbnail(path: &Path) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let resized = reader.decode().ok()?.thumbnail(SIZE[0], SIZE[1]).to_rgba8();
    let mut canvas = image::RgbaImage::from_pixel(SIZE[0], SIZE[1], image::Rgba([18, 19, 22, 255]));
    image::imageops::overlay(
        &mut canvas,
        &resized,
        i64::from((SIZE[0] - resized.width()) / 2),
        i64::from((SIZE[1] - resized.height()) / 2),
    );
    Some(canvas.into_raw())
}
