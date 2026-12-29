const MAX_BLEND_STRENGTH: f32 = 0.45;
const CONTRAST_FLOOR: f32 = 0.035;
const CONTRAST_FULL_STRENGTH: f32 = 0.25;

fn luma(color: vec3<f32>) -> f32 {
    return color.r * 0.2126 + color.g * 0.7152 + color.b * 0.0722;
}

fn resolve_edges(fragment_position: vec4<f32>) -> vec4<f32> {
    let dimensions = vec2<i32>(textureDimensions(source_texture, 0));
    let last_coordinate = max(dimensions - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let center_coordinate = clamp(vec2<i32>(fragment_position.xy), vec2<i32>(0, 0), last_coordinate);

    let north_coordinate = max(center_coordinate + vec2<i32>(0, -1), vec2<i32>(0, 0));
    let south_coordinate = min(center_coordinate + vec2<i32>(0, 1), last_coordinate);
    let west_coordinate = max(center_coordinate + vec2<i32>(-1, 0), vec2<i32>(0, 0));
    let east_coordinate = min(center_coordinate + vec2<i32>(1, 0), last_coordinate);

    let center = textureLoad(source_texture, center_coordinate, 0);
    let north = textureLoad(source_texture, north_coordinate, 0);
    let south = textureLoad(source_texture, south_coordinate, 0);
    let west = textureLoad(source_texture, west_coordinate, 0);
    let east = textureLoad(source_texture, east_coordinate, 0);

    let center_luma = luma(center.rgb);
    let north_luma = luma(north.rgb);
    let south_luma = luma(south.rgb);
    let west_luma = luma(west.rgb);
    let east_luma = luma(east.rgb);

    let local_min = min(center_luma, min(min(north_luma, south_luma), min(west_luma, east_luma)));
    let local_max = max(center_luma, max(max(north_luma, south_luma), max(west_luma, east_luma)));
    // Preserve fine detail in bright areas. Also catch boundaries between
    // saturated surfaces with similar luminance without a second pass.
    let chroma_x = abs(east.rgb-west.rgb);
    let chroma_y = abs(south.rgb-north.rgb);
    let chroma = max(chroma_x, chroma_y);
    let contrast = max(local_max - local_min, 0.35*max(chroma.r,max(chroma.g,chroma.b)));
    let floor_value = max(CONTRAST_FLOOR, local_max*0.045);
    if contrast <= floor_value { return center; }
    let gradient_x = max(abs(east_luma-west_luma),0.35*max(chroma_x.r,max(chroma_x.g,chroma_x.b)));
    let gradient_y = max(abs(south_luma-north_luma),0.35*max(chroma_y.r,max(chroma_y.g,chroma_y.b)));
    let gradient_sum = gradient_x + gradient_y;
    var corner_measure = 0.0;
    if gradient_sum > 0.0 {
        corner_measure = clamp(2.0 * min(gradient_x, gradient_y) / gradient_sum, 0.0, 1.0);
    }
    let contrast_weight = clamp(
        (contrast - floor_value) / max(CONTRAST_FULL_STRENGTH - floor_value, floor_value),
        0.0,
        1.0,
    );
    let strength = clamp(MAX_BLEND_STRENGTH * contrast_weight * corner_measure, 0.0, MAX_BLEND_STRENGTH);

    if strength < 0.001 { return center; }
    // Reconstruct along the edge tangent and suppress bleeding across it.
    let along_x = gradient_y / max(gradient_sum, 0.00001);
    let axial = mix((north.rgb + south.rgb) * 0.5, (west.rgb + east.rgb) * 0.5, along_x);
    let slope = select(-1, 1, dot(east.rgb-west.rgb,south.rgb-north.rgb) < 0.0);
    let offset = vec2<i32>(1, slope);
    let a = textureLoad(source_texture, clamp(center_coordinate - offset, vec2<i32>(0), last_coordinate), 0);
    let b = textureLoad(source_texture, clamp(center_coordinate + offset, vec2<i32>(0), last_coordinate), 0);
    let diagonal = (a.rgb + b.rgb) * 0.5;
    let confidence = 1.0 - smoothstep(0.0, contrast, abs(luma(diagonal) - center_luma));
    let resolved = mix(axial, diagonal, confidence * corner_measure * 0.7);
    return vec4<f32>(mix(center.rgb, resolved, strength), center.a);
}
