//! Project-relative `.rafmat` material documents.
//!
//! A material document is a versioned RON or JSON file below
//! `<project>/assets` that stores one [`MaterialAsset`] plus lightweight
//! metadata. Texture references inside the asset are project-relative below
//! the assets root and never include the `assets/` prefix, matching the
//! contract already used by [`raf_core::scene::MaterialAsset`] and scene nodes.
//!
//! ## Resolution precedence
//!
//! [`resolve_material_ref`] is authoritative for scene material references:
//!
//! 1. When [`raf_core::scene::MaterialRef::path`] is present, the `.rafmat`
//!    document is loaded and its asset wins.
//! 2. [`raf_core::scene::MaterialRef::asset`] is only an inline snapshot. It is
//!    returned unchanged when the path is absent.
//! 3. When a path is present but cannot be normalized, read, parsed or
//!    validated, the inline snapshot is returned as an explicit fallback with
//!    a diagnostic. A broken path is never silently accepted.
//!
//! [`upgrade_material_ref`] applies the same rules in place so importers may
//! keep inline GLB snapshots while later replacing them with the document
//! asset. [`resolve_scene_materials`] applies that upgrade to a whole scene.
//!
//! ## Texture choices
//!
//! [`list_material_image_assets`] and
//! [`validate_material_texture_for_slot`] are read-only helpers for a texture
//! picker. They report dimensions and format without decoding full pixels and
//! never mutate the material or the scene.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use raf_core::scene::{MaterialAsset, MaterialRef, SceneGraph};
use serde::{Deserialize, Serialize};

use crate::asset_paths;

/// Extension shared by portable material documents.
pub const MATERIAL_DOCUMENT_EXTENSION: &str = "rafmat";
/// Current document schema version. Unknown versions are rejected.
pub const MATERIAL_DOCUMENT_VERSION: u32 = 1;
/// Hard cap for one `.rafmat` document.
pub const MAX_MATERIAL_DOCUMENT_BYTES: u64 = 1024 * 1024;
/// Cap for one metadata string (generator or notes).
pub const MAX_MATERIAL_DOCUMENT_METADATA_BYTES: usize = 2048;
/// Default number of documents retained by [`MaterialDocumentCache`].
pub const MATERIAL_DOCUMENT_CACHE_CAPACITY: usize = 32;
/// Hard cap for a caller-configured document cache.
pub const MAX_MATERIAL_DOCUMENT_CACHE_CAPACITY: usize = 256;
/// Cap for the number of rows returned by [`list_material_image_assets`].
pub const MAX_MATERIAL_IMAGE_CATALOG_ENTRIES: usize = 4096;
/// Maximum directory depth walked by [`list_material_image_assets`].
pub const MAX_MATERIAL_IMAGE_SCAN_DEPTH: usize = 16;
/// Image extensions accepted by the bounded texture ingress.
pub const SUPPORTED_MATERIAL_IMAGE_EXTENSIONS: &[&str] =
    &["png", "jpg", "jpeg", "webp", "bmp", "tga"];

/// Format used to encode a material document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialDocumentFormat {
    /// Compact, comment-friendly RON. This is the default on save.
    Ron,
    /// Strict JSON for command channels and external tooling.
    Json,
}

impl MaterialDocumentFormat {
    /// Detect the format from the first non-whitespace byte.
    ///
    /// RON structs start with `(` and JSON objects with `{`. Anything else is
    /// not a material document.
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        match bytes
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace())
        {
            Some(b'{') => Some(Self::Json),
            Some(b'(') => Some(Self::Ron),
            _ => None,
        }
    }
}

/// Optional authoring metadata that does not affect rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialDocumentMetadata {
    /// Tool that last wrote the document.
    pub generator: String,
    /// Free-form author notes. Never interpreted by the runtime.
    pub notes: String,
}

impl Default for MaterialDocumentMetadata {
    fn default() -> Self {
        Self {
            generator: format!("AuraRafi raf_assets {}", env!("CARGO_PKG_VERSION")),
            notes: String::new(),
        }
    }
}

/// Versioned material document payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialDocument {
    /// Schema version. Only [`MATERIAL_DOCUMENT_VERSION`] is accepted.
    pub format_version: u32,
    /// Portable material data.
    pub asset: MaterialAsset,
    /// Optional authoring metadata.
    pub metadata: MaterialDocumentMetadata,
}

impl Default for MaterialDocument {
    fn default() -> Self {
        Self {
            format_version: MATERIAL_DOCUMENT_VERSION,
            asset: MaterialAsset::default(),
            metadata: MaterialDocumentMetadata::default(),
        }
    }
}

impl MaterialDocument {
    /// Wrap an asset in a current-version document with default metadata.
    pub fn new(asset: MaterialAsset) -> Self {
        Self {
            asset,
            ..Self::default()
        }
    }

    /// Validate the version, metadata and a normalized copy of the asset.
    ///
    /// This never mutates the document. Use [`canonicalize_material_document`]
    /// to normalize texture references and refresh the content hash.
    pub fn validate(&self) -> Result<(), String> {
        validate_material_document(self)
    }
}

/// True when a reference names a `.rafmat` document.
pub fn is_material_document_reference(reference: &str) -> bool {
    Path::new(reference.trim())
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(MATERIAL_DOCUMENT_EXTENSION))
}

/// Normalize a `.rafmat` reference relative to the project assets root.
///
/// A single optional `assets/` or `./` prefix is removed. Absolute paths, URI
/// schemes, `..` traversal, empty components and a second `assets/` prefix are
/// rejected. The extension check is ASCII case-insensitive.
pub fn normalize_material_document_reference(reference: &str) -> Result<String, String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Err("Material document reference must not be empty.".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Material document reference contains control characters.".to_string());
    }
    let normalized = asset_paths::normalize_reference(trimmed)?;
    reject_double_assets_prefix(&normalized, "Material document", reference)?;
    let extension = Path::new(&normalized)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if !extension.eq_ignore_ascii_case(MATERIAL_DOCUMENT_EXTENSION) {
        return Err(format!(
            "Material documents must use the .{MATERIAL_DOCUMENT_EXTENSION} extension."
        ));
    }
    Ok(normalized)
}

/// True when `extension` is accepted by the bounded texture ingress.
pub fn is_supported_material_image_extension(extension: &str) -> bool {
    SUPPORTED_MATERIAL_IMAGE_EXTENSIONS
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(extension))
}

/// True when a project-relative reference has a supported image extension.
pub fn is_supported_material_image_path(reference: &str) -> bool {
    Path::new(reference)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(is_supported_material_image_extension)
}

/// Normalize one material texture reference exactly once.
///
/// `embedded:image/<index>` markers produced by glTF/GLB import are preserved
/// as provenance metadata. Every other reference must be a project-relative
/// image below the assets root with a supported extension. A single `assets/`
/// or `./` prefix is accepted and removed; `assets/assets/...`, absolute paths,
/// `..` traversal and unsupported extensions are rejected.
pub fn normalize_material_texture_reference(reference: &str) -> Result<String, String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Err("Material texture reference must not be empty.".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Material texture reference contains control characters.".to_string());
    }
    if let Some(index) = trimmed.strip_prefix("embedded:image/") {
        if !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(trimmed.to_string());
        }
        return Err(format!(
            "Embedded texture reference '{reference}' must use embedded:image/<index>."
        ));
    }
    if trimmed.starts_with("embedded:") {
        return Err(format!(
            "Embedded texture reference '{reference}' is not a supported image marker."
        ));
    }

    let normalized = asset_paths::normalize_reference(trimmed)?;
    reject_double_assets_prefix(&normalized, "Material texture", reference)?;
    let extension = Path::new(&normalized)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if extension.is_empty() {
        return Err(format!(
            "Material texture reference '{reference}' requires a file extension."
        ));
    }
    if !is_supported_material_image_extension(extension) {
        return Err(format!(
            "Material texture reference '{reference}' uses unsupported extension '.{extension}'; expected one of {}.",
            SUPPORTED_MATERIAL_IMAGE_EXTENSIONS.join(", ")
        ));
    }
    Ok(normalized)
}

/// Normalize every texture slot and refresh the derived content hash.
///
/// References are normalized once, so running this twice is stable. The
/// function validates the asset and fails on invalid ranges, paths or
/// extensions instead of writing a broken document.
pub fn normalize_material_asset(asset: &mut MaterialAsset) -> Result<(), String> {
    for slot in [
        &mut asset.base_color_texture,
        &mut asset.metallic_roughness_texture,
        &mut asset.normal_texture,
        &mut asset.emissive_texture,
        &mut asset.occlusion_texture,
    ] {
        if let Some(reference) = slot.as_deref() {
            *slot = Some(normalize_material_texture_reference(reference)?);
        }
    }
    asset.validate()?;
    asset.content_hash = Some(material_asset_content_hash(asset)?);
    Ok(())
}

/// Stable FNV-1a content hash of the portable asset fields.
///
/// The stored `content_hash` is excluded, so setting or clearing it does not
/// change the result. Canonical JSON is used as the hashing input, which keeps
/// the hash independent of whether the document is saved as RON or JSON.
pub fn material_asset_content_hash(asset: &MaterialAsset) -> Result<String, String> {
    let mut canonical = asset.clone();
    canonical.content_hash = None;
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|error| format!("Cannot hash material asset: {error}"))?;
    Ok(format!("fnv1a64:{:016x}", fnv1a64(&bytes)))
}

/// Validate a material document without mutating it.
pub fn validate_material_document(document: &MaterialDocument) -> Result<(), String> {
    if document.format_version != MATERIAL_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported material document version {}; this build reads version {MATERIAL_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    validate_metadata(&document.metadata)?;
    let mut asset = document.asset.clone();
    normalize_material_asset(&mut asset)
}

/// Normalize texture references, validate the payload and refresh the hash.
///
/// The document keeps its declared version; unsupported versions are rejected.
pub fn canonicalize_material_document(document: &mut MaterialDocument) -> Result<(), String> {
    if document.format_version != MATERIAL_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported material document version {}; this build writes version {MATERIAL_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    validate_metadata(&document.metadata)?;
    normalize_material_asset(&mut document.asset)
}

fn validate_metadata(metadata: &MaterialDocumentMetadata) -> Result<(), String> {
    for (label, value) in [
        ("generator", &metadata.generator),
        ("notes", &metadata.notes),
    ] {
        if value.len() > MAX_MATERIAL_DOCUMENT_METADATA_BYTES {
            return Err(format!(
                "Material document {label} exceeds {MAX_MATERIAL_DOCUMENT_METADATA_BYTES} bytes."
            ));
        }
        if value
            .chars()
            .any(|character| character.is_control() && character != '\n' && character != '\t')
        {
            return Err(format!(
                "Material document {label} contains control characters."
            ));
        }
    }
    Ok(())
}

fn reject_double_assets_prefix(
    normalized: &str,
    label: &str,
    original: &str,
) -> Result<(), String> {
    if normalized
        .split('/')
        .next()
        .is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        return Err(format!(
            "{label} reference '{original}' resolves to assets/assets/...; remove the extra assets/ prefix."
        ));
    }
    Ok(())
}

/// Read and validate one material document from the project.
///
/// Texture references are normalized once and the derived content hash is
/// refreshed before the document is returned.
pub fn load_material_document(
    project_root: &Path,
    reference: &str,
) -> Result<MaterialDocument, String> {
    let read = read_material_document(project_root, reference)?;
    decode_material_document(&read.bytes).map(|(document, _)| document)
}

/// Atomically write one material document as RON.
///
/// The returned document is the canonicalized copy that was written: texture
/// references are normalized and [`MaterialAsset::content_hash`] is refreshed.
/// Existing documents are replaced atomically; use [`create_material_document`]
/// when an existing file must be rejected.
pub fn save_material_document(
    project_root: &Path,
    reference: &str,
    document: &MaterialDocument,
) -> Result<MaterialDocument, String> {
    save_material_document_as(
        project_root,
        reference,
        document,
        MaterialDocumentFormat::Ron,
    )
}

/// Atomically write one material document in the requested format.
pub fn save_material_document_as(
    project_root: &Path,
    reference: &str,
    document: &MaterialDocument,
    format: MaterialDocumentFormat,
) -> Result<MaterialDocument, String> {
    let normalized = normalize_material_document_reference(reference)?;
    let mut canonical = document.clone();
    canonicalize_material_document(&mut canonical)?;
    let bytes = encode_material_document(&canonical, format)?;
    let target = resolve_write_target(project_root, &normalized)?;
    raf_core::project_store::write_atomic(&target, &bytes)?;
    Ok(canonical)
}

/// Atomically create a new material document, rejecting an existing file.
pub fn create_material_document(
    project_root: &Path,
    reference: &str,
    document: &MaterialDocument,
) -> Result<MaterialDocument, String> {
    let normalized = normalize_material_document_reference(reference)?;
    let target = resolve_write_target(project_root, &normalized)?;
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err(format!(
            "Material document '{normalized}' already exists; open and save it explicitly."
        ));
    }
    save_material_document_as(
        project_root,
        &normalized,
        document,
        MaterialDocumentFormat::Ron,
    )
}

fn read_material_document(
    project_root: &Path,
    reference: &str,
) -> Result<MaterialDocumentRead, String> {
    let normalized = normalize_material_document_reference(reference)?;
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
    let relative = Path::new("assets").join(Path::new(&normalized));
    let candidate = raf_core::project_store::confined_path(&project, &relative).map_err(|_| {
        format!("Material document '{normalized}' resolves outside the project assets directory.")
    })?;
    let metadata = std::fs::metadata(&candidate)
        .map_err(|error| format!("Material document '{normalized}' was not found: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("Material document '{normalized}' is not a file."));
    }
    if metadata.len() > MAX_MATERIAL_DOCUMENT_BYTES {
        return Err(format!(
            "Material document '{normalized}' is {} bytes; the limit is {MAX_MATERIAL_DOCUMENT_BYTES}.",
            metadata.len()
        ));
    }

    let assets = assets
        .canonicalize()
        .map_err(|error| format!("Cannot resolve project assets: {error}"))?;
    let file = candidate
        .canonicalize()
        .map_err(|error| format!("Cannot resolve material document '{normalized}': {error}"))?;
    if !file.starts_with(&assets) {
        return Err(format!(
            "Material document '{normalized}' resolves outside the project assets directory."
        ));
    }

    let mut bytes = Vec::new();
    std::fs::File::open(&file)
        .map_err(|error| format!("Cannot open material document '{normalized}': {error}"))?
        .take(MAX_MATERIAL_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read material document '{normalized}': {error}"))?;
    if bytes.len() as u64 > MAX_MATERIAL_DOCUMENT_BYTES {
        return Err(format!(
            "Material document '{normalized}' exceeds the {MAX_MATERIAL_DOCUMENT_BYTES} byte limit."
        ));
    }
    let file_hash = format!("fnv1a64:{:016x}", fnv1a64(&bytes));
    Ok(MaterialDocumentRead {
        project,
        normalized,
        bytes,
        file_hash,
    })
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
    let relative = Path::new("assets").join(Path::new(normalized));
    raf_core::project_store::confined_path(&project, &relative).map_err(|_| {
        format!("Material document '{normalized}' resolves outside the project assets directory.")
    })
}

fn encode_material_document(
    document: &MaterialDocument,
    format: MaterialDocumentFormat,
) -> Result<Vec<u8>, String> {
    let bytes = match format {
        MaterialDocumentFormat::Ron => {
            ron::ser::to_string_pretty(document, ron::ser::PrettyConfig::default())
                .map_err(|error| format!("Cannot encode material document as RON: {error}"))?
                .into_bytes()
        }
        MaterialDocumentFormat::Json => serde_json::to_vec_pretty(document)
            .map_err(|error| format!("Cannot encode material document as JSON: {error}"))?,
    };
    if bytes.len() as u64 > MAX_MATERIAL_DOCUMENT_BYTES {
        return Err(format!(
            "Material document is {} bytes; the limit is {MAX_MATERIAL_DOCUMENT_BYTES}.",
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn decode_material_document(
    bytes: &[u8],
) -> Result<(MaterialDocument, MaterialDocumentFormat), String> {
    let format = MaterialDocumentFormat::detect(bytes).ok_or_else(|| {
        "Material documents must start with a RON '(' or a JSON '{' object.".to_string()
    })?;
    let mut document: MaterialDocument = match format {
        MaterialDocumentFormat::Ron => {
            let text = std::str::from_utf8(bytes)
                .map_err(|error| format!("Material document is not valid UTF-8: {error}"))?;
            ron::from_str(text)
                .map_err(|error| format!("Invalid RON material document: {error}"))?
        }
        MaterialDocumentFormat::Json => serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid JSON material document: {error}"))?,
    };
    if document.format_version != MATERIAL_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported material document version {}; this build reads version {MATERIAL_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    canonicalize_material_document(&mut document)?;
    Ok((document, format))
}

struct MaterialDocumentRead {
    project: PathBuf,
    normalized: String,
    bytes: Vec<u8>,
    file_hash: String,
}

/// Bounded cache for project material documents.
///
/// Entries are keyed by the canonical project root plus the normalized document
/// path, so one cache can safely serve several projects. The source byte hash
/// is stored with each entry: a changed file invalidates its entry
/// automatically, even when the filesystem timestamp did not change. The oldest
/// insertion is evicted once the configured capacity is reached.
#[derive(Debug, Clone)]
pub struct MaterialDocumentCache {
    capacity: usize,
    next_sequence: u64,
    entries: HashMap<(PathBuf, String), CachedMaterialDocument>,
}

#[derive(Debug, Clone)]
struct CachedMaterialDocument {
    file_hash: String,
    document: MaterialDocument,
    sequence: u64,
}

impl Default for MaterialDocumentCache {
    fn default() -> Self {
        Self::new(MATERIAL_DOCUMENT_CACHE_CAPACITY)
    }
}

impl MaterialDocumentCache {
    /// Create a cache with a bounded capacity.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.clamp(1, MAX_MATERIAL_DOCUMENT_CACHE_CAPACITY),
            next_sequence: 0,
            entries: HashMap::new(),
        }
    }

    /// Configured maximum number of documents.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of documents currently cached.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no document is cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drop every cached document.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Drop one document from the cache.
    pub fn invalidate(&mut self, project_root: &Path, reference: &str) {
        let Ok(project) = project_root.canonicalize() else {
            return;
        };
        if let Ok(normalized) = normalize_material_document_reference(reference) {
            self.entries.remove(&(project, normalized));
        }
    }

    /// Load one document, reusing the cached copy when the bytes are unchanged.
    pub fn load_material_document(
        &mut self,
        project_root: &Path,
        reference: &str,
    ) -> Result<MaterialDocument, String> {
        let read = read_material_document(project_root, reference)?;
        let key = (read.project.clone(), read.normalized.clone());
        if let Some(entry) = self.entries.get(&key) {
            if entry.file_hash == read.file_hash {
                return Ok(entry.document.clone());
            }
        }
        let (document, _) = decode_material_document(&read.bytes)?;
        self.insert(key, read.file_hash, document.clone());
        Ok(document)
    }

    fn insert(&mut self, key: (PathBuf, String), file_hash: String, document: MaterialDocument) {
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.sequence)
                .map(|(key, _)| key.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1);
        self.entries.insert(
            key,
            CachedMaterialDocument {
                file_hash,
                document,
                sequence,
            },
        );
    }
}

/// Where a resolved material payload came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialResolutionSource {
    /// No document path; the inline asset is authoritative.
    Inline,
    /// The `.rafmat` document loaded successfully and is authoritative.
    Document,
    /// The document path was broken; the inline snapshot is a fallback.
    InlineFallback,
}

/// Result of resolving one scene material reference.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedMaterial {
    /// Payload the renderer or editor should use.
    pub asset: MaterialAsset,
    /// Which precedence branch produced [`Self::asset`].
    pub source: MaterialResolutionSource,
    /// Normalized document path when the reference declared one.
    pub document: Option<String>,
    /// Explicit explanation whenever a document path could not be used, or
    /// when the inline asset itself is invalid.
    pub diagnostic: Option<String>,
}

impl ResolvedMaterial {
    /// True when the document was loaded successfully.
    pub fn is_document(&self) -> bool {
        self.source == MaterialResolutionSource::Document
    }

    /// True when the caller must surface a broken path or invalid payload.
    pub fn has_diagnostic(&self) -> bool {
        self.diagnostic.is_some()
    }
}

/// Resolve one scene material reference from the active project.
///
/// See the module documentation for the documented precedence. This function
/// never fails: a broken path returns the inline snapshot with
/// [`MaterialResolutionSource::InlineFallback`] and a diagnostic.
pub fn resolve_material_ref(project_root: &Path, reference: &MaterialRef) -> ResolvedMaterial {
    let mut cache = MaterialDocumentCache::new(1);
    resolve_material_ref_with_cache(project_root, reference, &mut cache)
}

/// Cached variant of [`resolve_material_ref`].
pub fn resolve_material_ref_with_cache(
    project_root: &Path,
    reference: &MaterialRef,
    cache: &mut MaterialDocumentCache,
) -> ResolvedMaterial {
    let Some(path) = reference.path.as_deref() else {
        return inline_material_resolution(reference, MaterialResolutionSource::Inline, None, None);
    };

    let normalized = match normalize_material_document_reference(path) {
        Ok(normalized) => normalized,
        Err(error) => {
            return inline_material_resolution(
                reference,
                MaterialResolutionSource::InlineFallback,
                None,
                Some(format!(
                    "Material document path '{path}' is invalid ({error}); using the inline MaterialAsset snapshot."
                )),
            )
        }
    };

    match cache.load_material_document(project_root, &normalized) {
        Ok(document) => ResolvedMaterial {
            asset: document.asset,
            source: MaterialResolutionSource::Document,
            document: Some(normalized),
            diagnostic: None,
        },
        Err(error) => inline_material_resolution(
            reference,
            MaterialResolutionSource::InlineFallback,
            Some(normalized.clone()),
            Some(format!(
                "Material document '{normalized}' could not be loaded ({error}); using the inline MaterialAsset snapshot."
            )),
        ),
    }
}

/// Load a referenced document and write the loaded asset back into the ref.
///
/// The inline snapshot is left untouched when the path is absent or broken, so
/// importers may keep GLB snapshots until the shared document exists.
pub fn upgrade_material_ref(project_root: &Path, reference: &mut MaterialRef) -> ResolvedMaterial {
    let mut cache = MaterialDocumentCache::new(1);
    upgrade_material_ref_with_cache(project_root, reference, &mut cache)
}

/// Cached variant of [`upgrade_material_ref`].
pub fn upgrade_material_ref_with_cache(
    project_root: &Path,
    reference: &mut MaterialRef,
    cache: &mut MaterialDocumentCache,
) -> ResolvedMaterial {
    let resolution = resolve_material_ref_with_cache(project_root, reference, cache);
    if resolution.source == MaterialResolutionSource::Document {
        reference.asset = resolution.asset.clone();
    }
    resolution
}

/// Summary of upgrading every document-backed material in a scene.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaterialSceneResolution {
    /// References upgraded from a loaded document.
    pub upgraded: usize,
    /// References whose broken path kept the inline snapshot.
    pub fallbacks: usize,
    /// Human-readable diagnostics, including the node name.
    pub diagnostics: Vec<String>,
}

/// Upgrade every document-backed material in `scene` in place.
///
/// References without a path are left untouched. Broken paths keep their
/// inline snapshot and add a diagnostic instead of failing the whole scene.
pub fn resolve_scene_materials(
    project_root: &Path,
    scene: &mut SceneGraph,
) -> MaterialSceneResolution {
    let mut cache = MaterialDocumentCache::default();
    resolve_scene_materials_with_cache(project_root, scene, &mut cache)
}

/// Cached variant of [`resolve_scene_materials`].
pub fn resolve_scene_materials_with_cache(
    project_root: &Path,
    scene: &mut SceneGraph,
    cache: &mut MaterialDocumentCache,
) -> MaterialSceneResolution {
    let ids: Vec<_> = scene
        .iter()
        .filter(|(_, node)| {
            node.material
                .as_ref()
                .is_some_and(|material| material.path.is_some())
                || node.editable_mesh.as_ref().is_some_and(|m|m.material_slots.iter().any(|r|r.path.is_some()))
        })
        .map(|(id, _)| id)
        .collect();
    // Share successful reads only within this snapshot. Separate loads must
    // still see disk changes and broken paths keep their own inline fallback.
    let mut documents = HashMap::<String, MaterialAsset>::new();
    let mut report = MaterialSceneResolution::default();
    for id in ids {
        let Some(node) = scene.get_mut(id) else {
            continue;
        };
        let node_name = node.name.clone();
        let mut changed_slots=false;
        let slots=node.editable_mesh.as_mut().map(|m|m.material_slots.iter_mut()).into_iter().flatten();
        for reference in node.material.iter_mut().chain(slots) {
        let Some(path) = reference.path.as_deref() else { continue };
        if let Some(asset) = documents.get(path) {
            if reference.asset != *asset {
                reference.asset = asset.clone();
                changed_slots = true;
            }
            report.upgraded += 1;
            continue;
        }
        let resolution = resolve_material_ref_with_cache(project_root, reference, cache);
        if resolution.is_document() {
            if documents.len() < MAX_MATERIAL_DOCUMENT_CACHE_CAPACITY {
                documents.insert(path.to_owned(), resolution.asset.clone());
            }
            if reference.asset != resolution.asset {
                reference.asset = resolution.asset.clone();
                changed_slots = true;
            }
        }
        match resolution.source {
            MaterialResolutionSource::Document => report.upgraded += 1,
            MaterialResolutionSource::InlineFallback => {
                report.fallbacks += 1;
                if let Some(diagnostic) = resolution.diagnostic {
                    report
                        .diagnostics
                        .push(format!("{node_name}: {diagnostic}"));
                }
            }
            MaterialResolutionSource::Inline => {}
        }
        }
        if changed_slots {if let Some(mesh)=&mut node.editable_mesh {mesh.touch();}}
    }
    report
}

fn inline_material_resolution(
    reference: &MaterialRef,
    source: MaterialResolutionSource,
    document: Option<String>,
    path_diagnostic: Option<String>,
) -> ResolvedMaterial {
    let mut diagnostics = Vec::new();
    if let Some(diagnostic) = path_diagnostic {
        diagnostics.push(diagnostic);
    }
    if let Err(error) = reference.asset.validate() {
        diagnostics.push(format!(
            "Inline MaterialAsset is invalid ({error}); fix the scene material."
        ));
    }
    ResolvedMaterial {
        asset: reference.asset.clone(),
        source,
        document,
        diagnostic: (!diagnostics.is_empty()).then(|| diagnostics.join(" ")),
    }
}

/// Supported image formats for material texture slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaterialImageFormat {
    Png,
    Jpeg,
    Webp,
    Bmp,
    Tga,
}

impl MaterialImageFormat {
    /// Lowercase label used by command payloads.
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
            Self::Bmp => "bmp",
            Self::Tga => "tga",
        }
    }

    fn from_image_format(format: image::ImageFormat) -> Option<Self> {
        match format {
            image::ImageFormat::Png => Some(Self::Png),
            image::ImageFormat::Jpeg => Some(Self::Jpeg),
            image::ImageFormat::WebP => Some(Self::Webp),
            image::ImageFormat::Bmp => Some(Self::Bmp),
            image::ImageFormat::Tga => Some(Self::Tga),
            _ => None,
        }
    }
}

/// One project image available to a material texture slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialImageAsset {
    /// Project-relative path below `assets/`, using `/` separators.
    pub path: String,
    /// Detected image format, not merely the file extension.
    pub format: MaterialImageFormat,
    /// Source width in pixels.
    pub width: u32,
    /// Source height in pixels.
    pub height: u32,
    /// Source file size in bytes.
    pub bytes: u64,
}

/// Material texture slot addressed by a picker or command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialTextureSlot {
    BaseColor,
    MetallicRoughness,
    Normal,
    Emissive,
    Occlusion,
}

impl MaterialTextureSlot {
    /// Every slot in documented order.
    pub const ALL: [Self; 5] = [
        Self::BaseColor,
        Self::MetallicRoughness,
        Self::Normal,
        Self::Emissive,
        Self::Occlusion,
    ];

    /// Stable lower_snake_case label.
    pub fn label(self) -> &'static str {
        match self {
            Self::BaseColor => "base_color",
            Self::MetallicRoughness => "metallic_roughness",
            Self::Normal => "normal",
            Self::Emissive => "emissive",
            Self::Occlusion => "occlusion",
        }
    }

    /// Current reference in a material, if any.
    pub fn reference(self, asset: &MaterialAsset) -> Option<&str> {
        match self {
            Self::BaseColor => asset.base_color_texture.as_deref(),
            Self::MetallicRoughness => asset.metallic_roughness_texture.as_deref(),
            Self::Normal => asset.normal_texture.as_deref(),
            Self::Emissive => asset.emissive_texture.as_deref(),
            Self::Occlusion => asset.occlusion_texture.as_deref(),
        }
    }

    /// Mutable slot reference for a validated assignment.
    pub fn reference_mut(self, asset: &mut MaterialAsset) -> &mut Option<String> {
        match self {
            Self::BaseColor => &mut asset.base_color_texture,
            Self::MetallicRoughness => &mut asset.metallic_roughness_texture,
            Self::Normal => &mut asset.normal_texture,
            Self::Emissive => &mut asset.emissive_texture,
            Self::Occlusion => &mut asset.occlusion_texture,
        }
    }

    /// Assign a reference without validation. Callers should use
    /// [`validate_material_texture_for_slot`] first.
    pub fn set_reference(self, asset: &mut MaterialAsset, reference: Option<String>) {
        *self.reference_mut(asset) = reference;
    }
}

/// List every decodable image in the project assets tree.
///
/// The walk is bounded by [`MAX_MATERIAL_IMAGE_CATALOG_ENTRIES`] and
/// [`MAX_MATERIAL_IMAGE_SCAN_DEPTH`], skips symlinks and files that the
/// bounded texture ingress would reject, and returns paths sorted for stable
/// picker rows. A project without an assets directory yields an empty list.
pub fn list_material_image_assets(project_root: &Path) -> Result<Vec<MaterialImageAsset>, String> {
    let Ok(assets) = project_root.join("assets").canonicalize() else {
        return Ok(Vec::new());
    };
    if !assets.is_dir() {
        return Ok(Vec::new());
    }

    let mut assets_out = Vec::new();
    let mut stack = vec![(assets.clone(), 0usize)];
    while let Some((directory, depth)) = stack.pop() {
        if assets_out.len() >= MAX_MATERIAL_IMAGE_CATALOG_ENTRIES {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            if assets_out.len() >= MAX_MATERIAL_IMAGE_CATALOG_ENTRIES {
                break;
            }
            let path = entry.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                if depth < MAX_MATERIAL_IMAGE_SCAN_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let Ok(relative) = path.strip_prefix(&assets) else {
                continue;
            };
            let relative = relative_reference(relative);
            if !is_supported_material_image_path(&relative) {
                continue;
            }
            if let Ok(asset) = describe_material_image(&assets, &relative) {
                assets_out.push(asset);
            }
        }
    }
    assets_out.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(assets_out)
}

/// Validate a chosen texture path for one material slot.
///
/// The reference must normalize to a supported project image, exist below the
/// assets root and pass the same size and dimension limits as texture ingress.
/// Embedded GLB markers are rejected because pickers select project files.
pub fn validate_material_texture_for_slot(
    project_root: &Path,
    slot: MaterialTextureSlot,
    reference: &str,
) -> Result<MaterialImageAsset, String> {
    let normalized = normalize_material_texture_reference(reference)
        .map_err(|error| format!("{} texture: {error}", slot.label()))?;
    if normalized.starts_with("embedded:") {
        return Err(format!(
            "{} texture '{reference}' is an embedded GLB marker; export it into the project assets folder and choose a project-relative image instead.",
            slot.label()
        ));
    }
    let assets = project_root.join("assets");
    if !assets.is_dir() {
        return Err(format!(
            "Project assets directory '{}' does not exist.",
            assets.display()
        ));
    }
    let assets = assets
        .canonicalize()
        .map_err(|error| format!("Cannot resolve project assets: {error}"))?;
    describe_material_image(&assets, &normalized)
        .map_err(|error| format!("{} texture '{reference}': {error}", slot.label()))
}

fn describe_material_image(assets: &Path, relative: &str) -> Result<MaterialImageAsset, String> {
    let relative_path = Path::new(relative);
    if !relative_path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err("image path must be project-relative.".to_string());
    }
    let candidate = assets.join(relative_path);
    let initial =
        std::fs::symlink_metadata(&candidate).map_err(|error| format!("was not found: {error}"))?;
    if initial.file_type().is_symlink() || !initial.is_file() {
        return Err("is not a regular project file.".to_string());
    }
    let canonical = candidate
        .canonicalize()
        .map_err(|error| format!("cannot be resolved: {error}"))?;
    if !canonical.starts_with(assets) {
        return Err("resolves outside the project assets directory.".to_string());
    }
    let metadata =
        std::fs::metadata(&canonical).map_err(|error| format!("cannot be inspected: {error}"))?;
    if !metadata.is_file() {
        return Err("is not a regular project file.".to_string());
    }
    if metadata.len() > crate::ingress::DEFAULT_MAX_FILE_BYTES {
        return Err(format!(
            "file is {} bytes; the limit is {}.",
            metadata.len(),
            crate::ingress::DEFAULT_MAX_FILE_BYTES
        ));
    }

    let reader = image::ImageReader::open(&canonical)
        .map_err(|error| format!("cannot be opened: {error}"))?
        .with_guessed_format()
        .map_err(|error| format!("cannot be inspected: {error}"))?;
    let format = reader
        .format()
        .and_then(MaterialImageFormat::from_image_format)
        .ok_or_else(|| "format is not supported by the texture decoder.".to_string())?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| format!("dimensions cannot be read: {error}"))?;
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if width == 0 || height == 0 || pixels > crate::ingress::DEFAULT_MAX_PIXELS {
        return Err(format!(
            "dimensions {width}x{height} exceed the texture decode budget."
        ));
    }

    Ok(MaterialImageAsset {
        path: relative.to_string(),
        format,
        width,
        height,
        bytes: metadata.len(),
    })
}

fn relative_reference(relative: &Path) -> String {
    relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests;
