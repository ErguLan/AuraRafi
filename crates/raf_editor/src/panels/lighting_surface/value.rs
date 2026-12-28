use super::*;

pub fn color_popover_surface(
    palette: StudioUiPalette,
    env: &EnvironmentSettings,
    path: &str,
    recent: &[[u8; 3]],
    eyedropper: Option<&str>,
) -> Option<UiSurface> {
    let value = env.get_property(path).ok()?;
    let color = value_rgb(&value);
    let label_key = raf_core::environment::environment_field(path).ok()?.label;
    let spec = UiColorFieldSpec::new(format!("lighting.field.{path}"), label_key, path, color)
        .with_open(true)
        .with_recent(recent.to_vec())
        .with_eyedropper_active(eyedropper == Some(path));
    let mut surface = UiSurface::new(
        "editor.lighting.color-popover",
        palette,
        raf_ui::color_popover(palette, &spec),
    );
    surface.style_sheet = instrument_styles(palette);
    Some(surface)
}

pub fn display_value(env: &EnvironmentSettings, path: &str) -> String {
    let Ok(value) = env.get_property(path) else {
        return String::new();
    };
    match raf_core::environment::environment_field(path).unwrap().kind {
        Kind::Color => {
            let v = value.as_array().unwrap();
            format!(
                "#{:02X}{:02X}{:02X}",
                v[0].as_u64().unwrap(),
                v[1].as_u64().unwrap(),
                v[2].as_u64().unwrap()
            )
        }
        Kind::Number {
            display_scale,
            step,
            ..
        } => {
            let decimals = step_decimals(step);
            let mut text = format!(
                "{:.*}",
                decimals,
                value.as_f64().unwrap() * display_scale as f64
            );
            if text.contains('.') {
                while text.ends_with('0') {
                    text.pop();
                }
                if text.ends_with('.') {
                    text.pop();
                }
            }
            text
        }
        _ => value.to_string(),
    }
}

pub fn parse_value(path: &str, text: &str) -> Result<serde_json::Value, String> {
    parse_value_with_mode(path, text, false)
}

/// Live edits clamp to the authored range instead of rejecting a number the
/// user is still tuning. Enter/commit keeps strict validation.
pub fn parse_value_clamped(path: &str, text: &str) -> Result<serde_json::Value, String> {
    parse_value_with_mode(path, text, true)
}

pub(super) fn parse_value_with_mode(
    path: &str,
    text: &str,
    clamp: bool,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let kind = raf_core::environment::environment_field(path)?.kind;
    match kind {
        Kind::Color => {
            let s = text.trim().trim_start_matches('#');
            if (s.len() != 6 && s.len() != 8) || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("Expected #RRGGBB or #RRGGBBAA".into());
            }
            Ok(json!([
                u8::from_str_radix(&s[0..2], 16).unwrap(),
                u8::from_str_radix(&s[2..4], 16).unwrap(),
                u8::from_str_radix(&s[4..6], 16).unwrap()
            ]))
        }
        Kind::Number {
            min,
            max,
            display_scale,
            ..
        } => {
            let cleaned = text
                .trim()
                .trim_end_matches(|c: char| c.is_alphabetic() || c == '°' || c == '%')
                .trim()
                .replace(',', ".");
            let n = cleaned.parse::<f64>().map_err(|_| "Expected number")? / display_scale as f64;
            if !n.is_finite() {
                return Err("Expected finite number".into());
            }
            if clamp {
                Ok(json!((n as f32).clamp(min, max)))
            } else if n < min as f64 - 1e-5 || n > max as f64 + 1e-5 {
                Err("Number outside range".into())
            } else {
                Ok(json!((n as f32).clamp(min, max)))
            }
        }
        _ => Err("Use the choice or checkbox control".into()),
    }
}
