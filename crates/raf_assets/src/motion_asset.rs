//! Bounded loading of `.rafmotion` clip documents and `.rafbody` body profiles.
//!
//! References are project-relative below the assets root, normalized with the
//! shared [`crate::asset_paths`] rules, confined through
//! [`crate::asset_paths::resolve_confined`] and parsed from RON after a strict
//! 512 KiB read cap. Validation runs in `raf_core::motion` before any value is
//! returned to a caller.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use raf_core::motion::{
    BodyProfile, BodyProfileDocument, MotionClip, MotionClipDocument, BODY_DOCUMENT_VERSION,
    MOTION_DOCUMENT_VERSION,
};

use crate::asset_paths;

/// Extension for timeline/UI motion documents.
pub const MOTION_DOCUMENT_EXTENSION: &str = "rafmotion";
/// Extension for procedural body profile documents.
pub const BODY_DOCUMENT_EXTENSION: &str = "rafbody";
/// Hard cap for one motion or body document (512 KiB).
pub const MAX_MOTION_DOCUMENT_BYTES: u64 = 512 * 1024;
/// Hard cap for one body document (512 KiB).
pub const MAX_BODY_DOCUMENT_BYTES: u64 = MAX_MOTION_DOCUMENT_BYTES;
/// Maximum bytes for a normalized project-relative reference.
pub const MAX_MOTION_REFERENCE_BYTES: usize = 512;

/// True when the reference ends with `.rafmotion`.
pub fn is_motion_reference(reference: &str) -> bool {
    has_extension(reference, MOTION_DOCUMENT_EXTENSION)
}

/// True when the reference ends with `.rafbody`.
pub fn is_body_reference(reference: &str) -> bool {
    has_extension(reference, BODY_DOCUMENT_EXTENSION)
}

/// Normalize a `.rafmotion` reference relative to the project assets root.
pub fn normalize_motion_reference(reference: &str) -> Result<String, String> {
    normalize_reference(reference, MOTION_DOCUMENT_EXTENSION, "Motion document")
}

/// Normalize a `.rafbody` reference relative to the project assets root.
pub fn normalize_body_reference(reference: &str) -> Result<String, String> {
    normalize_reference(reference, BODY_DOCUMENT_EXTENSION, "Body profile")
}

/// Load and validate one `.rafmotion` document, returning the normalized
/// reference and its clip.
pub fn load_motion(project_root: &Path, reference: &str) -> Result<(String, MotionClip), String> {
    let normalized = normalize_motion_reference(reference)?;
    let bytes = read_confined(
        project_root,
        &normalized,
        "Motion document",
        MAX_MOTION_DOCUMENT_BYTES,
    )?;
    let document: MotionClipDocument = decode_ron(&bytes, &normalized, "motion")?;
    if document.format_version != MOTION_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported motion document version {} in '{normalized}'; this build reads version {MOTION_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    document
        .validate()
        .map_err(|error| format!("Invalid motion document '{normalized}': {error}"))?;
    Ok((normalized, document.clip))
}

/// Load and validate one `.rafbody` document, returning the normalized
/// reference and its body profile.
pub fn load_body(project_root: &Path, reference: &str) -> Result<(String, BodyProfile), String> {
    let normalized = normalize_body_reference(reference)?;
    let bytes = read_confined(
        project_root,
        &normalized,
        "Body profile",
        MAX_BODY_DOCUMENT_BYTES,
    )?;
    let document: BodyProfileDocument = decode_ron(&bytes, &normalized, "body profile")?;
    if document.format_version != BODY_DOCUMENT_VERSION {
        return Err(format!(
            "Unsupported body document version {} in '{normalized}'; this build reads version {BODY_DOCUMENT_VERSION}.",
            document.format_version
        ));
    }
    document
        .validate()
        .map_err(|error| format!("Invalid body profile '{normalized}': {error}"))?;
    Ok((normalized, document.body))
}

fn has_extension(reference: &str, extension: &str) -> bool {
    Path::new(reference.trim())
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn normalize_reference(reference: &str, extension: &str, label: &str) -> Result<String, String> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return Err(format!("{label} reference must not be empty."));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!(
            "{label} reference contains control characters."
        ));
    }
    if trimmed.len() > MAX_MOTION_REFERENCE_BYTES {
        return Err(format!(
            "{label} reference exceeds {MAX_MOTION_REFERENCE_BYTES} bytes."
        ));
    }
    let normalized = asset_paths::normalize_reference(trimmed)?;
    if normalized
        .split('/')
        .next()
        .is_some_and(|component| component.eq_ignore_ascii_case("assets"))
    {
        return Err(format!(
            "{label} reference '{reference}' resolves to assets/assets/...; remove the extra assets/ prefix."
        ));
    }
    let found = Path::new(&normalized)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if !found.eq_ignore_ascii_case(extension) {
        return Err(format!(
            "{label} references must use the .{extension} extension."
        ));
    }
    Ok(normalized)
}

fn read_confined(
    project_root: &Path,
    normalized: &str,
    label: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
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
    let resolved: PathBuf = asset_paths::resolve_confined(&assets, normalized)
        .map_err(|error| format!("Cannot resolve {label} '{normalized}': {error}"))?;
    let metadata = std::fs::metadata(&resolved)
        .map_err(|error| format!("{label} '{normalized}' was not found: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{label} '{normalized}' is not a file."));
    }
    if metadata.len() > limit {
        return Err(format!(
            "{label} '{normalized}' is {} bytes; the limit is {limit}.",
            metadata.len()
        ));
    }
    let mut bytes = Vec::new();
    File::open(&resolved)
        .map_err(|error| format!("Cannot open {label} '{normalized}': {error}"))?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read {label} '{normalized}': {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "{label} '{normalized}' exceeds the {limit} byte limit."
        ));
    }
    Ok(bytes)
}

fn decode_ron<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    normalized: &str,
    label: &str,
) -> Result<T, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("{label} '{normalized}' is not valid UTF-8: {error}"))?;
    ron::from_str(text).map_err(|error| format!("Invalid RON {label} '{normalized}': {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_normalized_and_confined() {
        assert_eq!(
            normalize_motion_reference("assets/foundations/motion/pulse.rafmotion").unwrap(),
            "foundations/motion/pulse.rafmotion"
        );
        assert_eq!(
            normalize_body_reference(".\\foundations\\motion\\stick.rafbody").unwrap(),
            "foundations/motion/stick.rafbody"
        );
        assert!(normalize_motion_reference("../escape.rafmotion").is_err());
        assert!(normalize_motion_reference("assets/assets/pulse.rafmotion").is_err());
        assert!(normalize_motion_reference("/absolute.rafmotion").is_err());
        assert!(normalize_body_reference("foundations/motion/stick.rafmotion").is_err());
    }

    #[test]
    fn loaders_validate_ron_and_enforce_the_byte_cap() {
        let root = std::env::temp_dir().join(format!("raf-motion-asset-{}", uuid::Uuid::new_v4()));
        let motion_dir = root.join("assets/foundations/motion");
        std::fs::create_dir_all(&motion_dir).unwrap();
        let motion_text = r#"(
            format_version: 1,
            clip: (
                name: "test",
                duration: 1.0,
                looping: false,
                tracks: [
                    (
                        target: Entity(uuid: "00000000-0000-0000-0000-000000000000"),
                        property: "position",
                        keys: [(time: 0.0, value: [0.0, 0.0, 0.0, 0.0]), (time: 1.0, value: [1.0, 0.0, 0.0, 0.0])],
                        easing: Linear,
                    ),
                ],
                events: [],
            ),
        )"#;
        std::fs::write(motion_dir.join("test.rafmotion"), motion_text).unwrap();
        let (normalized, clip) = load_motion(&root, "foundations/motion/test.rafmotion").unwrap();
        assert_eq!(normalized, "foundations/motion/test.rafmotion");
        assert_eq!(clip.name, "test");

        let body_text = r#"(
            format_version: 1,
            body: (
                name: "TestBody",
                chains: [
                    (
                        name: "Arm",
                        joints: ["Shoulder", "Elbow", "Hand"],
                        pole: [0.0, -0.2, 0.3],
                    ),
                ],
                look_chain: ["Head"],
                lean_chain: ["Spine"],
                sockets: [(name: "hand", node: "Hand")],
            ),
        )"#;
        std::fs::write(motion_dir.join("test.rafbody"), body_text).unwrap();
        let (body_ref, body) = load_body(&root, "foundations/motion/test.rafbody").unwrap();
        assert_eq!(body_ref, "foundations/motion/test.rafbody");
        assert_eq!(body.chains.len(), 1);

        let oversized = vec![b'('; (MAX_MOTION_DOCUMENT_BYTES + 1) as usize];
        std::fs::write(motion_dir.join("large.rafmotion"), oversized).unwrap();
        assert!(load_motion(&root, "foundations/motion/large.rafmotion").is_err());
        std::fs::remove_dir_all(&root).ok();
    }
}