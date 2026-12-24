//! Project-relative `.rafmind` profile and `.rafaction` action documents.
//!
//! References are stored relative to `<project>/assets` without the `assets/`
//! prefix, matching material and billboard documents. Both RON (the authored
//! default) and JSON objects are supported, bounded to 512 KiB, and resolved
//! through [`asset_paths::resolve_confined`] so references cannot escape the
//! project assets directory.

use std::fs::File;
use std::io::Read;
use std::path::{Component, Path};

use serde::de::DeserializeOwned;

use crate::asset_paths;
use crate::material_document::MaterialDocumentFormat;

pub use raf_core::mind::{
    AppraisalRule, EmotionChannelProfile, MindAction, MindActionsDocument, MindDocumentMetadata,
    MindProfile, MindProfileDocument, MindStep, MindStepKind, MAX_MIND_REFERENCE_BYTES,
    MIND_FORMAT_VERSION,
};

/// Extension shared by RafMind profile documents.
pub const MIND_PROFILE_EXTENSION: &str = "rafmind";
/// Extension shared by RafMind action libraries.
pub const MIND_ACTIONS_EXTENSION: &str = "rafaction";
/// Hard cap for one `.rafmind` or `.rafaction` document.
pub const MAX_MIND_DOCUMENT_BYTES: u64 = 512 * 1024;
/// Cap for one metadata string stored on a profile document.
pub const MAX_MIND_DOCUMENT_METADATA_BYTES: usize = 2048;
/// Cap for one bounded list scan.
pub const MAX_MIND_LIST_ENTRIES: usize = 4096;
/// Maximum directory depth walked by a list helper.
pub const MAX_MIND_LIST_DEPTH: usize = 16;

/// True when a reference names a `.rafmind` document.
pub fn is_mind_profile_reference(reference: &str) -> bool {
    has_extension(reference, MIND_PROFILE_EXTENSION)
}

/// True when a reference names a `.rafaction` document.
pub fn is_mind_actions_reference(reference: &str) -> bool {
    has_extension(reference, MIND_ACTIONS_EXTENSION)
}

fn has_extension(reference: &str, extension: &str) -> bool {
    Path::new(reference.trim())
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

/// Normalize a RafMind profile or action reference relative to project assets.
///
/// A single optional `assets/` or `./` prefix is removed. Absolute paths, URI
/// schemes, `..` traversal, control characters, empty components, references
/// longer than [`MAX_MIND_REFERENCE_BYTES`], and a second `assets/` prefix are
/// rejected.
pub fn normalize_mind_reference(reference: &str) -> Result<String, String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Err("Mind asset reference must not be empty.".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Mind asset reference contains control characters.".to_string());
    }
    let normalized = asset_paths::normalize_reference(trimmed)?;
    if normalized
        .split('/')
        .next()
        .is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        return Err(format!(
            "Mind asset reference '{reference}' resolves to assets/assets/...; remove the extra assets/ prefix."
        ));
    }
    if normalized.len() > MAX_MIND_REFERENCE_BYTES {
        return Err(format!(
            "Mind asset reference exceeds {MAX_MIND_REFERENCE_BYTES} bytes."
        ));
    }
    Ok(normalized)
}

/// Normalize a `.rafmind` profile reference relative to project assets.
pub fn normalize_profile_reference(reference: &str) -> Result<String, String> {
    normalize_with_extension(reference, MIND_PROFILE_EXTENSION, "Mind profiles")
}

/// Normalize a `.rafaction` action library reference relative to project assets.
pub fn normalize_actions_reference(reference: &str) -> Result<String, String> {
    normalize_with_extension(reference, MIND_ACTIONS_EXTENSION, "Mind action libraries")
}

fn normalize_with_extension(
    reference: &str,
    extension: &str,
    label: &str,
) -> Result<String, String> {
    let normalized = normalize_mind_reference(reference)?;
    if !has_extension(&normalized, extension) {
        return Err(format!("{label} must use the .{extension} extension."));
    }
    Ok(normalized)
}

/// Load and validate one `.rafmind` profile from the project assets tree.
///
/// Returns the normalized reference and the validated profile. Action
/// references inside the profile are normalized relative to `assets/`.
pub fn load_profile(project_root: &Path, reference: &str) -> Result<(String, MindProfile), String> {
    let normalized = normalize_profile_reference(reference)?;
    let bytes = read_bounded(project_root, &normalized, "Mind profile")?;
    let mut document: MindProfileDocument = decode_document(&bytes, "mind profile document")
        .map_err(|error| format!("Invalid mind profile '{normalized}': {error}"))?;
    if document.format_version != MIND_FORMAT_VERSION {
        return Err(format!(
            "Unsupported mind profile format version {}; expected {MIND_FORMAT_VERSION}.",
            document.format_version
        ));
    }
    validate_metadata(&document.metadata, &normalized)?;
    for action_reference in &mut document.asset.actions {
        *action_reference = normalize_mind_reference(action_reference).map_err(|error| {
            format!("Invalid mind profile '{normalized}' action reference: {error}")
        })?;
    }
    document
        .asset
        .validate()
        .map_err(|error| format!("Invalid mind profile '{normalized}': {error}"))?;
    Ok((normalized, document.asset))
}

/// Load and validate one `.rafaction` action library from project assets.
pub fn load_actions(
    project_root: &Path,
    reference: &str,
) -> Result<(String, Vec<MindAction>), String> {
    let normalized = normalize_actions_reference(reference)?;
    let bytes = read_bounded(project_root, &normalized, "Mind action library")?;
    let document: MindActionsDocument = decode_document(&bytes, "mind action document")
        .map_err(|error| format!("Invalid mind action library '{normalized}': {error}"))?;
    if document.format_version != MIND_FORMAT_VERSION {
        return Err(format!(
            "Unsupported mind action format version {}; expected {MIND_FORMAT_VERSION}.",
            document.format_version
        ));
    }
    document
        .validate()
        .map_err(|error| format!("Invalid mind action library '{normalized}': {error}"))?;
    Ok((normalized, document.actions))
}

/// List all normalized `.rafmind` references under `<project>/assets`, sorted.
pub fn list_mind_profiles(project_root: &Path) -> Result<Vec<String>, String> {
    list_mind_documents(project_root, MIND_PROFILE_EXTENSION)
}

/// List all normalized `.rafaction` references under `<project>/assets`, sorted.
pub fn list_mind_actions(project_root: &Path) -> Result<Vec<String>, String> {
    list_mind_documents(project_root, MIND_ACTIONS_EXTENSION)
}

fn validate_metadata(metadata: &MindDocumentMetadata, normalized: &str) -> Result<(), String> {
    metadata
        .validate()
        .map_err(|error| format!("Invalid mind profile '{normalized}': {error}"))?;
    for (label, value) in [
        ("generator", &metadata.generator),
        ("notes", &metadata.notes),
    ] {
        if value.len() > MAX_MIND_DOCUMENT_METADATA_BYTES {
            return Err(format!(
                "Mind profile '{normalized}' metadata {label} exceeds {MAX_MIND_DOCUMENT_METADATA_BYTES} bytes."
            ));
        }
    }
    Ok(())
}

fn decode_document<T: DeserializeOwned>(bytes: &[u8], label: &str) -> Result<T, String> {
    let format = MaterialDocumentFormat::detect(bytes)
        .ok_or_else(|| format!("{label} must start with a RON '(' or a JSON '{{' object."))?;
    match format {
        MaterialDocumentFormat::Ron => {
            let text = std::str::from_utf8(bytes)
                .map_err(|error| format!("{label} is not valid UTF-8: {error}"))?;
            ron::from_str(text).map_err(|error| format!("Invalid RON {label}: {error}"))
        }
        MaterialDocumentFormat::Json => {
            serde_json::from_slice(bytes).map_err(|error| format!("Invalid JSON {label}: {error}"))
        }
    }
}

fn read_bounded(project_root: &Path, normalized: &str, label: &str) -> Result<Vec<u8>, String> {
    let project = project_root.canonicalize().map_err(|error| {
        format!(
            "Cannot resolve project root '{}': {error}",
            project_root.display()
        )
    })?;
    let assets_path = project.join("assets");
    if !assets_path.is_dir() {
        return Err(format!(
            "Project assets directory '{}' does not exist.",
            assets_path.display()
        ));
    }
    let assets = assets_path
        .canonicalize()
        .map_err(|error| format!("Cannot resolve project assets directory: {error}"))?;
    if !assets.starts_with(&project) || assets == project {
        return Err("Project assets directory resolves outside the project.".to_string());
    }
    let candidate = asset_paths::resolve_confined(&assets, normalized)
        .map_err(|error| format!("Cannot resolve {label} '{normalized}': {error}"))?;
    let metadata = std::fs::metadata(&candidate)
        .map_err(|error| format!("{label} '{normalized}' was not found: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{label} '{normalized}' is not a file."));
    }
    if metadata.len() > MAX_MIND_DOCUMENT_BYTES {
        return Err(format!(
            "{label} '{normalized}' is {} bytes; the limit is {MAX_MIND_DOCUMENT_BYTES}.",
            metadata.len()
        ));
    }
    let file = candidate
        .canonicalize()
        .map_err(|error| format!("Cannot resolve {label} '{normalized}': {error}"))?;
    if !file.starts_with(&assets) {
        return Err(format!(
            "{label} '{normalized}' resolves outside the project assets directory."
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(&file)
        .map_err(|error| format!("Cannot open {label} '{normalized}': {error}"))?
        .take(MAX_MIND_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read {label} '{normalized}': {error}"))?;
    if bytes.len() as u64 > MAX_MIND_DOCUMENT_BYTES {
        return Err(format!(
            "{label} '{normalized}' exceeds the {MAX_MIND_DOCUMENT_BYTES} byte limit."
        ));
    }
    Ok(bytes)
}

fn list_mind_documents(project_root: &Path, extension: &str) -> Result<Vec<String>, String> {
    let project = project_root.canonicalize().map_err(|error| {
        format!(
            "Cannot resolve project root '{}': {error}",
            project_root.display()
        )
    })?;
    let assets_path = project.join("assets");
    if !assets_path.is_dir() {
        return Err(format!(
            "Project assets directory '{}' does not exist.",
            assets_path.display()
        ));
    }
    let assets = assets_path
        .canonicalize()
        .map_err(|error| format!("Cannot resolve project assets directory: {error}"))?;
    if !assets.starts_with(&project) || assets == project {
        return Err("Project assets directory resolves outside the project.".to_string());
    }
    let mut pending = vec![(assets.clone(), 0usize)];
    let mut found = Vec::new();
    let mut inspected = 0usize;
    'walk: while let Some((directory, depth)) = pending.pop() {
        if depth > MAX_MIND_LIST_DEPTH {
            continue;
        }
        let entries = std::fs::read_dir(&directory).map_err(|error| {
            format!(
                "Cannot read asset directory '{}': {error}",
                directory.display()
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!(
                    "Cannot read asset entry in '{}': {error}",
                    directory.display()
                )
            })?;
            inspected = inspected.saturating_add(1);
            if inspected > MAX_MIND_LIST_ENTRIES {
                break 'walk;
            }
            let file_type = entry.file_type().map_err(|error| {
                format!(
                    "Cannot inspect asset entry '{}': {error}",
                    entry.path().display()
                )
            })?;
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                pending.push((path, depth + 1));
                continue;
            }
            let path_text = path.to_string_lossy();
            if !file_type.is_file() || !has_extension(&path_text, extension) {
                continue;
            }
            let relative = match path.strip_prefix(&assets) {
                Ok(relative) => relative,
                Err(_) => continue,
            };
            let mut parts = Vec::new();
            let mut valid = true;
            for component in relative.components() {
                match component {
                    Component::Normal(part) => match part.to_str() {
                        Some(value) => parts.push(value.to_string()),
                        None => {
                            valid = false;
                            break;
                        }
                    },
                    _ => {
                        valid = false;
                        break;
                    }
                }
            }
            if valid && !parts.is_empty() {
                found.push(parts.join("/"));
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_assets() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("rafmind-asset-{}", uuid::Uuid::new_v4()));
        let directory = root.join("assets/foundations/mind");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("citizen.rafmind"),
            r#"(
    format_version: 1,
    asset: (
        name: "Citizen",
        focus_tag: "player",
        vision_distance: 12.0,
        vision_fov_degrees: 90.0,
        scan_hz: 2.0,
        hearing_radius: 8.0,
        social_radius: 4.0,
        social_susceptibility: 0.5,
        move_speed: 2.0,
        turn_speed_degrees: 180.0,
        emotions: [
            (name: "curiosity", baseline: 0.3, min: 0.0, max: 1.0, decay_per_second: 0.1)
        ],
        appraisal: [
            (stimulus: "visual", channel: "curiosity", gain: 0.2, decay_seconds: 2.0)
        ],
        actions: ["assets/foundations/mind/basic.rafaction"]
    )
)"#,
        )
        .unwrap();
        std::fs::write(
            directory.join("basic.rafaction"),
            r#"(
    format_version: 1,
    actions: [
        (
            name: "observe",
            base_utility: 0.3,
            cooldown_seconds: 1.0,
            weights: {"curiosity": 0.5},
            min_utility: 0.0,
            steps: [
                (kind: face_focus),
                (kind: wait(seconds: 0.5)),
                (kind: emit_event(name: "mind.observe", payload: "done"))
            ],
            interruptible: true
        )
    ]
)"#,
        )
        .unwrap();
        root
    }

    #[test]
    fn loads_ron_profile_and_actions_with_confined_normalized_references() {
        let root = write_assets();
        let (reference, profile) =
            load_profile(&root, "assets/foundations/mind/citizen.rafmind").unwrap();
        assert_eq!(reference, "foundations/mind/citizen.rafmind");
        assert_eq!(profile.name, "Citizen");
        assert_eq!(
            profile.actions,
            vec!["foundations/mind/basic.rafaction".to_string()]
        );
        let (actions_reference, actions) =
            load_actions(&root, "foundations/mind/basic.rafaction").unwrap();
        assert_eq!(actions_reference, "foundations/mind/basic.rafaction");
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].name, "observe");
        assert_eq!(actions[0].steps.len(), 3);
        assert_eq!(
            list_mind_profiles(&root).unwrap(),
            vec!["foundations/mind/citizen.rafmind".to_string()]
        );
        assert_eq!(
            list_mind_actions(&root).unwrap(),
            vec!["foundations/mind/basic.rafaction".to_string()]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn supports_json_and_rejects_traversal_wrong_extension_and_bad_version() {
        let root = write_assets();
        let json_path = root.join("assets/foundations/mind/json.rafmind");
        let document = MindProfileDocument::new(MindProfile {
            name: "Json Citizen".to_string(),
            ..MindProfile::default()
        });
        std::fs::write(&json_path, serde_json::to_vec(&document).unwrap()).unwrap();
        let (_, profile) = load_profile(&root, "foundations/mind/json.rafmind").unwrap();
        assert_eq!(profile.name, "Json Citizen");

        assert!(load_profile(&root, "../escape.rafmind").is_err());
        assert!(load_profile(&root, "assets/assets/foundations/mind/citizen.rafmind").is_err());
        assert!(load_actions(&root, "foundations/mind/citizen.rafmind").is_err());
        assert!(load_profile(&root, "foundations/mind/citizen.rafaction").is_err());

        let bad = root.join("assets/foundations/mind/bad.rafmind");
        std::fs::write(&bad, r#"(format_version: 2, asset: (name: "Bad"))"#).unwrap();
        assert!(load_profile(&root, "foundations/mind/bad.rafmind").is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
