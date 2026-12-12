//! Configured asynchronous HTTP-to-GLB bridge. Credentials stay in the host environment.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
const MAX_JSON: u64 = 1024 * 1024;
pub const MAX_GLB_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelHttpConfig {
    pub create_url: String,
    pub poll_url: String,
    pub api_key_env: String,
    pub api_key_header: String,
    pub api_key_prefix: String,
    pub create_body: Value,
    pub task_id_pointer: String,
    pub status_pointer: String,
    pub download_pointer: String,
    pub ready_status: Vec<String>,
    pub failed_status: Vec<String>,
    pub allowed_download_hosts: Vec<String>,
    pub poll_interval_ms: u64,
    pub timeout_seconds: u64,
}
impl Default for ModelHttpConfig {
    fn default() -> Self {
        Self {
            create_url: String::new(),
            poll_url: String::new(),
            api_key_env: String::new(),
            api_key_header: "Authorization".into(),
            api_key_prefix: "Bearer ".into(),
            create_body: json!({"prompt":"{{prompt}}","name":"{{name}}"}),
            task_id_pointer: "/id".into(),
            status_pointer: "/status".into(),
            download_pointer: "/model_url".into(),
            ready_status: vec!["SUCCEEDED".into(), "READY".into(), "COMPLETED".into()],
            failed_status: vec!["FAILED".into(), "CANCELLED".into()],
            allowed_download_hosts: Vec::new(),
            poll_interval_ms: 2000,
            timeout_seconds: 180,
        }
    }
}
pub struct ModelHttpJob {
    result: mpsc::Receiver<Result<PathBuf, String>>,
    cancelled: Arc<AtomicBool>,
}
impl ModelHttpJob {
    pub fn start(
        config_path: &Path,
        prompt: String,
        name: String,
        output: PathBuf,
    ) -> Result<Self, String> {
        let handle = std::fs::File::open(config_path).map_err(|_| "model.http.config_missing")?;
        let mut bytes = Vec::new();
        handle
            .take(64 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "model.http.config_invalid")?;
        if bytes.len() > 64 * 1024 {
            return Err("model.http.config_invalid".into());
        }
        let config: ModelHttpConfig =
            serde_json::from_slice(&bytes).map_err(|_| "model.http.config_invalid")?;
        config.validate()?;
        let token = if config.api_key_env.is_empty() {
            None
        } else {
            Some(
                std::env::var(&config.api_key_env)
                    .ok()
                    .filter(|s| !s.is_empty())
                    .ok_or("model.http.credential_missing")?,
            )
        };
        if token
            .as_ref()
            .is_some_and(|s| s.len() > 16384 || s.chars().any(char::is_control))
        {
            return Err("model.http.credential_missing".into());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = tx.send(run(config, token, prompt, name, &output, &flag));
        });
        Ok(Self { result, cancelled })
    }
    pub fn poll(&mut self) -> Option<Result<PathBuf, String>> {
        match self.result.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("model.http.worker_failed".into())),
        }
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
impl Drop for ModelHttpJob {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl ModelHttpConfig {
    pub fn validate(&self) -> Result<(), String> {
        safe_url(&self.create_url)?;
        let template =
            serde_json::to_string(&self.create_body).map_err(|_| "model.http.config_invalid")?;
        if template.len() > 64 * 1024
            || template.matches("{{prompt}}").count() > 16
            || template.matches("{{name}}").count() > 64
        {
            return Err("model.http.config_invalid".into());
        }
        if self.poll_url.len() > 4096
            || !self.poll_url.is_empty() && !self.poll_url.contains("{id}")
            || self.api_key_env.len() > 128
            || !self
                .api_key_env
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || self.api_key_header.is_empty()
            || self.api_key_header.len() > 128
            || !self
                .api_key_header
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || self.api_key_prefix.len() > 64
            || self.api_key_prefix.chars().any(char::is_control)
            || self.ready_status.len() > 16
            || self.failed_status.len() > 16
            || self.allowed_download_hosts.len() > 16
            || !(250..=10000).contains(&self.poll_interval_ms)
            || !(10..=180).contains(&self.timeout_seconds)
            || [
                &self.task_id_pointer,
                &self.status_pointer,
                &self.download_pointer,
            ]
            .iter()
            .any(|p| p.len() > 256 || !p.starts_with('/'))
        {
            return Err("model.http.config_invalid".into());
        }
        if !self.poll_url.is_empty() {
            let create = safe_url(&self.create_url)?;
            let poll = safe_url(&self.poll_url.replace("{id}", "task"))?;
            if create.origin() != poll.origin() {
                return Err("model.http.origin_mismatch".into());
            }
        }
        Ok(())
    }
}
fn safe_url(value: &str) -> Result<url::Url, String> {
    let u = url::Url::parse(value).map_err(|_| "model.http.url_invalid")?;
    let loopback = matches!(
        u.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
    );
    if u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.fragment().is_some()
        || !(u.scheme() == "https" || u.scheme() == "http" && loopback)
    {
        return Err("model.http.url_invalid".into());
    }
    Ok(u)
}
fn request(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    credential: Option<(&str, &str)>,
    body: Option<&Value>,
) -> Result<ureq::Response, String> {
    let mut req = agent.request(method, url);
    if let Some((header, value)) = credential {
        req = req.set(header, value);
    }
    let response = match body {
        Some(body) => req.send_json(body),
        None => req.call(),
    };
    response.map_err(|_| "model.http.request_failed".into())
}
fn read_bounded(
    mut reader: impl Read,
    limit: u64,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 16384];
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("model.http.cancelled".into());
        }
        if Instant::now() >= deadline {
            return Err("model.http.timeout".into());
        }
        let count = reader
            .read(&mut buffer)
            .map_err(|_| "model.http.response_invalid")?;
        if count == 0 {
            return Ok(bytes);
        }
        if bytes.len() as u64 + count as u64 > limit {
            return Err("model.http.response_invalid".into());
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}
fn read_json(
    response: ureq::Response,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Value, String> {
    let bytes = read_bounded(response.into_reader(), MAX_JSON, cancelled, deadline)?;
    serde_json::from_slice(&bytes).map_err(|_| "model.http.response_invalid".into())
}
fn template(value: &Value, prompt: &str, name: &str, depth: usize) -> Result<Value, String> {
    if depth > 16 {
        return Err("model.http.config_invalid".into());
    }
    Ok(match value {
        Value::String(s) => {
            Value::String(s.replace("{{prompt}}", prompt).replace("{{name}}", name))
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| template(v, prompt, name, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| Ok((k.clone(), template(v, prompt, name, depth + 1)?)))
                .collect::<Result<_, String>>()?,
        ),
        other => other.clone(),
    })
}
fn run(
    config: ModelHttpConfig,
    token: Option<String>,
    prompt: String,
    name: String,
    output: &Path,
    cancelled: &AtomicBool,
) -> Result<PathBuf, String> {
    let deadline = Instant::now() + Duration::from_secs(config.timeout_seconds);
    let check = || {
        if cancelled.load(Ordering::Acquire) {
            Err("model.http.cancelled")
        } else if Instant::now() >= deadline {
            Err("model.http.timeout")
        } else {
            Ok(())
        }
    };
    check()?;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(20))
        .timeout_write(Duration::from_secs(20))
        .build();
    let credential = token.map(|token| format!("{}{token}", config.api_key_prefix));
    let auth = || {
        credential
            .as_deref()
            .map(|v| (config.api_key_header.as_str(), v))
    };
    let body = template(&config.create_body, &prompt, &name, 0)?;
    let initial = request(&agent, "POST", &config.create_url, auth(), Some(&body))?;
    let mut response = read_json(initial, cancelled, deadline)?;
    let id = response.pointer(&config.task_id_pointer).map(|v| {
        v.as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string())
    });
    loop {
        check()?;
        let state = response
            .pointer(&config.status_pointer)
            .and_then(Value::as_str)
            .unwrap_or("");
        if config
            .failed_status
            .iter()
            .any(|s| s.eq_ignore_ascii_case(state))
        {
            return Err("model.http.generation_failed".into());
        }
        if let Some(download) = response
            .pointer(&config.download_pointer)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if state.is_empty()
                || config
                    .ready_status
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(state))
            {
                let mut url = safe_url(download)?;
                let api = safe_url(&config.create_url)?;
                let mut downloaded = None;
                for _ in 0..=3 {
                    if url.origin() != api.origin()
                        && !config
                            .allowed_download_hosts
                            .iter()
                            .any(|h| Some(h.as_str()) == url.host_str())
                    {
                        return Err("model.http.download_host".into());
                    }
                    check()?;
                    let mut get = agent.get(url.as_str());
                    if url.origin() == api.origin() {
                        if let Some((header, value)) = auth() {
                            get = get.set(header, value);
                        }
                    }
                    let result = get.call();
                    let result = match result {
                        Ok(r) => r,
                        Err(ureq::Error::Status(_, r)) => r,
                        Err(_) => return Err("model.http.download_failed".into()),
                    };
                    if (300..400).contains(&result.status()) {
                        url = safe_url(
                            url.join(
                                result
                                    .header("Location")
                                    .ok_or("model.http.download_failed")?,
                            )
                            .map_err(|_| "model.http.url_invalid")?
                            .as_str(),
                        )?;
                        continue;
                    }
                    if result.status() != 200 {
                        return Err("model.http.download_failed".into());
                    }
                    let bytes =
                        read_bounded(result.into_reader(), MAX_GLB_BYTES, cancelled, deadline)?;
                    if bytes.len() < 12
                        || bytes.len() as u64 > MAX_GLB_BYTES
                        || &bytes[..4] != b"glTF"
                        || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) != 2
                        || u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize
                            != bytes.len()
                    {
                        return Err("model.http.invalid_glb".into());
                    }
                    downloaded = Some(bytes);
                    break;
                }
                check()?;
                let bytes = downloaded.ok_or("model.http.download_failed")?;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(output)
                    .map_err(|_| "model.http.output_failed")?;
                if file
                    .write_all(&bytes)
                    .and_then(|_| file.sync_all())
                    .is_err()
                {
                    drop(file);
                    let _ = std::fs::remove_file(output);
                    return Err("model.http.output_failed".into());
                }
                if let Err(error) = check() {
                    drop(file);
                    let _ = std::fs::remove_file(output);
                    return Err(error.into());
                }
                return Ok(output.to_path_buf());
            }
        }
        let id = id
            .as_deref()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or("model.http.task_missing")?;
        if config.poll_url.is_empty() {
            return Err("model.http.task_missing".into());
        }
        let until = Instant::now() + Duration::from_millis(config.poll_interval_ms);
        while Instant::now() < until {
            check()?;
            std::thread::sleep(Duration::from_millis(50));
        }
        response = read_json(
            request(
                &agent,
                "GET",
                &config.poll_url.replace("{id}", id),
                auth(),
                None,
            )?,
            cancelled,
            deadline,
        )?;
    }
}
