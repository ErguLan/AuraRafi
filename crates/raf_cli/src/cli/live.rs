//! Live attached-editor commands for collaboration, validation, capture,
//! runtime control and batch plans.

use crate::attached::AttachedClient;
use crate::cli::args::{
    apply_cli_controls, budget_from_options, named_command_request, observation_command_request,
    parse_collab_context, Options, OutputFormat,
};
use crate::cli::output::clean_path_string;
use crate::cli::CliResult;
use crate::discovery;
use raf_core::{CommandEndpoint, CommandSource, EngineCommandRequest, EngineCommandResponse};
use serde_json::{json, Map, Value};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn parse_u64_option(options: &Options, name: &str) -> CliResult<Option<u64>> {
    options
        .value(name)
        .map(|raw| {
            raw.trim()
                .parse::<u64>()
                .map_err(|_| format!("--{name} must be an unsigned integer."))
        })
        .transpose()
}

fn response_error(response: &EngineCommandResponse) -> String {
    let lines: Vec<&str> = response
        .lines
        .iter()
        .map(String::as_str)
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        response.title.clone()
    } else {
        lines.join(" ")
    }
}

// ---------------------------------------------------------------------------
// Agent commands
// ---------------------------------------------------------------------------

pub(super) fn execute_agent_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let subcommand = options
        .positionals
        .get(2)
        .map(String::as_str)
        .unwrap_or("status");
    match subcommand {
        "register" => {
            let request = agent_register_request(options)?;
            Ok(client.execute_without_context(request))
        }
        "status" => {
            let mut params = Map::new();
            params.insert("all".to_string(), json!(options.has("all")));
            Ok(client.execute(EngineCommandRequest::new(
                "agent.status",
                Value::Object(params),
                CommandSource::Cli,
            )))
        }
        "heartbeat" => Ok(client.execute(EngineCommandRequest::new(
            "agent.heartbeat",
            json!({}),
            CommandSource::Cli,
        ))),
        "history" => {
            let target = non_empty(options.value("target"));
            let limit = parse_u64_option(options, "limit")?;
            let mut params = Map::new();
            if let Some(target) = target {
                params.insert("agent_id".to_string(), json!(target.clone()));
                if let Some(limit) = limit {
                    params.insert("limit".to_string(), json!(limit));
                }
                let mut request = EngineCommandRequest::new(
                    "agent.history",
                    Value::Object(params),
                    CommandSource::Cli,
                );
                request.agent_id = Some(target);
                return Ok(client.execute(request));
            }
            if let Some(limit) = limit {
                params.insert("limit".to_string(), json!(limit));
            }
            Ok(client.execute(EngineCommandRequest::new(
                "agent.history",
                Value::Object(params),
                CommandSource::Cli,
            )))
        }
        "undo" => Ok(client.execute(EngineCommandRequest::new(
            "agent.undo",
            json!({}),
            CommandSource::Cli,
        ))),
        "cursors" => {
            let action = options
                .positionals
                .get(3)
                .map(String::as_str)
                .unwrap_or("status");
            let params = match action {
                "enable" | "on" | "true" => json!({"enabled": true}),
                "disable" | "off" | "false" => json!({"enabled": false}),
                "status" => json!({}),
                other => {
                    return Err(format!(
                        "Unknown agent cursors action: {other}. Use enable, disable or status."
                    ))
                }
            };
            Ok(client.execute(EngineCommandRequest::new(
                "agent.cursors",
                params,
                CommandSource::Cli,
            )))
        }
        other => Err(format!(
            "Unknown agent command: {other}. Use register, status, heartbeat, history, undo or cursors."
        )),
    }
}

fn agent_register_request(options: &Options) -> CliResult<EngineCommandRequest> {
    let explicit_id =
        non_empty(options.value("id")).or_else(|| non_empty(options.value("agent")));
    let name = non_empty(options.value("name"));
    let role = non_empty(options.value("role"));
    let lane = non_empty(options.value("lane")).or_else(|| {
        std::env::var("RAF_AGENT_LANE")
            .ok()
            .and_then(|value| non_empty(Some(&value)))
    });
    let harness = non_empty(options.value("harness")).unwrap_or_else(|| "cli".to_string());
    let mut params = Map::new();
    if let Some(id) = &explicit_id {
        params.insert("id".to_string(), json!(id));
    }
    if let Some(name) = name {
        params.insert("name".to_string(), json!(name));
    }
    if let Some(role) = role {
        params.insert("role".to_string(), json!(role));
    }
    params.insert("harness".to_string(), json!(harness));
    if let Some(lane) = &lane {
        params.insert("lane".to_string(), json!(lane));
    }
    let mut request =
        EngineCommandRequest::new("agent.register", Value::Object(params), CommandSource::Cli);
    // The attached editor resolves agent.register identity from request.agent_id
    // (or params.agent_id). Only explicit --id/--agent is forwarded here; an
    // omitted ID is generated by the editor.
    request.agent_id = explicit_id;
    request.lane = lane;
    Ok(request)
}

// ---------------------------------------------------------------------------
// Lease commands
// ---------------------------------------------------------------------------

pub(super) fn execute_lease_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let subcommand = options
        .positionals
        .get(2)
        .map(String::as_str)
        .unwrap_or("");
    match subcommand {
        "acquire" => {
            let resource = non_empty(options.positionals.get(3).map(String::as_str)).ok_or_else(
                || {
                    "raf lease acquire requires a resource such as scene:Main:* or asset:assets/textures."
                        .to_string()
                },
            )?;
            let mut params = Map::new();
            params.insert("resource".to_string(), json!(resource));
            if let Some(mode) = lease_mode(options)? {
                params.insert("mode".to_string(), json!(mode));
            }
            if let Some(ttl_ms) = parse_u64_option(options, "ttl-ms")? {
                params.insert("ttl_ms".to_string(), json!(ttl_ms));
            }
            if let Some(reason) = non_empty(options.value("reason")) {
                params.insert("reason".to_string(), json!(reason));
            }
            if let Some(lane) = non_empty(options.value("lane")) {
                params.insert("lane".to_string(), json!(lane));
            }
            Ok(client.execute(EngineCommandRequest::new(
                "lease.acquire",
                Value::Object(params),
                CommandSource::Cli,
            )))
        }
        "renew" => {
            let mut params = lease_target_params(options, "renew")?;
            if let Some(ttl_ms) = parse_u64_option(options, "ttl-ms")? {
                params.insert("ttl_ms".to_string(), json!(ttl_ms));
            }
            Ok(client.execute(EngineCommandRequest::new(
                "lease.renew",
                Value::Object(params),
                CommandSource::Cli,
            )))
        }
        "release" => {
            let params = if options.has("all") {
                let mut params = Map::new();
                params.insert("all".to_string(), json!(true));
                params
            } else {
                lease_target_params(options, "release")?
            };
            Ok(client.execute(EngineCommandRequest::new(
                "lease.release",
                Value::Object(params),
                CommandSource::Cli,
            )))
        }
        "list" => {
            let mut params = Map::new();
            if let Some(agent) = non_empty(options.value("agent")) {
                params.insert("agent_id".to_string(), json!(agent));
            }
            Ok(client.execute(EngineCommandRequest::new(
                "lease.list",
                Value::Object(params),
                CommandSource::Cli,
            )))
        }
        other => Err(format!(
            "Unknown lease command: {other}. Use acquire, renew, release or list."
        )),
    }
}

fn lease_mode(options: &Options) -> CliResult<Option<String>> {
    let Some(raw) = options.value("mode") else {
        return Ok(None);
    };
    let mode = match raw.trim().to_ascii_lowercase().as_str() {
        "write" | "exclusive" => "write",
        "read" | "shared" => "read",
        other => {
            return Err(format!(
                "raf lease --mode must be write or read (got '{other}')."
            ))
        }
    };
    Ok(Some(mode.to_string()))
}

fn lease_target_params(options: &Options, action: &str) -> CliResult<Map<String, Value>> {
    let positional = non_empty(options.positionals.get(3).map(String::as_str));
    let token = non_empty(options.value("token"));
    let mut params = Map::new();
    if let Some(token) = token {
        params.insert("token".to_string(), json!(token));
        return Ok(params);
    }
    let Some(target) = positional else {
        return Err(format!(
            "raf lease {action} requires a lease token or resource (or --all for release)."
        ));
    };
    if target.starts_with("lease-") {
        params.insert("token".to_string(), json!(target));
    } else {
        params.insert("resource".to_string(), json!(target));
    }
    Ok(params)
}

// ---------------------------------------------------------------------------
// Journal, collab status and watch
// ---------------------------------------------------------------------------

pub(super) fn execute_journal_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let subcommand = options
        .positionals
        .get(2)
        .map(String::as_str)
        .unwrap_or("tail");
    if subcommand != "tail" {
        return Err(format!(
            "Unknown journal command: {subcommand}. Use tail."
        ));
    }
    let mut params = Map::new();
    if let Some(since) = parse_u64_option(options, "since")? {
        params.insert("since".to_string(), json!(since));
    }
    if let Some(limit) = parse_u64_option(options, "limit")? {
        params.insert("limit".to_string(), json!(limit));
    }
    if let Some(filter) = non_empty(options.value("filter-agent")) {
        params.insert("agent".to_string(), json!(filter));
    }
    Ok(client.execute(EngineCommandRequest::new(
        "journal.tail",
        Value::Object(params),
        CommandSource::Cli,
    )))
}

pub(super) fn execute_collab_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let subcommand = options.positionals.get(2).map(String::as_str);
    match subcommand {
        Some("status") | None => Ok(client.execute(EngineCommandRequest::new(
            "collab.status",
            json!({}),
            CommandSource::Cli,
        ))),
        Some(other) => Err(format!(
            "Unknown collab command: {other}. Use status."
        )),
    }
}

pub(super) fn run_watch_cli(client: &mut AttachedClient, options: &Options) -> CliResult<()> {
    let interval_ms = match parse_u64_option(options, "interval-ms")? {
        Some(ms) if ms > 0 => ms,
        Some(_) => return Err("raf watch --interval-ms must be a positive integer.".to_string()),
        None => 300,
    };
    let count = match parse_u64_option(options, "count")? {
        Some(count) if count > 0 => Some(count),
        Some(_) => return Err("raf watch --count must be a positive integer.".to_string()),
        None => None,
    };
    let seconds = match options.value("seconds") {
        Some(raw) => {
            let value = raw
                .trim()
                .parse::<f64>()
                .map_err(|_| "raf watch --seconds must be a non-negative number.".to_string())?;
            if !value.is_finite() || value < 0.0 {
                return Err("raf watch --seconds must be a non-negative number.".to_string());
            }
            value
        }
        None => 30.0,
    };
    let filter = non_empty(options.value("filter-agent"));
    let mut since = match parse_u64_option(options, "since")? {
        Some(since) => since,
        None => {
            let init = client.execute(EngineCommandRequest::new(
                "journal.tail",
                json!({"limit": 1}),
                CommandSource::Cli,
            ));
            if !init.ok {
                return Err(format!(
                    "raf watch could not initialize the journal sequence: {}",
                    response_error(&init)
                ));
            }
            init.data
                .get("latest_seq")
                .and_then(Value::as_u64)
                .or_else(|| {
                    init.data
                        .get("entries")
                        .and_then(Value::as_array)
                        .and_then(|entries| entries.last())
                        .and_then(|entry| entry.get("seq"))
                        .and_then(Value::as_u64)
                })
                .unwrap_or(0)
        }
    };
    let deadline = if seconds == 0.0 {
        None
    } else {
        Some(Instant::now() + Duration::from_secs_f64(seconds))
    };
    let interval = Duration::from_millis(interval_ms);
    let mut printed = 0_u64;

    loop {
        if count.is_some_and(|limit| printed >= limit) {
            break;
        }
        if deadline
            .as_ref()
            .is_some_and(|deadline| Instant::now() >= *deadline)
        {
            break;
        }
        let mut params = Map::new();
        params.insert("since".to_string(), json!(since));
        params.insert("limit".to_string(), json!(200));
        if let Some(filter) = &filter {
            params.insert("agent".to_string(), json!(filter));
        }
        let response = client.execute(EngineCommandRequest::new(
            "journal.tail",
            Value::Object(params),
            CommandSource::Cli,
        ));
        if !response.ok {
            return Err(format!(
                "raf watch journal.tail failed: {}",
                response_error(&response)
            ));
        }
        // A restarted editor starts a fresh hub/journal sequence. Rebase the
        // cursor instead of waiting forever for seq numbers above the old one.
        if let Some(latest_seq) = response.data.get("latest_seq").and_then(Value::as_u64) {
            if latest_seq < since {
                since = latest_seq;
            }
        }
        if let Some(entries) = response.data.get("entries").and_then(Value::as_array) {
            for entry in entries {
                if count.is_some_and(|limit| printed >= limit) {
                    break;
                }
                write_json_line_flushed(entry)?;
                printed += 1;
                if let Some(seq) = entry.get("seq").and_then(Value::as_u64) {
                    if seq > since {
                        since = seq;
                    }
                }
            }
        }
        if count.is_some_and(|limit| printed >= limit) {
            break;
        }
        let mut sleep_for = interval;
        if let Some(deadline) = deadline.as_ref() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if remaining < sleep_for {
                sleep_for = remaining;
            }
        }
        if !sleep_for.is_zero() {
            std::thread::sleep(sleep_for);
        }
    }
    Ok(())
}

fn write_json_line_flushed(value: &Value) -> CliResult<()> {
    let line = serde_json::to_string(value).map_err(|error| error.to_string())?;
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    writeln!(handle, "{line}").map_err(|error| format!("stdout write: {error}"))?;
    handle
        .flush()
        .map_err(|error| format!("stdout flush: {error}"))
}

// ---------------------------------------------------------------------------
// Batch plans
// ---------------------------------------------------------------------------

const MAX_BATCH_PLAN_BYTES: u64 = 8 * 1024 * 1024;

pub(super) fn execute_batch_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let source = options.positionals.get(2).map(String::as_str).ok_or_else(|| {
        "raf batch requires a plan file path, @file or -.".to_string()
    })?;
    let raw = read_plan_source(source)?;
    let plan: Value = serde_json::from_str(&raw)
        .map_err(|error| format!("Invalid batch plan JSON: {error}"))?;
    let object = plan
        .as_object()
        .ok_or_else(|| "Batch plan must be a JSON object.".to_string())?;
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "operations" | "resources" | "expected_revision" | "dry_run"
        ) {
            return Err(format!("Unknown batch plan key: {key}."));
        }
    }
    let operations_value = object
        .get("operations")
        .ok_or_else(|| "Batch plan requires an operations array.".to_string())?;
    let operations = operations_value
        .as_array()
        .ok_or_else(|| "Batch plan operations must be an array.".to_string())?;
    if operations.is_empty() || operations.len() > 512 {
        return Err("Batch plan operations must contain between 1 and 512 operations.".to_string());
    }
    let mut normalized_operations = Vec::with_capacity(operations.len());
    for (index, operation) in operations.iter().enumerate() {
        let op_object = operation.as_object().ok_or_else(|| {
            format!("Batch operation {} must be a JSON object.", index + 1)
        })?;
        for key in op_object.keys() {
            if !matches!(key.as_str(), "name" | "params") {
                return Err(format!(
                    "Unknown key '{key}' in batch operation {}.",
                    index + 1
                ));
            }
        }
        let name = op_object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                format!(
                    "Batch operation {} requires a non-empty string name.",
                    index + 1
                )
            })?;
        let params = op_object.get("params").ok_or_else(|| {
            format!("Batch operation {} requires an object params field.", index + 1)
        })?;
        if !params.is_object() {
            return Err(format!(
                "Batch operation {} params must be a JSON object.",
                index + 1
            ));
        }
        normalized_operations.push(json!({"name": name, "params": params.clone()}));
    }

    let mut resources: Vec<String> = Vec::new();
    if let Some(value) = object.get("resources") {
        let list = value
            .as_array()
            .ok_or_else(|| "Batch plan resources must be an array of strings.".to_string())?;
        for item in list {
            let raw = item
                .as_str()
                .ok_or_else(|| "Batch plan resources must be an array of strings.".to_string())?;
            let resource = validate_resource_flag(raw, "Batch plan resources")?;
            if !resources.contains(&resource) {
                resources.push(resource);
            }
        }
    }
    for raw in options.values("resource") {
        let resource = validate_resource_flag(raw, "--resource")?;
        if !resources.contains(&resource) {
            resources.push(resource);
        }
    }

    let mut expected_revision = match object.get("expected_revision") {
        Some(value) => Some(value.as_u64().ok_or_else(|| {
            "Batch plan expected_revision must be a non-negative integer.".to_string()
        })?),
        None => None,
    };
    if let Some(raw) = options.value("expected-revision") {
        expected_revision = Some(
            raw.trim()
                .parse::<u64>()
                .map_err(|_| "--expected-revision must be an integer.".to_string())?,
        );
    }
    let plan_dry_run = match object.get("dry_run") {
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "Batch plan dry_run must be a boolean.".to_string())?,
        None => false,
    };
    let dry_run = options.has("dry-run") || plan_dry_run;
    let confirm = options.has("confirm");
    if !dry_run && !confirm {
        return Err(
            "raf batch mutates the scene; pass --confirm to apply or --dry-run to preview."
                .to_string(),
        );
    }

    let mut request = EngineCommandRequest::new(
        "game.batch",
        json!({"operations": normalized_operations}),
        CommandSource::Cli,
    );
    request.confirm = confirm;
    request.dry_run = dry_run;
    request.expected_revision = expected_revision;
    request.idempotency_key = options.value("idempotency-key").map(str::to_string);
    request.budget = budget_from_options(options)?;
    request.resources = resources;
    Ok(client.execute(request))
}

fn validate_resource_flag(raw: &str, flag: &str) -> CliResult<String> {
    let resource = raw.trim();
    if resource.is_empty() {
        return Err(format!("{flag} cannot be empty."));
    }
    if resource.len() > 512 {
        return Err(format!("{flag} exceeds 512 characters."));
    }
    if resource.chars().any(|character| character.is_control()) {
        return Err(format!("{flag} contains control characters."));
    }
    Ok(resource.to_string())
}

fn read_plan_source(source: &str) -> CliResult<String> {
    if source == "-" {
        let mut text = String::new();
        io::stdin()
            .lock()
            .take(MAX_BATCH_PLAN_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|error| format!("Read batch plan from stdin: {error}"))?;
        if text.len() as u64 > MAX_BATCH_PLAN_BYTES {
            return Err(format!(
                "Batch plan from stdin exceeds the {} byte safety limit.",
                MAX_BATCH_PLAN_BYTES
            ));
        }
        return Ok(text);
    }
    if source.trim_start().starts_with('{') {
        if source.len() as u64 > MAX_BATCH_PLAN_BYTES {
            return Err("Inline batch plan exceeds the 8 MiB safety limit.".to_string());
        }
        return Ok(source.to_string());
    }
    let path = source.strip_prefix('@').unwrap_or(source);
    if path.is_empty() {
        return Err("raf batch @file requires a plan file path.".to_string());
    }
    let file = Path::new(path);
    let metadata = std::fs::metadata(file)
        .map_err(|error| format!("Read batch plan {}: {error}", file.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "Batch plan path is not a file: {}",
            file.display()
        ));
    }
    if metadata.len() > MAX_BATCH_PLAN_BYTES {
        return Err(format!(
            "Batch plan {} exceeds the {} byte safety limit.",
            file.display(),
            MAX_BATCH_PLAN_BYTES
        ));
    }
    let mut text = String::new();
    std::fs::File::open(file)
        .and_then(|file| file.take(MAX_BATCH_PLAN_BYTES + 1).read_to_string(&mut text))
        .map_err(|error| format!("Read batch plan {}: {error}", file.display()))?;
    if text.len() as u64 > MAX_BATCH_PLAN_BYTES {
        return Err(format!(
            "Batch plan {} exceeds the {} byte safety limit.",
            file.display(),
            MAX_BATCH_PLAN_BYTES
        ));
    }
    Ok(text)
}

// ---------------------------------------------------------------------------
// Validation convenience
// ---------------------------------------------------------------------------

pub(super) fn run_validate_cli(
    client: &mut AttachedClient,
    options: &Options,
    format: OutputFormat,
) -> CliResult<()> {
    let check_all = options.has("all") || (!options.has("scripts") && !options.has("assets"));
    let check_scripts = check_all || options.has("scripts");
    let check_assets = check_all || options.has("assets");

    let health = client.execute(EngineCommandRequest::new(
        "project.health",
        json!({}),
        CommandSource::Cli,
    ));
    let missing_assets = health
        .data
        .get("missing_assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let missing_scripts = health
        .data
        .get("missing_scripts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut checked = 0_u64;
    let mut ready = 0_u64;
    let mut failed_scripts: Vec<Value> = Vec::new();
    let mut scripts_truncated = false;
    if check_scripts {
        let (files, truncated) = enumerate_scripts(client.project_path(), 500)?;
        scripts_truncated = truncated;
        for file in files {
            let response = client.execute(EngineCommandRequest::new(
                "script.validate",
                json!({"file": file}),
                CommandSource::Cli,
            ));
            checked += 1;
            let status = response
                .data
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let is_ready = response.ok && status == "ready";
            if is_ready {
                ready += 1;
            } else {
                let error = response
                    .data
                    .get("syntax_error")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        let lines: Vec<String> = response
                            .lines
                            .iter()
                            .filter(|line| !line.trim().is_empty())
                            .cloned()
                            .collect();
                        if !lines.is_empty() {
                            Some(lines.join(" "))
                        } else if !response.ok {
                            Some(response.title.clone())
                        } else {
                            None
                        }
                    });
                let status_label = if status.is_empty() {
                    if response.ok {
                        "unknown"
                    } else {
                        "error"
                    }
                } else {
                    status.as_str()
                };
                failed_scripts.push(json!({
                    "file": file,
                    "status": status_label,
                    "error": error,
                }));
            }
        }
    }

    let mut catalog_summary = Value::Null;
    let mut warnings: Vec<String> = health.warnings.clone();
    if check_assets {
        let catalog = client.execute(EngineCommandRequest::new(
            "assets.catalog",
            json!({"query": ""}),
            CommandSource::Cli,
        ));
        let total = catalog.data.get("total").and_then(Value::as_u64);
        let returned = catalog
            .data
            .get("returned")
            .and_then(Value::as_u64)
            .or_else(|| {
                catalog
                    .data
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|items| items.len() as u64)
            });
        let catalog_error = (!catalog.ok).then(|| response_error(&catalog));
        warnings.extend(catalog.warnings.iter().cloned());
        catalog_summary = json!({
            "ok": catalog.ok,
            "total": total,
            "returned": returned,
            "error": catalog_error,
            "warnings": catalog.warnings,
        });
    }

    let mut failure_lines: Vec<String> = Vec::new();
    for failed in &failed_scripts {
        let file = failed
            .get("file")
            .and_then(Value::as_str)
            .unwrap_or("<unknown>");
        let status = failed
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("not ready");
        let error = failed
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("");
        if error.is_empty() {
            failure_lines.push(format!("script {file}: {status}"));
        } else {
            failure_lines.push(format!("script {file}: {status}: {error}"));
        }
    }
    for item in &missing_assets {
        let asset = item
            .get("asset")
            .and_then(Value::as_str)
            .unwrap_or("<unknown asset>");
        let entity = item
            .get("entity")
            .map(|value| value.to_string())
            .unwrap_or_else(|| "scene".to_string());
        failure_lines.push(format!("missing asset {asset} (referenced by {entity})"));
    }
    for item in &missing_scripts {
        let script = item
            .get("script")
            .and_then(Value::as_str)
            .unwrap_or("<unknown script>");
        let entity = item
            .get("entity")
            .map(|value| value.to_string())
            .unwrap_or_else(|| "scene".to_string());
        failure_lines.push(format!("missing script {script} (referenced by {entity})"));
    }
    if let Some(error) = catalog_summary.get("error").and_then(Value::as_str) {
        failure_lines.push(format!("assets catalog: {error}"));
    }
    let missing_fail = !missing_assets.is_empty() || !missing_scripts.is_empty();
    let scripts_fail = !failed_scripts.is_empty();
    let catalog_fail = catalog_summary
        .get("ok")
        .and_then(Value::as_bool)
        .is_some_and(|ok| !ok)
        && check_assets;
    let health_has_data = health.data.is_object();
    let health_ok = health.ok && health_has_data;
    if !health_ok && failure_lines.is_empty() {
        failure_lines.push(format!("project health: {}", response_error(&health)));
    }
    let ok = health_ok && !scripts_fail && !missing_fail && !catalog_fail;

    let payload = json!({
        "ok": ok,
        "title": "Project validation",
        "project_path": clean_path_string(client.project_path()),
        "scope": {"scripts": check_scripts, "assets": check_assets},
        "checked": checked,
        "ready": ready,
        "failed": failed_scripts.clone(),
        "missing_assets": missing_assets.clone(),
        "missing_scripts": missing_scripts.clone(),
        "scripts": {
            "checked": checked,
            "ready": ready,
            "failed": failed_scripts,
            "truncated": scripts_truncated,
            "limit": 500,
        },
        "assets": {
            "missing_assets": missing_assets,
            "missing_scripts": missing_scripts,
            "catalog": catalog_summary,
        },
        "health": health.data,
        "failures": failure_lines.clone(),
        "warnings": warnings.clone(),
    });

    match format {
        OutputFormat::Human => {
            println!("Project validation");
            println!(
                "- Scripts: {checked} checked, {ready} ready, {} failed.",
                payload["failed"].as_array().map(Vec::len).unwrap_or(0)
            );
            if scripts_truncated {
                println!("- Script scan truncated at 500 .rhai files.");
            }
            println!("- Missing assets: {}", payload["missing_assets"].as_array().map(Vec::len).unwrap_or(0));
            println!("- Missing scripts: {}", payload["missing_scripts"].as_array().map(Vec::len).unwrap_or(0));
            if let Some(total) = payload.pointer("/assets/catalog/total").and_then(Value::as_u64) {
                println!("- Asset catalog: {total} asset(s).");
            }
            for failure in &failure_lines {
                println!("- {failure}");
            }
            for warning in &warnings {
                println!("- warning: {warning}");
            }
            println!("Result: {}", if ok { "ok" } else { "failed" });
        }
        OutputFormat::Json | OutputFormat::Ndjson => {
            println!(
                "{}",
                serde_json::to_string(&payload).map_err(|error| error.to_string())?
            );
        }
    }
    if ok {
        Ok(())
    } else {
        Err(format!(
            "Project validation failed: {}",
            failure_lines
                .first()
                .cloned()
                .unwrap_or_else(|| "project health reported issues".to_string())
        ))
    }
}

fn enumerate_scripts(root: &Path, limit: usize) -> CliResult<(Vec<String>, bool)> {
    let assets_root = root.join("assets");
    let scripts_root = assets_root.join("scripts");
    let mut files = Vec::new();
    let mut truncated = false;
    if scripts_root.is_dir() {
        collect_rhai_files(
            &scripts_root,
            &assets_root,
            &mut files,
            &mut truncated,
            limit,
            0,
        );
    }
    files.sort();
    Ok((files, truncated))
}

fn collect_rhai_files(
    current: &Path,
    assets_root: &Path,
    files: &mut Vec<String>,
    truncated: &mut bool,
    limit: usize,
    depth: u8,
) {
    if *truncated || depth > 24 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(current) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if *truncated {
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_rhai_files(
                &entry.path(),
                assets_root,
                files,
                truncated,
                limit,
                depth.saturating_add(1),
            );
        } else if kind.is_file() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rhai"))
            {
                if files.len() >= limit {
                    *truncated = true;
                    return;
                }
                let relative = path
                    .strip_prefix(assets_root)
                    .unwrap_or(path.as_path())
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push(relative);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Capture and runtime
// ---------------------------------------------------------------------------

pub(super) fn execute_capture_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let subcommand = options
        .positionals
        .get(2)
        .map(String::as_str)
        .unwrap_or("");
    match subcommand {
        "runtime" => {
            let mut request = EngineCommandRequest::new(
                "runtime.capture",
                runtime_capture_params(options)?,
                CommandSource::Cli,
            );
            apply_cli_controls(&mut request, options, false)?;
            Ok(client.execute(request))
        }
        "viewport" => {
            let fallback = match non_empty(options.value("preset")) {
                Some(preset) => json!({"preset": preset}),
                None => json!({}),
            };
            let request = observation_command_request(options, "viewport.capture", fallback)?;
            Ok(client.execute(request))
        }
        other => Err(format!(
            "Unknown capture command: {other}. Use runtime or viewport."
        )),
    }
}

fn runtime_capture_params(options: &Options) -> CliResult<Value> {
    let mut params = Map::new();
    if let Some(label) = non_empty(options.value("label")) {
        params.insert("label".to_string(), json!(label));
    }
    for (flag, key) in [
        ("frames", "frames"),
        ("width", "width"),
        ("height", "height"),
        ("fixed-hz", "fixed_hz"),
        ("timeout-seconds", "timeout_seconds"),
        ("entity-limit", "entity_limit"),
        ("variable-limit", "variable_limit"),
    ] {
        if let Some(value) = parse_u64_option(options, flag)? {
            params.insert(key.to_string(), json!(value));
        }
    }
    if let Some(size) = non_empty(options.value("size")) {
        params.insert("size".to_string(), json!(size));
    }
    if let Some(raw) = options.value("input") {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("raf capture runtime --input cannot be empty.".to_string());
        }
        if let Some(path) = trimmed.strip_prefix('@') {
            let path = path.trim();
            if path.is_empty() {
                return Err(
                    "raf capture runtime --input @file requires a project-relative file path."
                        .to_string(),
                );
            }
            params.insert("input".to_string(), json!(path.replace('\\', "/")));
        } else if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            params.insert("input".to_string(), value);
        } else {
            params.insert(
                "input".to_string(),
                json!(trimmed.replace('\\', "/")),
            );
        }
    }
    if let Some(out) = non_empty(options.value("out")) {
        params.insert("out".to_string(), json!(out.replace('\\', "/")));
    }
    if let Some(session) = non_empty(options.value("session")) {
        params.insert("session".to_string(), json!(session));
    }
    if let Some(detail) = non_empty(options.value("detail")) {
        params.insert("detail".to_string(), json!(detail));
    }
    if let Some(query) = non_empty(options.value("query")) {
        params.insert("query".to_string(), json!(query));
    }
    if let Some(entity) = non_empty(options.value("entity")) {
        params.insert("entity".to_string(), json!(entity));
    }
    Ok(Value::Object(params))
}

pub(super) fn execute_runtime_cli(
    client: &mut AttachedClient,
    options: &Options,
) -> CliResult<EngineCommandResponse> {
    let action = options
        .positionals
        .get(2)
        .map(String::as_str)
        .unwrap_or("state");
    match action {
        "state" => {
            let mut params = serde_json::Map::new();
            if let Some(detail) = non_empty(options.value("detail")) {
                params.insert("detail".to_string(), json!(detail));
            }
            if let Some(query) = non_empty(options.value("query")) {
                params.insert("query".to_string(), json!(query));
            }
            let request =
                observation_command_request(options, "runtime.state", Value::Object(params))?;
            Ok(client.execute(request))
        }
        "capture" => {
            let mut request = EngineCommandRequest::new(
                "runtime.capture",
                runtime_capture_params(options)?,
                CommandSource::Cli,
            );
            apply_cli_controls(&mut request, options, false)?;
            Ok(client.execute(request))
        }
        "play" | "pause" | "resume" | "step" | "stop" => {
            if !options.has("confirm") {
                return Err(format!(
                    "raf runtime {action} changes runtime execution; pass --confirm."
                ));
            }
            let name = format!("runtime.{action}");
            let request = named_command_request(options, &name, false)?;
            Ok(client.execute(request))
        }
        other => Err(format!(
            "Unknown runtime command: {other}. Use state, play, pause, resume, step or stop."
        )),
    }
}

// ---------------------------------------------------------------------------
// Concurrency doctor
// ---------------------------------------------------------------------------

pub(super) fn run_doctor_concurrency(
    options: &Options,
    format: OutputFormat,
) -> CliResult<()> {
    let context = parse_collab_context(options)?;
    let project_path = match options.path("project") {
        Some(path) => path,
        None => match discovery::pick_single_live(None) {
            Ok(editor) => editor.project_path,
            Err(error) => return concurrency_unavailable(format, &error),
        },
    };
    let mut client = match AttachedClient::connect(&project_path, "raf-cli") {
        Ok(client) => client,
        Err(error) => return concurrency_unavailable(format, &error),
    };
    client.set_collab_context(context);
    let probes = [
        ("collab.status", json!({})),
        ("lease.list", json!({})),
        ("journal.tail", json!({"limit": 1})),
        ("agent.status", json!({})),
    ];
    let mut checks = Vec::new();
    let mut responses = Map::new();
    let mut ok = true;
    for (name, params) in probes {
        let response = client.execute_without_context(EngineCommandRequest::new(
            name,
            params,
            CommandSource::Cli,
        ));
        let passed = response.ok;
        if !passed {
            ok = false;
        }
        let error = (!passed).then(|| response_error(&response));
        let lines = response.lines.clone();
        let warnings = response.warnings.clone();
        checks.push(json!({
            "name": name,
            "ok": passed,
            "error": error,
            "lines": lines,
            "warnings": warnings,
        }));
        responses.insert(name.to_string(), response.data);
    }
    let collab = responses.get("collab.status").cloned().unwrap_or(Value::Null);
    let leases = responses.get("lease.list").cloned().unwrap_or(Value::Null);
    let journal = responses.get("journal.tail").cloned().unwrap_or(Value::Null);
    let agents = responses.get("agent.status").cloned().unwrap_or(Value::Null);
    let active_agents = agents
        .get("active_count")
        .and_then(Value::as_u64)
        .or_else(|| {
            collab
                .get("active_agents")
                .and_then(Value::as_array)
                .map(|items| items.len() as u64)
        })
        .unwrap_or(0);
    let leases_count = leases.get("count").and_then(Value::as_u64).unwrap_or(0);
    let latest_seq = journal
        .get("latest_seq")
        .and_then(Value::as_u64)
        .or_else(|| collab.get("latest_seq").and_then(Value::as_u64))
        .unwrap_or(0);
    let overlay_enabled = collab
        .get("overlay_enabled")
        .cloned()
        .unwrap_or(Value::Null);
    let payload = json!({
        "ok": ok,
        "title": "Concurrency doctor",
        "attached": true,
        "project_path": clean_path_string(client.project_path()),
        "checks": checks,
        "collab": collab,
        "leases": leases,
        "journal": journal,
        "agents": agents,
        "concurrency": {
            "active_agents": active_agents,
            "leases": leases_count,
            "latest_seq": latest_seq,
            "overlay_enabled": overlay_enabled,
        },
    });
    match format {
        OutputFormat::Json | OutputFormat::Ndjson => {
            println!(
                "{}",
                serde_json::to_string(&payload).map_err(|error| error.to_string())?
            );
        }
        OutputFormat::Human => {
            println!("Concurrency doctor");
            if let Some(checks) = payload.get("checks").and_then(Value::as_array) {
                for check in checks {
                    let name = check.get("name").and_then(Value::as_str).unwrap_or("check");
                    let passed = check.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    if passed {
                        println!("- {name}: ok");
                    } else {
                        let error = check
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("failed");
                        println!("- {name}: failed ({error})");
                    }
                }
            }
            println!("- active agents: {active_agents}");
            println!("- active leases: {leases_count}");
            println!("- latest journal seq: {latest_seq}");
            println!("- Result: {}", if ok { "ok" } else { "failed" });
        }
    }
    if ok {
        Ok(())
    } else {
        Err("Concurrency doctor reported failed checks.".to_string())
    }
}

fn concurrency_unavailable(format: OutputFormat, error: &str) -> CliResult<()> {
    let message = format!(
        "raf doctor --concurrency requires a live attached editor: {error}"
    );
    let payload = json!({
        "ok": false,
        "error": "concurrency_unsupported",
        "title": "Concurrency doctor unavailable",
        "attached": false,
        "required": "live_attached_editor",
        "message": message.clone(),
        "checks": [],
    });
    match format {
        OutputFormat::Json | OutputFormat::Ndjson => {
            println!(
                "{}",
                serde_json::to_string(&payload).map_err(|error| error.to_string())?
            );
        }
        OutputFormat::Human => {
            println!("Concurrency doctor unavailable");
            println!("- {message}");
        }
    }
    Err(message)
}


