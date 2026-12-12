//! Portable, reviewable MCP configuration; never edits a client's global settings.
use super::{args::Options, CliResult};
use serde_json::json;
pub(super) const MODEL_GUIDE: &str =
    include_str!("../../../raf_ai/agent_contract/skills/raf-model-authoring.md");
pub(super) fn print_configuration(options: &Options) -> CliResult<()> {
    let executable = options.value("command").map(str::to_string).unwrap_or(
        std::env::current_exe()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned(),
    );
    let mut arguments = vec!["mcp".to_string()];
    if let Some(project) = options.value("attach").or_else(|| options.value("project")) {
        arguments.extend(["--attach".into(), project.into()]);
    }
    let endpoint = options.value("url");
    let token_env = options.value("token-env").unwrap_or("RAF_MCP_TOKEN");
    if endpoint.is_some_and(|url| {
        !(url.starts_with("https://")
            || url.starts_with("http://127.0.0.1:")
            || url.starts_with("http://localhost:")
            || url.starts_with("http://[::1]:"))
            || url.contains(['@', '?', '#'])
            || url.chars().any(char::is_whitespace)
    }) || token_env.is_empty()
        || token_env.len() > 128
        || !token_env
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("mcp.config.url_invalid".into());
    }
    let server = if let Some(url) = endpoint {
        json!({"type":"http","url":url,"headers":{"Authorization":format!("Bearer ${{{token_env}}}")}})
    } else {
        json!({"command":executable,"args":arguments})
    };
    let json = json!({"mcpServers":{"aurarafi":server}});
    let toml = if let Some(url) = endpoint {
        format!("[mcp_servers.aurarafi]\nurl = {}\nbearer_token_env_var = {}\nstartup_timeout_sec = 30\ntool_timeout_sec = 180\n",serde_json::to_string(url).map_err(|e|e.to_string())?,serde_json::to_string(token_env).map_err(|e|e.to_string())?)
    } else {
        format!("[mcp_servers.aurarafi]\ncommand = {}\nargs = {}\nstartup_timeout_sec = 30\ntool_timeout_sec = 180\n",
        serde_json::to_string(&executable).map_err(|e|e.to_string())?,serde_json::to_string(&arguments).map_err(|e|e.to_string())?)
    };
    match options.value("format").unwrap_or("json") {
        "json"=>println!("{}",serde_json::to_string_pretty(&json).map_err(|e|e.to_string())?),
        "toml"=>print!("{toml}"),
        "bundle"=>println!("{}",serde_json::to_string_pretty(&json!({"json":json,"toml":toml,"transport":if endpoint.is_some(){"http"}else{"stdio"},"configuration_written":false})).map_err(|e|e.to_string())?),
        "servers-json"=>{let mut server=server.clone();if endpoint.is_none(){server["type"]=json!("stdio");}println!("{}",serde_json::to_string_pretty(&json!({"servers":{"aurarafi":server}})).map_err(|e|e.to_string())?);},
        _=>return Err("mcp.config.format_invalid".into()),
    }
    Ok(())
}

pub(super) fn run_http_bridge(options: &Options) -> CliResult<()> {
    use std::{io::Write, process::Command};
    struct Temporary(std::path::PathBuf);
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0.join("bridge.py"));
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("raf-mcp-http-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let temporary = Temporary(directory);
    let script = temporary.0.join("bridge.py");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&script)
        .map_err(|e| e.to_string())?;
    file.write_all(include_bytes!("../../assets/mcp_http_bridge.py"))
        .map_err(|e| e.to_string())?;
    drop(file);
    let mut command = Command::new(options.value("python").unwrap_or("python"));
    command
        .arg(&script)
        .arg("--raf")
        .arg(std::env::current_exe().map_err(|e| e.to_string())?);
    for key in ["host", "port", "token-env"] {
        if let Some(value) = options.value(key) {
            command.arg(format!("--{key}")).arg(value);
        }
    }
    if let Some(origins) = options.value("origin") {
        for origin in origins.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            command.arg("--origin").arg(origin);
        }
    }
    if let Some(project) = options.value("attach").or_else(|| options.value("project")) {
        command.arg("--attach").arg(project);
    }
    if options.has("launch") {
        command.arg("--launch");
    }
    let result = command.status().map_err(|_| "mcp.http.python_missing")?;
    if result.success() {
        Ok(())
    } else {
        Err("mcp.http.bridge_failed".into())
    }
}
