//! Shared text and number validation for RafMind data.

pub(crate) const MAX_MIND_NAME_BYTES: usize = 128;
pub(crate) const MAX_MIND_REFERENCE_BYTES: usize = 512;

pub(crate) fn validate_label(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label} cannot be empty."));
    }
    if value.len() > MAX_MIND_NAME_BYTES {
        return Err(format!(
            "{label} exceeds the {MAX_MIND_NAME_BYTES} byte limit."
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{label} contains control characters."));
    }
    Ok(())
}

pub(crate) fn validate_finite(label: &str, value: f32) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{label} must be finite."));
    }
    Ok(())
}

pub(crate) fn validate_non_negative(label: &str, value: f32) -> Result<(), String> {
    validate_finite(label, value)?;
    if value < 0.0 {
        return Err(format!("{label} must be non-negative."));
    }
    Ok(())
}

pub(crate) fn validate_reference(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label} cannot be empty."));
    }
    if value.len() > MAX_MIND_REFERENCE_BYTES {
        return Err(format!(
            "{label} exceeds the {MAX_MIND_REFERENCE_BYTES} byte limit."
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{label} contains control characters."));
    }
    Ok(())
}
