//! Shared command path for project particle documents and scene instances.
use super::{
    query::{resolve_text_target, structured_or_json_value},
    *,
};
use crate::particle_assets as assets;
use raf_core::scene::{ParticleQuality, ParticleSystemComponent};
use serde_json::json;

fn existing(root: &Path, reference: &str) -> Result<PathBuf, String> {
    let dir = root
        .join("assets")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !reference.ends_with(".rafparticle")
        || reference.contains(':')
        || reference
            .split('/')
            .any(|part| matches!(part, "" | ".." | "."))
    {
        return Err("Expected a relative .rafparticle asset path".into());
    }
    let path = dir
        .join(reference)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !path.starts_with(&dir)
        || !path.is_file()
        || path.metadata().map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024
    {
        return Err("Invalid or oversized project particle asset".into());
    }
    Ok(path)
}

pub(super) fn execute(
    cmd: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
    preview: bool,
) -> Result<CommandOutput, String> {
    let root = world::active_project_root().ok_or("Open a project first")?;
    let arg = |key: &str| {
        cmd.structured_arg(key)
            .and_then(Value::as_str)
            .or_else(|| cmd.arg(key))
    };
    let value = |key: &str| structured_or_json_value(cmd, key, key);
    let reference = || normalize_asset_reference(arg("asset").ok_or("asset is required")?);
    if cmd.name != "particles.attach" {
        let update = cmd.name == "particles.update";
        let asset: raf_particles::ParticleSystemAsset = match value("definition")? {
            Some(data) => serde_json::from_value(data).map_err(|e| e.to_string())?,
            None if update => return Err("definition is required".into()),
            None => raf_particles::parse_asset(
                assets::template(arg("template").unwrap_or("blank"))
                    .ok_or("Unknown particle template")?
                    .json,
            )?,
        };
        if asset.emitters.len() > 64 {
            return Err("Maximum 64 emitters".into());
        }
        let path = if update {
            let path = reference()?;
            let stem = path
                .strip_prefix("particles/")
                .and_then(|s| s.strip_suffix(".rafparticle"))
                .ok_or("Expected particles/<name>.rafparticle")?;
            if assets::sanitize_stem(stem)? != stem {
                return Err("Invalid particle asset name".into());
            }
            existing(&root, &path)?;
            if !preview {
                assets::overwrite_particle_asset(&root, &path, &asset)?;
            }
            path
        } else {
            let stem = assets::sanitize_stem(arg("name").ok_or("name is required")?)?;
            let path = format!("particles/{stem}.rafparticle");
            if root.join("assets").join(&path).exists() {
                return Err("Particle asset already exists".into());
            }
            if !preview {
                assets::write_particle_asset(&root, &stem, &asset)?;
            }
            path
        };
        return Ok(CommandOutput::changed(
            &cmd.name,
            vec![path.clone()],
            json!({"asset_path":path,"preview":preview}),
        ));
    }
    let path = reference()?;
    raf_particles::parse_asset(
        &std::fs::read_to_string(existing(&root, &path)?).map_err(|e| e.to_string())?,
    )?;
    let resolve = |key: &str| {
        arg(key)
            .map(|s| resolve_text_target(s, ctx.scene).ok_or_else(|| format!("Invalid {key}: {s}")))
            .transpose()
    };
    let target = resolve("target")?;
    let parent = resolve("parent")?;
    if target.is_some() && parent.is_some() {
        return Err("parent only applies to new instances".into());
    }
    let mut component = target
        .and_then(|id| ctx.scene.get(id)?.particle_system.clone())
        .unwrap_or_else(|| ParticleSystemComponent::new(&path));
    component.asset = path.clone();
    if let Some(v) = value("color_tint")? {
        component.color_tint = serde_json::from_value(v).map_err(|e| e.to_string())?;
    }
    if let Some(v) = value("play_on_start")? {
        component.play_on_start = v.as_bool().ok_or("Expected boolean play_on_start")?;
    }
    if let Some(v) = value("looping")? {
        component.looping = v.as_bool().ok_or("Expected boolean looping")?;
    }
    if let Some(q) = arg("quality") {
        component.quality = match q {
            "potato" => ParticleQuality::Potato,
            "low" => ParticleQuality::Low,
            "medium" => ParticleQuality::Medium,
            "high" => ParticleQuality::High,
            "epic" => ParticleQuality::Epic,
            _ => return Err("Invalid particle quality".into()),
        };
    }
    let position = value("position")?
        .map(serde_json::from_value::<[f32; 3]>)
        .transpose()
        .map_err(|e| e.to_string())?
        .map(glam::Vec3::from_array);
    if position.is_some_and(|v| !v.is_finite()) {
        return Err("Nonfinite particle position".into());
    }
    let name = arg("name")
        .or_else(|| Path::new(&path).file_stem()?.to_str())
        .unwrap_or("Particles");
    let id = target.unwrap_or_else(|| match parent {
        Some(p) => ctx.scene.add_child(p, name),
        None => ctx.scene.add_root(name),
    });
    let node = ctx.scene.get_mut(id).ok_or("Invalid particle target")?;
    if let Some(p) = position {
        node.position = p;
    }
    node.particle_system = Some(component);
    Ok(CommandOutput::changed(
        &cmd.name,
        vec![format!("{path} -> {}", id.0)],
        json!({"entity":id.0,"asset":path}),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::parsed_command;
    use super::*;
    #[test]
    fn particle_preview_and_target_attachment_are_non_destructive() {
        let root = std::env::temp_dir().join(format!("raf-particle-command-{}", Uuid::new_v4()));
        let _guard = bind_project_root(Some(root.clone()));
        let mut scene = SceneGraph::new();
        let id = scene.add_root("Torch");
        let mut selection = SceneSelectionState::default();
        let mut viewport = HeadlessGameViewportPort::default();
        let mut ctx = GameCommandContext {
            scene: &mut scene,
            selection: &mut selection,
            viewport: &mut viewport,
        };
        let create = parsed_command(
            "particles.generate",
            json!({"name":"Glow","template":"fire"}),
        );
        execute(&create, &mut ctx, true).unwrap();
        assert!(!root.exists());
        execute(&create, &mut ctx, false).unwrap();
        let path = "particles/Glow.rafparticle";
        let file = root.join("assets").join(path);
        let before = std::fs::read(&file).unwrap();
        let update = parsed_command(
            "particles.update",
            json!({"asset":path,"definition":serde_json::from_str::<Value>(assets::template("smoke").unwrap().json).unwrap()}),
        );
        execute(&update, &mut ctx, true).unwrap();
        assert_eq!(before, std::fs::read(&file).unwrap());
        execute(&update, &mut ctx, false).unwrap();
        assert_ne!(before, std::fs::read(&file).unwrap());
        for params in [
            json!({"asset":path,"target":"Missing"}),
            json!({"asset":path,"color_tint":[256,0,0,1]}),
            json!({"asset":"../Glow.rafparticle"}),
        ] {
            assert!(execute(&parsed_command("particles.attach", params), &mut ctx, false).is_err());
        }
        execute(&parsed_command("particles.attach",json!({"target":"Torch","asset":path,"color_tint":[1,2,3,4],"position":[1,2,3],"looping":false})),&mut ctx,false).unwrap();
        assert_eq!(ctx.scene.all_live_ids().len(), 1);
        let node = ctx.scene.get(id).unwrap();
        assert_eq!(node.position.to_array(), [1., 2., 3.]);
        let instance = node.particle_system.as_ref().unwrap();
        assert_eq!(instance.color_tint, [1, 2, 3, 4]);
        assert!(!instance.looping);
        std::fs::remove_dir_all(root).unwrap();
    }
}
