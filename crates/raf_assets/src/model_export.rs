//! Bounded GLB export with persisted face materials and embedded project textures.
use raf_core::scene::EditableMeshData;
use serde_json::json;

pub fn encode_glb(mesh: &EditableMeshData, name: &str) -> Result<Vec<u8>, String> {
    encode_glb_impl(mesh, name, None, None)
}

pub fn encode_glb_with_assets(
    mesh: &EditableMeshData,
    name: &str,
    root: &std::path::Path,
    fallback: Option<&raf_core::scene::MaterialAsset>,
) -> Result<Vec<u8>, String> {
    encode_glb_impl(mesh, name, Some(root), fallback)
}

fn encode_glb_impl(
    mesh: &EditableMeshData,
    name: &str,
    root: Option<&std::path::Path>,
    fallback: Option<&raf_core::scene::MaterialAsset>,
) -> Result<Vec<u8>, String> {
    mesh.validate()?;
    let normals = mesh.vertex_normals();
    let mut bin = Vec::with_capacity(mesh.vertices.len() * 32 + mesh.indices.len() * 4);
    let mut ranges = Vec::new();
    let start = bin.len();
    for p in &mesh.vertices {
        for v in p {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    ranges.push((start, bin.len() - start));
    let start = bin.len();
    for n in normals {
        for v in n.to_array() {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    ranges.push((start, bin.len() - start));
    let start = bin.len();
    for (i, p) in mesh.vertices.iter().enumerate() {
        let uv = mesh.uvs.get(i).copied().unwrap_or([p[0], p[2]]);
        for v in uv {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    ranges.push((start, bin.len() - start));
    let uv1 = !mesh.uv1s.is_empty();
    if uv1 {
        let start = bin.len();
        for uv in &mesh.uv1s {
            for v in uv {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
        ranges.push((start, bin.len() - start));
    }
    let attribute_count = if uv1 { 4 } else { 3 };
    let mut groups: std::collections::BTreeMap<u16, Vec<u32>> = std::collections::BTreeMap::new();
    for (face, t) in mesh.indices.chunks_exact(3).enumerate() {
        groups
            .entry(mesh.face_material_slot(face))
            .or_default()
            .extend_from_slice(t);
    }
    let mut remap = vec![0u32; mesh.face_count()];
    let mut cursor = 0u32;
    for slot in groups.keys() {
        for face in 0..mesh.face_count() {
            if mesh.face_material_slot(face) == *slot {
                remap[face] = cursor;
                cursor += 1;
            }
        }
    }
    let exported_groups: std::collections::BTreeMap<_, Vec<_>> = mesh
        .face_groups
        .iter()
        .map(|(name, faces)| (name, faces.iter().map(|f| remap[*f as usize]).collect()))
        .collect();
    let mut counts = Vec::new();
    for indices in groups.values() {
        let start = bin.len();
        for index in indices {
            bin.extend_from_slice(&index.to_le_bytes());
        }
        ranges.push((start, bin.len() - start));
        counts.push(indices.len());
    }
    let (min, max) = mesh.bounds().ok_or("Cannot export an empty mesh.")?;
    let views:Vec<_>=ranges.iter().enumerate().map(|(i,(offset,len))|json!({"buffer":0,"byteOffset":offset,"byteLength":len,"target":if i>=attribute_count{34963}else{34962}})).collect();
    let mut value = json!({
        "asset":{"version":"2.0","generator":"AuraRafi mesh recipes"},
        "scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"name":name.chars().take(128).collect::<String>(),"mesh":0}],
        "meshes":[{"primitives":[],
            "extras":{"recipe":mesh.recipe,"face_groups":exported_groups}}],
        "buffers":[{"byteLength":bin.len()}],"bufferViews":views,
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":mesh.vertices.len(),"type":"VEC3","min":min.to_array(),"max":max.to_array()},
            {"bufferView":1,"componentType":5126,"count":mesh.vertices.len(),"type":"VEC3"},
            {"bufferView":2,"componentType":5126,"count":mesh.vertices.len(),"type":"VEC2"}
        ]
    });
    if uv1 {
        value["accessors"].as_array_mut().unwrap().push(
            json!({"bufferView":3,"componentType":5126,"count":mesh.vertices.len(),"type":"VEC2"}),
        );
    }
    let mut materials = Vec::new();
    let mut images = Vec::new();
    let mut textures = Vec::new();
    let mut texture_cache = std::collections::BTreeMap::new();
    for (part, (&slot, count)) in groups.keys().zip(counts).enumerate() {
        let asset = mesh
            .material_slots
            .get(slot as usize)
            .map(|r| r.asset.clone())
            .or_else(|| fallback.cloned())
            .unwrap_or_default();
        let mut material = json!({"name":asset.name,"pbrMetallicRoughness":{"baseColorFactor":asset.albedo,"metallicFactor":asset.metallic,"roughnessFactor":asset.roughness},
            "alphaMode":asset.alpha_mode.gltf_label(),"alphaCutoff":asset.alpha_cutoff,"doubleSided":asset.double_sided,"emissiveFactor":asset.emissive});
        for (path, target) in [
            (asset.base_color_texture.as_deref(), "base"),
            (asset.metallic_roughness_texture.as_deref(), "metallic"),
            (asset.normal_texture.as_deref(), "normal"),
            (asset.emissive_texture.as_deref(), "emissive"),
            (asset.occlusion_texture.as_deref(), "occlusion"),
        ] {
            if let Some(path) = path {
                let texture = if let Some(&i) = texture_cache.get(path) {
                    i
                } else {
                    let root = root.ok_or("mesh.export.texture_root_required")?;
                    let file = crate::asset_paths::resolve_under_project(root, path)?;
                    let handle = std::fs::File::open(file).map_err(|e| e.to_string())?;
                    use std::io::Read;
                    let remaining = super::MAX_MODEL_FILE_BYTES.saturating_sub(bin.len() as u64);
                    let mut bytes = Vec::new();
                    handle
                        .take(remaining + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| e.to_string())?;
                    if bytes.len() as u64 > remaining {
                        return Err("mesh.export.byte_budget".into());
                    }
                    let mime = match image::guess_format(&bytes) {
                        Ok(image::ImageFormat::Png) => "image/png",
                        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
                        _ => return Err("mesh.export.texture_format".into()),
                    };
                    while bin.len() % 4 != 0 {
                        bin.push(0);
                    }
                    let view = value["bufferViews"].as_array().unwrap().len();
                    value["bufferViews"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":bytes.len()}));
                    bin.extend_from_slice(&bytes);
                    let i = images.len();
                    images.push(json!({"bufferView":view,"mimeType":mime}));
                    textures.push(json!({"source":i,"sampler":0}));
                    texture_cache.insert(path.to_string(), i);
                    i
                };
                let mut info = json!({"index":texture});
                if asset.texture_tiling != [1.0, 1.0] {
                    info["extensions"] =
                        json!({"KHR_texture_transform":{"scale":asset.texture_tiling}});
                    value["extensionsUsed"] = json!(["KHR_texture_transform"]);
                }
                match target {
                    "base" => material["pbrMetallicRoughness"]["baseColorTexture"] = info,
                    "metallic" => {
                        material["pbrMetallicRoughness"]["metallicRoughnessTexture"] = info
                    }
                    "normal" => {
                        info["scale"] = json!(asset.normal_scale);
                        material["normalTexture"] = info;
                    }
                    "emissive" => material["emissiveTexture"] = info,
                    _ => {
                        info["strength"] = json!(asset.occlusion_strength);
                        info["texCoord"] = json!(if uv1 { 1 } else { 0 });
                        material["occlusionTexture"] = info;
                    }
                }
            }
        }
        materials.push(material);
        let accessor = value["accessors"].as_array().unwrap().len();
        value["accessors"].as_array_mut().unwrap().push(json!({"bufferView":attribute_count+part,"componentType":5125,"count":count,"type":"SCALAR"}));
        let mut attributes = json!({"POSITION":0,"NORMAL":1,"TEXCOORD_0":2});
        if uv1 {
            attributes["TEXCOORD_1"] = json!(3);
        }
        value["meshes"][0]["primitives"]
            .as_array_mut()
            .unwrap()
            .push(json!({"attributes":attributes,"indices":accessor,"mode":4,"material":part}));
    }
    value["materials"] = json!(materials);
    if !images.is_empty() {
        value["images"] = json!(images);
        value["textures"] = json!(textures);
        value["samplers"] = json!([{"wrapS":10497,"wrapT":10497}]);
    }
    value["buffers"][0]["byteLength"] = json!(bin.len());
    let mut document = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    while document.len() % 4 != 0 {
        document.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12 + 8 + document.len() + 8 + bin.len();
    if total as u64 > super::MAX_MODEL_FILE_BYTES {
        return Err("mesh.export.byte_budget".into());
    }
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(b"glTF");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&(total as u32).to_le_bytes());
    bytes.extend_from_slice(&(document.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"JSON");
    bytes.extend_from_slice(&document);
    bytes.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x004e4942u32.to_le_bytes());
    bytes.extend_from_slice(&bin);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glb_contains_real_mesh_data_readable_by_gltf() {
        let mesh = raf_core::scene::editable::procedural::MeshRecipe::RoundedBox {
            size: [1.0, 2.0, 1.0],
            radius: 0.1,
            segments: 3,
        }
        .generate()
        .unwrap();
        let bytes = encode_glb(&mesh, "Handle").unwrap();
        let gltf = gltf::Gltf::from_slice(&bytes).unwrap();
        let primitive = gltf.meshes().next().unwrap().primitives().next().unwrap();
        let reader = primitive.reader(|_| gltf.blob.as_deref());
        assert_eq!(
            reader.read_positions().unwrap().count(),
            mesh.vertices.len()
        );
        assert_eq!(
            reader
                .read_indices()
                .unwrap()
                .into_u32()
                .collect::<Vec<_>>(),
            mesh.indices
        );
    }
}
