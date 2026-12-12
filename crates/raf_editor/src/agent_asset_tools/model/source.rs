//! Read-only authoring-document exchange through an explicitly configured executable.
use super::*;
pub(super) fn command(
    root: &Path,
    studio: &ExternalAssetStudio,
    args: &Value,
    directory: &Path,
    output: &Path,
) -> Result<Command, String> {
    if studio.source_program.is_empty() {
        return Err("model.source.program_missing".into());
    }
    let source = required_string(args, "source")?;
    if source.len() > 4096 {
        return Err("model.source.path_invalid".into());
    }
    let allowed = root
        .join(&studio.source_directory)
        .canonicalize()
        .map_err(|_| "model.source.directory_missing")?;
    let path = allowed
        .join(source)
        .canonicalize()
        .map_err(|_| "model.source.file_missing")?;
    if !path.starts_with(&allowed) || !path.is_file() {
        return Err("model.source.path_invalid".into());
    }
    let script = directory.join("scene_exchange.py");
    raf_core::project_store::write_atomic(
        &script,
        include_bytes!("../../../assets/bridge/scene_exchange.py"),
    )?;
    let mut command = Command::new(&studio.source_program);
    command
        .args([
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--python-exit-code",
            "1",
            "--python",
        ])
        .arg(script)
        .arg("--")
        .arg("--source")
        .arg(path)
        .arg("--output")
        .arg(output);
    Ok(command)
}
