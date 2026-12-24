//! Project-relative `.rafbillboard` billboard documents.
//!
//! A billboard document is a versioned RON or JSON file below
//! `<project>/assets` that stores one [`BillboardAsset`] plus lightweight
//! authoring metadata. Texture references follow the same project-relative
//! contract as Material v2 documents and are normalized once on load/save.

use std::io::Read;
use std::path::{Path, PathBuf};

use raf_core::scene::billboard::{
    BillboardAsset, MAX_BILLBOARD_NAME_BYTES, MAX_BILLBOARD_TEXTURE_PATH_BYTES,
};
use serde::{Deserialize, Serialize};

use crate::asset_paths;
use crate::material_document::{
    fnv1a64, normalize_material_texture_reference, MaterialDocumentFormat,
};

/// Extension shared by portable billboard documents.
pub const BILLBOARD_DOCUMENT_EXTENSION: &str = "rafbillboard";
/// Current document schema version. Unknown versions are rejected.
pub const BILLBOARD_DOCUMENT_VERSION: u32 = 1;
/// Hard cap for one `.rafbillboard` document.
pub const MAX_BILLBOARD_DOCUMENT_BYTES: u64 = 512 * 1024;
/// Cap for one metadata string (generator or notes).
pub const MAX_BILLBOARD_DOCUMENT_METADATA_BYTES: usize = 2048;

/// Format used to encode a billboard document.
pub type BillboardDocumentFormat = MaterialDocumentFormat;

/// Optional authoring metadata that does not affect rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BillboardDocumentMetadata {
    /// Tool that last wrote the document.
    pub generator: String,
    /// Free-form author notes. Never interpreted by the runtime.
    pub notes: String,
}

impl Default for BillboardDocumentMetadata {
    fn default() -> Self {
        Self {
            generator: format!("AuraRafi raf_assets {}", env!("CARGO_PKG_VERSION")),
            notes: String::new(),
        }
    }
}

/// Versioned billboard document payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BillboardDocument {
    /// Schema version. Only [`BILLBOARD_DOCUMENT_VERSION`] is accepted.
    pub format_version: u32,
    /// Portable billboard data.
    pub asset: BillboardAsset,
    /// Optional authoring metadata.
    pub metadata: BillboardDocumentMetadata,
}

impl Default for BillboardDocument {
    fn default() -> Self {
        Self {
            format_version: BILLBOARD_DOCUMENT_VERSION,
            asset: BillboardAsset::default(),
            metadata: BillboardDocumentMetadata::default(),
        }
    }
}

impl BillboardDocument {
    /// Wrap an asset in a current-version document with default metadata.
    pub fn new(asset: BillboardAsset) -> Self {
        Self {
            asset,
            ..Self::default()
        }
    }

    /// Validate the version, metadata and a normalized copy of the asset.
    pub fn validate(&self) -> Result<(), String> {
        validate_billboard_document(self)
    }
}

/// True when a reference names a `.rafbillboard` document.
pub fn is_billboard_document_reference(reference: &str) -> bool {
    Path::new(reference.trim())
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(BILLBOARD_DOCUMENT_EXTENSION))
}

/// Normalize a `.rafbillboard` reference relative to the project assets root.
pub fn normalize_billboard_document_reference(reference: &str) -> Result<String, String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Err("Billboard document reference must not be empty.".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Billboard document reference contains control characters.".to_string());
    }
    let normalized = asset_paths::normalize_reference(trimmed)?;
    if normalized
        .split('/')
        .next()
        .is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        return Err(format!(
            "Billboard document reference '{reference}' resolves to assets/assets/...; remove the extra assets/ prefix."
        ));
    }
    let extension = Path::new(&normalized)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if !extension.eq_ignore_ascii_case(BILLBOARD_DOCUMENT_EXTENSION) {
        return Err(format!(
            "Billboard documents must use the .{BILLBOARD_DOCUMENT_EXTENSION} extension."
        ));
    }
    if normalized.len() > MAX_BILLBOARD_TEXTURE_PATH_BYTES {
        return Err(format!(
            "Billboard document path exceeds {MAX_BILLBOARD_TEXTURE_PATH_BYTES} bytes."
        ));
    }
    Ok(normalized)
}

/// Normalize the texture reference, validate the payload and refresh the hash.
pub fn normalize_billboard_asset(asset: &mut BillboardAsset) -> Result<(), String> {
    let texture = normalize_material_texture_reference(&asset.texture)?;
    asset.texture = texture;
    if asset.name.trim().is_empty() {
        asset.name = "Billboard".to_string();
    }
    if asset.name.len() > MAX_BILLBOARD_NAME_BYTES {
        return Err(format!(
            "Billboard name must be 1..={MAX_BILLBOARD_NAME_BYTES} bytes."
        ));
    }
    asset.validate()?;
    asset.content_hash = Some(billboard_asset_content_hash(asset)?);
    Ok(())
}

/// Stable FNV-1a content hash of the portable billboard fields.
///
/// The stored hash is excluded so setting or clearing it does not change the
/// result. Canonical JSON keeps the hash independent of RON/JSON storage.
pub fn billboard_asset_content_hash(asset: &BillboardAsset) -> Result<String, String> {
    let mut canonical = asset.clone();
    canonical.content_hash = None;
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|error| format!("Cannot hash billboard asset: {error}"))?;
    Ok(format!("fnv1a64:{:016x}", fnv1a64(&bytes)))
}

/// Validate a billboard document without mutating it.
pub fn validate_billboard_document(document: &BillboardDocument) -> Result<(), String> {
    if document.format_version != BILLBOARD_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported billboard document version {}; this build reads version {BILLBOARD_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    validate_metadata(&document.metadata)?;
    let mut asset = document.asset.clone();
    normalize_billboard_asset(&mut asset)
}

/// Normalize the texture reference, validate and refresh the derived hash.
pub fn canonicalize_billboard_document(document: &mut BillboardDocument) -> Result<(), String> {
    if document.format_version != BILLBOARD_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported billboard document version {}; this build writes version {BILLBOARD_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    validate_metadata(&document.metadata)?;
    normalize_billboard_asset(&mut document.asset)
}

fn validate_metadata(metadata: &BillboardDocumentMetadata) -> Result<(), String> {
    for (label, value) in [
        ("generator", &metadata.generator),
        ("notes", &metadata.notes),
    ] {
        if value.len() > MAX_BILLBOARD_DOCUMENT_METADATA_BYTES {
            return Err(format!(
                "Billboard document {label} exceeds {MAX_BILLBOARD_DOCUMENT_METADATA_BYTES} bytes."
            ));
        }
        if value
            .chars()
            .any(|character| character.is_control() && character != '\n' && character != '\t')
        {
            return Err(format!(
                "Billboard document {label} contains control characters."
            ));
        }
    }
    Ok(())
}

/// Read and validate one billboard document from the project.
pub fn load_billboard_document(
    project_root: &Path,
    reference: &str,
) -> Result<BillboardDocument, String> {
    let normalized = normalize_billboard_document_reference(reference)?;
    let project = project_root.canonicalize().map_err(|error| {
        format!(
            "Cannot resolve project root '{}': {error}",
            project_root.display()
        )
    })?;
    let assets = project.join("assets");
    if !assets.is_dir() {
        return Err(format!(
            "Project assets directory '{}' does not exist.",
            assets.display()
        ));
    }
    let candidate = raf_core::project_store::confined_path(
        &project,
        &Path::new("assets").join(&normalized),
    )
    .map_err(|_| {
        format!(
            "Billboard document '{normalized}' resolves outside the project assets directory."
        )
    })?;
    let metadata = std::fs::metadata(&candidate)
        .map_err(|error| format!("Billboard document '{normalized}' was not found: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("Billboard document '{normalized}' is not a file."));
    }
    if metadata.len() > MAX_BILLBOARD_DOCUMENT_BYTES {
        return Err(format!(
            "Billboard document '{normalized}' is {} bytes; the limit is {MAX_BILLBOARD_DOCUMENT_BYTES}.",
            metadata.len()
        ));
    }
    let assets = assets
        .canonicalize()
        .map_err(|error| format!("Cannot resolve project assets: {error}"))?;
    let file = candidate
        .canonicalize()
        .map_err(|error| format!("Cannot resolve billboard document '{normalized}': {error}"))?;
    if !file.starts_with(&assets) {
        return Err(format!(
            "Billboard document '{normalized}' resolves outside the project assets directory."
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&file)
        .map_err(|error| format!("Cannot open billboard document '{normalized}': {error}"))?
        .take(MAX_BILLBOARD_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read billboard document '{normalized}': {error}"))?;
    if bytes.len() as u64 > MAX_BILLBOARD_DOCUMENT_BYTES {
        return Err(format!(
            "Billboard document '{normalized}' exceeds the {MAX_BILLBOARD_DOCUMENT_BYTES} byte limit."
        ));
    }
    decode_billboard_document(&bytes)
}

/// Atomically write one billboard document as RON, replacing an existing file.
pub fn save_billboard_document(
    project_root: &Path,
    reference: &str,
    document: &BillboardDocument,
) -> Result<BillboardDocument, String> {
    save_billboard_document_as(
        project_root,
        reference,
        document,
        MaterialDocumentFormat::Ron,
    )
}

/// Atomically write one billboard document in the requested format.
pub fn save_billboard_document_as(
    project_root: &Path,
    reference: &str,
    document: &BillboardDocument,
    format: MaterialDocumentFormat,
) -> Result<BillboardDocument, String> {
    let normalized = normalize_billboard_document_reference(reference)?;
    let mut canonical = document.clone();
    canonicalize_billboard_document(&mut canonical)?;
    let bytes = encode_billboard_document(&canonical, format)?;
    let target = resolve_write_target(project_root, &normalized)?;
    raf_core::project_store::write_atomic(&target, &bytes)?;
    Ok(canonical)
}

/// Atomically create a new billboard document, rejecting an existing file.
pub fn create_billboard_document(
    project_root: &Path,
    reference: &str,
    document: &BillboardDocument,
) -> Result<BillboardDocument, String> {
    let normalized = normalize_billboard_document_reference(reference)?;
    let target = resolve_write_target(project_root, &normalized)?;
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err(format!(
            "Billboard document '{normalized}' already exists; open and save it explicitly."
        ));
    }
    save_billboard_document_as(
        project_root,
        &normalized,
        document,
        MaterialDocumentFormat::Ron,
    )
}

fn resolve_write_target(project_root: &Path, normalized: &str) -> Result<PathBuf, String> {
    let project = project_root.canonicalize().map_err(|error| {
        format!(
            "Cannot resolve project root '{}': {error}",
            project_root.display()
        )
    })?;
    let assets = project.join("assets");
    std::fs::create_dir_all(&assets)
        .map_err(|error| format!("Cannot create project assets directory: {error}"))?;
    let assets = assets
        .canonicalize()
        .map_err(|error| format!("Cannot resolve project assets directory: {error}"))?;
    if !assets.starts_with(&project) || assets == project {
        return Err("Project assets directory resolves outside the project.".to_string());
    }
    raf_core::project_store::confined_path(&project, &Path::new("assets").join(normalized))
        .map_err(|_| {
            format!(
                "Billboard document '{normalized}' resolves outside the project assets directory."
            )
        })
}

fn encode_billboard_document(
    document: &BillboardDocument,
    format: MaterialDocumentFormat,
) -> Result<Vec<u8>, String> {
    let bytes = match format {
        MaterialDocumentFormat::Ron => {
            ron::ser::to_string_pretty(document, ron::ser::PrettyConfig::default())
                .map_err(|error| format!("Cannot encode billboard document as RON: {error}"))?
                .into_bytes()
        }
        MaterialDocumentFormat::Json => serde_json::to_vec_pretty(document)
            .map_err(|error| format!("Cannot encode billboard document as JSON: {error}"))?,
    };
    if bytes.len() as u64 > MAX_BILLBOARD_DOCUMENT_BYTES {
        return Err(format!(
            "Billboard document is {} bytes; the limit is {MAX_BILLBOARD_DOCUMENT_BYTES}.",
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn decode_billboard_document(bytes: &[u8]) -> Result<BillboardDocument, String> {
    let format = MaterialDocumentFormat::detect(bytes).ok_or_else(|| {
        "Billboard documents must start with a RON '(' or a JSON '{' object.".to_string()
    })?;
    let mut document: BillboardDocument = match format {
        MaterialDocumentFormat::Ron => {
            let text = std::str::from_utf8(bytes)
                .map_err(|error| format!("Billboard document is not valid UTF-8: {error}"))?;
            ron::from_str(text)
                .map_err(|error| format!("Invalid RON billboard document: {error}"))?
        }
        MaterialDocumentFormat::Json => serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid JSON billboard document: {error}"))?,
    };
    if document.format_version != BILLBOARD_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported billboard document version {}; this build reads version {BILLBOARD_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    canonicalize_billboard_document(&mut document)?;
    Ok(document)
}

#[cfg(test)]
mod tests;
