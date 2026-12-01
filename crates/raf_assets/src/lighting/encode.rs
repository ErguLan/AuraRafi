//! RGBM8 radiance and PNG page encoding.
//!
//! RGBM stores an HDR colour in four bytes: three colour ratios plus a shared
//! multiplier. The multiplier is quantized upward so the decoded colour never
//! exceeds the encoded source by more than one RGB step.

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

use super::BakeError;

/// Encode linear RGB into RGBM8. Values at or below zero become transparent
/// black, which decodes to zero radiance.
pub fn encode_rgbm8(rgb: [f32; 3], range: f32) -> [u8; 4] {
    let range = if range.is_finite() && range > 0.0 {
        range
    } else {
        1.0
    };
    let mut maximum: f32 = 0.0;
    for value in rgb {
        if value.is_finite() {
            maximum = maximum.max(value.max(0.0));
        }
    }
    let maximum = maximum.min(range);
    if maximum <= 1.0e-6 {
        return [0, 0, 0, 0];
    }
    let multiplier = (maximum / range).clamp(0.0, 1.0);
    // Round the multiplier upward so the three ratios stay <= 1 after decode.
    let multiplier_byte = ((multiplier * 255.0).ceil() as i32).clamp(1, 255) as u8;
    let multiplier = f32::from(multiplier_byte) / 255.0;
    let divisor = range * multiplier;
    let mut encoded = [0u8; 4];
    for (slot, value) in encoded.iter_mut().zip(rgb) {
        let normalized = if value.is_finite() {
            (value.max(0.0) / divisor).clamp(0.0, 1.0)
        } else {
            0.0
        };
        *slot = (normalized * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    encoded[3] = multiplier_byte;
    encoded
}

/// Decode an RGBM8 texel back into linear RGB.
pub fn decode_rgbm8(bytes: [u8; 4], range: f32) -> [f32; 3] {
    let range = if range.is_finite() && range > 0.0 {
        range
    } else {
        1.0
    };
    let multiplier = f32::from(bytes[3]) / 255.0;
    if multiplier <= 0.0 {
        return [0.0; 3];
    }
    let scale = multiplier * range / 255.0;
    [
        f32::from(bytes[0]) * scale,
        f32::from(bytes[1]) * scale,
        f32::from(bytes[2]) * scale,
    ]
}

pub(crate) fn encode_png_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<Vec<u8>, BakeError> {
    let expected = checked_pixel_bytes(width, height, 4)?;
    if rgba.len() != expected {
        return Err(BakeError::encode(format!(
            "RGBA page has {} bytes but {width}x{height} requires {expected}.",
            rgba.len()
        )));
    }
    let mut output = Vec::new();
    PngEncoder::new(&mut output)
        .write_image(rgba, width, height, ExtendedColorType::Rgba8)
        .map_err(|error| BakeError::encode(format!("Cannot encode RGBA PNG: {error}")))?;
    Ok(output)
}

pub(crate) fn encode_png_gray(
    width: u32,
    height: u32,
    gray: &[u8],
) -> Result<Vec<u8>, BakeError> {
    let expected = checked_pixel_bytes(width, height, 1)?;
    if gray.len() != expected {
        return Err(BakeError::encode(format!(
            "Gray page has {} bytes but {width}x{height} requires {expected}.",
            gray.len()
        )));
    }
    let mut output = Vec::new();
    PngEncoder::new(&mut output)
        .write_image(gray, width, height, ExtendedColorType::L8)
        .map_err(|error| BakeError::encode(format!("Cannot encode gray PNG: {error}")))?;
    Ok(output)
}

fn checked_pixel_bytes(width: u32, height: u32, channels: u64) -> Result<usize, BakeError> {
    if width == 0 || height == 0 {
        return Err(BakeError::encode("PNG pages require non-zero dimensions."));
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|value| value.checked_mul(channels))
        .ok_or_else(|| BakeError::encode("PNG page byte count overflows usize."))?;
    usize::try_from(pixels)
        .map_err(|_| BakeError::encode("PNG page byte count does not fit this platform."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::BakeSettings;

    #[test]
    fn rgbm_roundtrip_stays_within_quantization_error() {
        let range = BakeSettings::default().rgbm_range;
        for color in [
            [0.0, 0.0, 0.0],
            [0.001, 0.0, 0.0],
            [0.25, 0.5, 1.0],
            [1.9, 0.3, 0.75],
            [2.0, 2.0, 2.0],
        ] {
            let encoded = encode_rgbm8(color, range);
            let decoded = decode_rgbm8(encoded, range);
            for channel in 0..3 {
                assert!(
                    (decoded[channel] - color[channel]).abs() <= 0.02,
                    "channel {channel} of {color:?} decoded as {decoded:?}"
                );
            }
        }
    }

    #[test]
    fn rgbm_zero_and_negative_radiance_is_black() {
        assert_eq!(encode_rgbm8([0.0, -1.0, 0.0], 2.0), [0, 0, 0, 0]);
        assert_eq!(decode_rgbm8([0, 0, 0, 0], 2.0), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn rgbm_respects_the_configured_range() {
        let encoded = encode_rgbm8([8.0, 0.0, 0.0], 2.0);
        assert_eq!(encoded[3], 255);
        assert_eq!(encoded[0], 255);
        assert!((decode_rgbm8(encoded, 2.0)[0] - 2.0).abs() < 0.01);
    }
}
