//! Bounded clipboard ingestion outside the UI thread.
use raf_ai::chat_media::{ChatImage, MAX_IMAGE_BYTES};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

mod thumbnails;
pub(crate) use thumbnails::AgentThumbnails;

pub(crate) type MediaReceiver = Receiver<Vec<Result<ChatImage, String>>>;

pub(crate) fn crop_job(root: PathBuf, file: String, rect: [u32; 4]) -> MediaReceiver {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = (|| {
            let path = raf_ai::chat_media::project_image_path(&root, &file)
                .map_err(|_| "agent.media.invalid_file")?;
            let reader = image::ImageReader::open(path).map_err(|_| "agent.media.invalid_file")?;
            let source = decode_attachment(reader)?;
            let [x, y, width, height] = rect;
            if width == 0 || height == 0 || x.saturating_add(width) > source.width()
                || y.saturating_add(height) > source.height()
            {
                return Err("agent.media.crop_invalid".into());
            }
            save_image(&root, source.crop_imm(x, y, width, height), 0)
        })();
        let _ = tx.send(vec![result]);
    });
    rx
}

pub(crate) fn open_project_image_job(root: PathBuf, path: String, language: raf_core::Language)
    -> Receiver<Result<ChatImage, String>>
{
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(open_project_image(&root, &path, language));
    });
    rx
}

pub(crate) fn open_project_image(root: &Path, path: &str, language: raf_core::Language) -> Result<ChatImage, String> {
    let relative = path.replace('\\', "/");
    if let Ok(file) = raf_ai::chat_media::project_image_path(root, &relative) {
        let (width, height) = image::image_dimensions(file).map_err(|error| error.to_string())?;
        return Ok(ChatImage { file: relative, width, height });
    }
    if !Path::new(&relative).extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp")
    }) {
        return Err(raf_core::i18n::t("agent.media.invalid_file", language));
    }
    let path = raf_core::project_store::confined_path(root, Path::new(&relative))?;
    import_file(root, &path, 0).map_err(|key| raf_core::i18n::t(&key, language))
}

pub(crate) fn clipboard_job(root: PathBuf, edge: u32) -> MediaReceiver {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(vec![save_clipboard(root, edge)]);
    });
    rx
}

pub(crate) fn files_job(root: PathBuf, files: Vec<PathBuf>, edge: u32) -> MediaReceiver {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let results = files
            .iter()
            .map(|path| import_file(&root, path, edge))
            .collect();
        let _ = tx.send(results);
    });
    rx
}

fn import_file(root: &Path, source: &Path, edge: u32) -> Result<ChatImage, String> {
    use std::io::Read;
    // User-authorized local file reads only; normalized copies are project-owned.
    let mut bytes = Vec::new();
    let file = std::fs::File::open(source).map_err(|_| "agent.media.invalid_file")?;
    if !file
        .metadata()
        .map_err(|_| "agent.media.invalid_file")?
        .is_file()
    {
        return Err("agent.media.invalid_file".into());
    }
    file.take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "agent.media.invalid_file")?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("agent.media.too_large".into());
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "agent.media.invalid_file")?;
    save_image(root, decode_attachment(reader)?, edge)
}

fn decode_attachment<R: std::io::BufRead + std::io::Seek>(
    mut reader: image::ImageReader<R>,
) -> Result<image::DynamicImage, String> {
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err("agent.media.invalid_file".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| "agent.media.invalid_file".into())
}

fn save_clipboard(root: PathBuf, edge: u32) -> Result<ChatImage, String> {
    use raf_render::api_graphic_basic::ui_surface::NativeUiInputBridge;
    let (width, height, rgba) =
        NativeUiInputBridge::read_clipboard_rgba().ok_or("agent.media.no_image")?;
    let source =
        image::RgbaImage::from_raw(width, height, rgba).ok_or("agent.media.invalid_file")?;
    save_image(&root, image::DynamicImage::ImageRgba8(source), edge)
}

fn save_image(root: &Path, source: image::DynamicImage, edge: u32) -> Result<ChatImage, String> {
    let normalized = if edge > 0 && source.width().max(source.height()) > edge {
        source.thumbnail(edge, edge)
    } else {
        source
    };
    let mut buffer = std::io::Cursor::new(Vec::new());
    normalized
        .write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|_| "agent.media.invalid_file")?;
    if buffer.get_ref().len() as u64 > MAX_IMAGE_BYTES {
        return Err("agent.media.too_large".into());
    }
    let project = root.canonicalize().map_err(|_| "agent.media.save_failed")?;
    let ai = project.join(".ai");
    if ai.exists()
        && !ai
            .canonicalize()
            .map_err(|_| "agent.media.save_failed")?
            .starts_with(&project)
    {
        return Err("agent.media.save_failed".into());
    }
    std::fs::create_dir_all(&ai).map_err(|_| "agent.media.save_failed")?;
    let media = ai.join("agent_media");
    if media.exists()
        && !media
            .canonicalize()
            .map_err(|_| "agent.media.save_failed")?
            .starts_with(&project)
    {
        return Err("agent.media.save_failed".into());
    }
    std::fs::create_dir_all(&media).map_err(|_| "agent.media.save_failed")?;
    let mut total = 0u64;
    let mut count = 0;
    for entry in std::fs::read_dir(&media)
        .map_err(|_| "agent.media.save_failed")?
        .take(257)
    {
        total = total.saturating_add(
            entry
                .map_err(|_| "agent.media.save_failed")?
                .metadata()
                .map_err(|_| "agent.media.save_failed")?
                .len(),
        );
        count += 1;
    }
    if count >= 256 || total + buffer.get_ref().len() as u64 > 64 * 1024 * 1024 {
        return Err("agent.media.storage_full".into());
    }
    let file = format!("{}.png", uuid::Uuid::new_v4());
    use std::io::Write;
    let mut destination = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(media.join(&file))
        .map_err(|_| "agent.media.save_failed")?;
    destination
        .write_all(buffer.get_ref())
        .and_then(|_| destination.sync_all())
        .map_err(|_| "agent.media.save_failed")?;
    Ok(ChatImage {
        file,
        width: normalized.width(),
        height: normalized.height(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_image_import_normalizes_and_builds_real_multimodal_content() {
        let directory =
            std::env::temp_dir().join(format!("raf-agent-media-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("reference.png");
        image::DynamicImage::new_rgba8(2048, 512)
            .save(&source)
            .unwrap();
        let original = import_file(&directory, &source, 0).unwrap();
        assert_eq!((original.width, original.height), (2048, 512));
        let crop = crop_job(directory.clone(), original.file, [4, 8, 90, 36])
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .pop()
            .unwrap()
            .unwrap();
        assert_eq!((crop.width, crop.height), (90, 36));
        let attachment = import_file(&directory, &source, 1024).unwrap();
        assert_eq!((attachment.width, attachment.height), (1024, 256));
        assert!(source.exists(), "import must not move the original");
        let stored = directory.join(".ai/agent_media").join(&attachment.file);
        let decoded = image::open(&stored).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1024, 256));
        let part = raf_ai::chat_media::image_part(&directory, &attachment).unwrap();
        assert_eq!(part["type"], "image_url");
        assert!(part["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,iVBOR"));
        assert!(import_file(&directory, &directory, 1024).is_err());
        assert!(raf_ai::chat_media::image_part(
            &directory,
            &ChatImage {
                file: "../reference.png".into(),
                width: 1,
                height: 1
            }
        )
        .is_err());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
