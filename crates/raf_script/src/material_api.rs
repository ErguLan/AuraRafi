//! Language-neutral runtime material controls.
//!
//! Material documents live below the project assets directory and are loaded
//! through the shared raf_assets material document contract. Scene mutations go
//! through SceneGraph::get_mut so retained render state is invalidated with the
//! same revision path as color and transform setters.

use crate::{NodeHandle, ScriptContext, ScriptError, ScriptResult, ScriptValue};
use raf_assets::material_catalog::list_material_documents;
use raf_assets::material_document::{
    load_material_document, normalize_material_document_reference,
    validate_material_texture_for_slot, MaterialTextureSlot,
};
use raf_core::scene::{MaterialAsset, MaterialRef};
use std::collections::BTreeMap;
use std::path::Path;

fn invalid(message: impl Into<String>) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

fn project_root<'a>(ctx: &'a ScriptContext<'_>) -> ScriptResult<&'a Path> {
    ctx.view.project_root.as_deref().ok_or_else(|| {
        invalid("material.project_root_missing: project root is unavailable to this runtime")
    })
}

fn texture_slot(slot: &str) -> ScriptResult<MaterialTextureSlot> {
    match slot.trim().to_ascii_lowercase().as_str() {
        "base_color" => Ok(MaterialTextureSlot::BaseColor),
        "metallic_roughness" => Ok(MaterialTextureSlot::MetallicRoughness),
        "normal" => Ok(MaterialTextureSlot::Normal),
        "emissive" => Ok(MaterialTextureSlot::Emissive),
        "occlusion" => Ok(MaterialTextureSlot::Occlusion),
        _ => Err(invalid(
            "material.texture_slot_invalid: expected base_color, metallic_roughness, normal, emissive or occlusion",
        )),
    }
}

/// Build the script-facing material map: path, name and all scalar parameters.
fn material_record(material: &MaterialRef) -> BTreeMap<String, ScriptValue> {
    let mut record = BTreeMap::new();
    record.insert(
        "path".into(),
        ScriptValue::String(material.path.clone().unwrap_or_default()),
    );
    record.insert(
        "name".into(),
        ScriptValue::String(material.asset.name.clone()),
    );
    for spec in MaterialAsset::parameter_specs() {
        let value = material.asset.parameter(spec.name).unwrap_or(spec.default);
        record.insert(spec.name.into(), ScriptValue::Float(value));
    }
    record
}

impl NodeHandle {
    /// Bind a validated .rafmat document to this entity's material override.
    pub fn set_material(&self, ctx: &mut ScriptContext<'_>, reference: &str) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let root = project_root(ctx)?;
        let normalized = normalize_material_document_reference(reference)
            .map_err(|error| invalid(format!("material.reference_invalid: {error}")))?;
        let document = load_material_document(root, &normalized)
            .map_err(|error| invalid(format!("material.load_failed: {error}")))?;
        document
            .validate()
            .map_err(|error| invalid(format!("material.invalid: {error}")))?;
        let material = MaterialRef {
            path: Some(normalized),
            asset: document.asset,
        };
        material
            .validate()
            .map_err(|error| invalid(format!("material.invalid: {error}")))?;
        let node = ctx
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        node.material = Some(material);
        Ok(())
    }

    /// Read the current material override as a map of path/name and parameters.
    pub fn get_material(
        &self,
        ctx: &ScriptContext<'_>,
    ) -> ScriptResult<BTreeMap<String, ScriptValue>> {
        let id = self.resolve(ctx)?;
        let node = ctx
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        let material = node
            .material
            .as_ref()
            .ok_or_else(|| invalid("material.missing: entity has no Material v2 override"))?;
        Ok(material_record(material))
    }

    /// Remove the Material v2 override and return to the legacy color path.
    pub fn clear_material(&self, ctx: &mut ScriptContext<'_>) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let node = ctx
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        node.material = None;
        Ok(())
    }

    /// Set one scalar material parameter. Inline material is created on demand.
    pub fn set_material_parameter(
        &self,
        ctx: &mut ScriptContext<'_>,
        name: &str,
        value: f64,
    ) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let existing = ctx
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        let mut material = existing
            .material
            .clone()
            .unwrap_or_else(|| MaterialRef::inline(MaterialAsset::new("Inline")));
        material
            .asset
            .set_parameter(name, value as f32)
            .map_err(|error| invalid(format!("material.parameter_invalid: {error}")))?;
        material
            .validate()
            .map_err(|error| invalid(format!("material.invalid: {error}")))?;
        let node = ctx
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        node.material = Some(material);
        Ok(())
    }

    /// Validate and assign one project texture slot on this entity's material.
    pub fn set_material_texture(
        &self,
        ctx: &mut ScriptContext<'_>,
        slot: &str,
        reference: &str,
    ) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let root = project_root(ctx)?;
        let slot = texture_slot(slot)?;
        let image = validate_material_texture_for_slot(root, slot, reference)
            .map_err(|error| invalid(format!("material.texture_invalid: {error}")))?;
        let existing = ctx
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        let mut material = existing
            .material
            .clone()
            .unwrap_or_else(|| MaterialRef::inline(MaterialAsset::new("Inline")));
        slot.set_reference(&mut material.asset, Some(image.path));
        material
            .validate()
            .map_err(|error| invalid(format!("material.invalid: {error}")))?;
        let node = ctx
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(self.raw()))?;
        node.material = Some(material);
        Ok(())
    }
}

/// Scalar parameter schema exposed to scripts as an array of maps.
pub fn material_parameters() -> Vec<BTreeMap<String, ScriptValue>> {
    MaterialAsset::parameter_specs()
        .iter()
        .map(|spec| {
            BTreeMap::from([
                ("name".into(), ScriptValue::String(spec.name.into())),
                ("min".into(), ScriptValue::Float(spec.min)),
                ("max".into(), ScriptValue::Float(spec.max)),
                ("default".into(), ScriptValue::Float(spec.default)),
            ])
        })
        .collect()
}

/// List valid .rafmat documents from the project material catalog.
pub fn list_materials(ctx: &ScriptContext<'_>) -> ScriptResult<Vec<BTreeMap<String, ScriptValue>>> {
    let root = project_root(ctx)?;
    let (entries, _warnings) = list_material_documents(root);
    Ok(entries
        .into_iter()
        .map(|entry| {
            BTreeMap::from([
                ("reference".into(), ScriptValue::String(entry.reference)),
                ("name".into(), ScriptValue::String(entry.name)),
            ])
        })
        .collect())
}
