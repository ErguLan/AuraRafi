//! Optional trusted studio model jobs. No provider is installed or substituted.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant};
mod source;

pub(super) struct ModelJob {
    child: Option<Child>,
    http: Option<raf_ai::model_generation::ModelHttpJob>,
    operation: &'static str,
    output: PathBuf,
    root: PathBuf,
    started: Instant,
    receiver: Option<mpsc::Receiver<Result<Value, String>>>,
    cancelled: Arc<AtomicBool>,
}

impl ModelJob {
    pub(super) fn start(
        root: &Path,
        studio: &ExternalAssetStudio,
        args: &Value,
        import_source: bool,
    ) -> Result<Self, String> {
        if !studio.enabled {
            return Err("model.studio.disabled".into());
        }
        let importing = import_source;
        let transport = args
            .get("transport")
            .and_then(Value::as_str)
            .unwrap_or("local");
        if !matches!(transport, "local" | "http") {
            return Err("model.studio.transport_invalid".into());
        }
        if !importing
            && transport == "local"
            && !super::valid_entry_point(Path::new(&studio.directory), &studio.entry_point)
        {
            return Err("model.studio.entry_missing".into());
        }
        let prompt = if importing {
            "Source asset exchange"
        } else {
            required_string(args, "prompt")?
        };
        let name = required_string(args, "name")?;
        if prompt.len() > 16 * 1024 || name.len() > 128 || prompt.trim().is_empty() {
            return Err("model.studio.request_invalid".into());
        }
        let slug = raf_assets::asset_paths::unique_slug(name);
        if slug.is_empty() {
            return Err("model.studio.request_invalid".into());
        }
        let id = Uuid::new_v4();
        let directory = root
            .join(".aura_rafi/agent_artifacts/model_jobs")
            .join(id.to_string());
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let directory = directory.canonicalize().map_err(|e| e.to_string())?;
        if !directory.starts_with(root) {
            return Err("model.source.path_invalid".into());
        }
        let output_ref = format!("generated/{slug}-{id}.glb");
        let output = raf_assets::asset_paths::resolve_under_project(root, &output_ref)?;
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let output = raf_assets::asset_paths::resolve_under_project(root, &output_ref)?;
        let request = directory.join("request.json");
        let request_body = json!({"schema":"raf.asset.model_request","version":1,"prompt":prompt,
            "name":name,"output_kind":"model","format":"glb","output_path":output,
            "max_file_bytes":raf_assets::MAX_MODEL_FILE_BYTES,"requirements":{"static_mesh":true,"project_confined":true}});
        raf_core::project_store::write_atomic(
            &request,
            &serde_json::to_vec_pretty(&request_body).map_err(|e| e.to_string())?,
        )?;
        let operation = if importing {
            "source_import"
        } else if transport == "http" {
            "http_model"
        } else {
            "local_model"
        };
        let (child, http) = if !importing && transport == "http" {
            // Service settings can select an environment credential. Never trust project files here.
            let config = Path::new(&studio.model_http_config);
            if !config.is_absolute() {
                return Err("model.http.config_invalid".into());
            }
            let config = config
                .canonicalize()
                .map_err(|_| "model.http.config_missing")?;
            if config.starts_with(root) {
                return Err("model.http.config_invalid".into());
            }
            let job = raf_ai::model_generation::ModelHttpJob::start(
                &config,
                prompt.into(),
                name.into(),
                output.clone(),
            )?;
            (None, Some(job))
        } else {
            let mut command = if importing {
                source::command(root, studio, args, &directory, &output)?
            } else {
                Command::new(&studio.program)
            };
            if !importing {
                command
                    .current_dir(&studio.directory)
                    .arg(Path::new(&studio.directory).join(&studio.entry_point))
                    .arg("--request")
                    .arg(&request);
            }
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            let child = command.spawn().map_err(|_| "model.studio.failed")?;
            (Some(child), None)
        };
        Ok(Self {
            child,
            http,
            operation,
            output,
            root: root.to_path_buf(),
            started: Instant::now(),
            receiver: None,
            cancelled: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(super) fn poll(&mut self) -> Option<Result<Value, String>> {
        if self.started.elapsed() > Duration::from_secs(180) {
            self.cancel();
            return Some(Err("model.http.timeout".into()));
        }
        let mut ready = false;
        if let Some(job) = &mut self.http {
            match job.poll()? {
                Ok(path) if path == self.output => ready = true,
                Ok(_) => return Some(Err("model.studio.output_invalid".into())),
                Err(error) => return Some(Err(error)),
            }
            self.http = None;
        }
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => return None,
                Ok(Some(status)) if status.success() => {}
                Ok(Some(_)) => return Some(Err("model.studio.failed".into())),
                Err(e) => return Some(Err(e.to_string())),
            }
            self.child = None;
            ready = true;
        }
        if ready {
            let (tx, rx) = mpsc::sync_channel(1);
            self.receiver = Some(rx);
            let output = self.output.clone();
            let root = self.root.clone();
            let cancelled = self.cancelled.clone();
            let operation = self.operation;
            std::thread::spawn(move || {
                let result = (|| -> Result<Value, String> {
                    let output = output
                        .canonicalize()
                        .map_err(|_| "model.studio.output_invalid")?;
                    let assets = root
                        .join("assets")
                        .canonicalize()
                        .map_err(|e| e.to_string())?;
                    if !output.starts_with(&assets) {
                        return Err("model.studio.output_invalid".into());
                    }
                    if cancelled.load(Ordering::Acquire) {
                        return Err("model.http.cancelled".into());
                    }
                    let model = raf_assets::load_static_model(&output)?;
                    if cancelled.load(Ordering::Acquire) {
                        return Err("model.http.cancelled".into());
                    }
                    let path = output
                        .strip_prefix(&assets)
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .replace('\\', "/");
                    let package = raf_assets::importer::import_model_package(&output, &assets)?;
                    Ok(
                        json!({"asset_path":package.mesh_asset.path,"source_asset_path":path,"package":package.package,
                        "generation_mode":operation,"bounds":model.bounds,"import_warnings":package.warnings,
                        "mesh_count":model.meshes.len(),"catalog_refresh_requested":true,"visual_status":"unverified"}),
                    )
                })();
                let _ = tx.send(result);
            });
        }
        match self.receiver.as_ref()?.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("model.http.worker_failed".into())),
        }
    }

    pub(super) fn cancel(&mut self) {
        if let Some(job) = &self.http {
            job.cancel();
        }
        self.cancelled.store(true, Ordering::Release);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl Drop for ModelJob {
    fn drop(&mut self) {
        self.cancel();
    }
}
