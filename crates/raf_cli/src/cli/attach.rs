//! Attached-editor commands and editor bridge calls.

use crate::attached::AttachedClient;
use crate::cli::args::{
    named_command_request, observation_command_request, parse_collab_context, Options,
    OutputFormat,
};
use crate::cli::commands::run_command_request;
use crate::cli::live::{
    execute_agent_cli, execute_batch_cli, execute_capture_cli, execute_collab_cli,
    execute_journal_cli, execute_lease_cli, execute_runtime_cli, run_validate_cli, run_watch_cli,
};
use crate::cli::output::print_response;
use crate::cli::CliResult;
use crate::discovery;
use raf_core::{CommandEndpoint, CommandSource, EngineCommandRequest, EngineCommandResponse};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Top-level live commands accept the same flags as their attach counterparts.
/// Prefixing the parsed positionals keeps one dispatch path.
pub(super) fn run_live_cli_top_level(options: &Options, format: OutputFormat) -> CliResult<()> {
    let mut prefixed = options.clone();
    prefixed.positionals.insert(0, "attach".to_string());
    run_attached_cli(&prefixed, format)
}

pub(super) fn execute_task_cli<H: CommandEndpoint>(
    engine: &mut H,
    options: &Options,
    subcommand_index: usize,
) -> CliResult<EngineCommandResponse> {
    let subcommand = options
        .positionals
        .get(subcommand_index)
        .map(String::as_str)
        .unwrap_or("list");
    let (name, params) = match subcommand {
        "list" => ("task.list", json!({})),
        "get" | "cancel" => {
            let id = options
                .value("id")
                .map(str::to_string)
                .or_else(|| options.positionals.get(subcommand_index + 1).cloned())
                .ok_or_else(|| format!("task {subcommand} requires a task id."))?;
            (
                if subcommand == "get" {
                    "task.get"
                } else {
                    "task.cancel"
                },
                json!({"id": id}),
            )
        }
        "events" => {
            let since = options
                .value("since")
                .map(str::to_string)
                .or_else(|| options.positionals.get(subcommand_index + 1).cloned())
                .unwrap_or_else(|| "0".to_string())
                .parse::<u64>()
                .map_err(|_| "task events requires an unsigned sequence.".to_string())?;
            ("task.events", json!({"since": since}))
        }
        other => return Err(format!("Unknown task command: {other}.")),
    };
    Ok(engine.execute(EngineCommandRequest::new(name, params, CommandSource::Cli)))
}

pub(super) fn run_attached_cli(options: &Options, format: OutputFormat) -> CliResult<()> {
    let action = options
        .positionals
        .get(1)
        .map(String::as_str)
        .unwrap_or("");
    let live_action = matches!(
        action,
        "agent"
            | "lease"
            | "journal"
            | "collab"
            | "watch"
            | "batch"
            | "validate"
            | "capture"
            | "runtime"
    );
    let wrap_live_error = |error: String| {
        if live_action {
            format!("{action} requires a live attached editor: {error}")
        } else {
            error
        }
    };
    let explicit_path = options.path("project").or_else(|| {
        options.positionals.get(1).and_then(|value| {
            // A bare positional is only a project path when it exists on
            // disk; anything else is an attached action name.
            let path = PathBuf::from(value);
            let known_action = matches!(
                value.as_str(),
                "command"
                    | "status"
                    | "engine.status"
                    | "context"
                    | "engine.context"
                    | "capabilities"
                    | "scene"
                    | "selection"
                    | "assets"
                    | "viewport"
                    | "task"
                    | "scripts"
                    | "health"
                    | "project.health"
                    | "project"
                    | "project.info"
                    | "save"
                    | "checkpoint"
                    | "session"
                    | "workspace"
                    | "agent"
                    | "lease"
                    | "journal"
                    | "collab"
                    | "watch"
                    | "batch"
                    | "validate"
                    | "capture"
                    | "runtime"
            );
            (path.exists() && !known_action).then_some(path)
        })
    });
    let collab_context = parse_collab_context(options)?;
    let project_path = match explicit_path {
        Some(path) => path,
        None => discovery::pick_single_live(None)
            .map_err(|error| wrap_live_error(error))?
            .project_path,
    };
    let mut client = AttachedClient::connect(&project_path, "raf-cli")
        .map_err(|error| wrap_live_error(error))?;
    client.set_collab_context(collab_context);
    let response = match options.positionals.get(1).map(String::as_str) {
        Some("command") => run_command_request(&mut client, options)?,
        Some("status") | Some("engine.status") => client.execute(EngineCommandRequest::new(
            "engine.status",
            json!({}),
            CommandSource::Cli,
        )),
        Some("capabilities") => {
            let query = if options.positionals.get(2).map(String::as_str) == Some("search") {
                options.positionals[3..].join(" ")
            } else {
                String::new()
            };
            let name = if query.is_empty() {
                "capabilities.list"
            } else {
                "capabilities.search"
            };
            client.execute(EngineCommandRequest::new(
                name,
                json!({"query": query}),
                CommandSource::Cli,
            ))
        }
        Some("project") => match options.positionals.get(2).map(String::as_str) {
            Some("save" | "checkpoint") => {
                client.execute(project_save_request(options)?)
            }
            Some("open") => {
                let path = options
                    .positionals
                    .get(3)
                    .cloned()
                    .or_else(|| options.value("path").map(str::to_string))
                    .ok_or_else(|| "raf attach project open requires a path.".to_string())?;
                client.execute(EngineCommandRequest::new(
                    "project.open",
                    json!({"path": path}),
                    CommandSource::Cli,
                ))
            }
            _ => client.execute(EngineCommandRequest::new(
                "project.info",
                json!({}),
                CommandSource::Cli,
            )),
        },
        Some("project.info") => client.execute(EngineCommandRequest::new(
            "project.info",
            json!({}),
            CommandSource::Cli,
        )),
        Some("save") | Some("checkpoint") => {
            client.execute(project_save_request(options)?)
        }
        Some("session") if options.positionals.get(2).map(String::as_str) == Some("list") => client
            .execute(EngineCommandRequest::new(
                "session.list",
                json!({}),
                CommandSource::Cli,
            )),
        Some("workspace") if options.positionals.get(2).map(String::as_str) == Some("describe") => {
            client.execute(EngineCommandRequest::new(
                "workspace.describe",
                json!({}),
                CommandSource::Cli,
            ))
        }
        Some("context") | Some("engine.context") => client.execute(EngineCommandRequest::new(
            "engine.context",
            json!({}),
            CommandSource::Cli,
        )),
        Some("agent") => execute_agent_cli(&mut client, options)?,
        Some("lease") => execute_lease_cli(&mut client, options)?,
        Some("journal") => execute_journal_cli(&mut client, options)?,
        Some("collab") => execute_collab_cli(&mut client, options)?,
        Some("watch") => return run_watch_cli(&mut client, options),
        Some("batch") => execute_batch_cli(&mut client, options)?,
        Some("validate") => return run_validate_cli(&mut client, options, format),
        Some("capture") => execute_capture_cli(&mut client, options)?,
        Some("runtime") => execute_runtime_cli(&mut client, options)?,
        Some("viewport") => match options.positionals.get(2).map(String::as_str) {
            Some("capture") | None => {
                client.execute(observation_command_request(options, "viewport.capture", json!({}))?)
            }
            Some(other) => return Err(format!("Unknown attached viewport command: {other}.")),
        },
        Some("task") => execute_task_cli(
            &mut client,
            &options,
            2,
        )?,
        Some("scene") => {
            let subcommand = options.positionals.get(2).map(String::as_str).unwrap_or("outline");
            match subcommand {
                "outline" => client.execute(observation_command_request(options, "scene.outline", json!({}))?),
                "digest" | "snapshot" => client.execute(observation_command_request(
                    options,
                    "scene.digest",
                    json!({"check_collisions": options.has("collisions")}),
                )?),
                "map" | "top-down" | "top_down" => {
                    let mut request =
                        observation_command_request(options, "viewport.capture", json!({}))?;
                    if let Some(object) = request.params.as_object_mut() {
                        object
                            .entry("preset".to_string())
                            .or_insert_with(|| json!("top_down_map"));
                    }
                    client.execute(request)
                }
                "visual-review" | "vision" => {
                    client.execute(named_command_request(options, "scene.visual_review", false)?)
                }
                "program" | "plan-world" => client.execute(named_command_request(options, "game.plan", false)?),
                "commit" => client.execute(named_command_request(options, "game.commit", false)?),
                "cancel" | "cancel-plan" => {
                    client.execute(named_command_request(options, "game.cancel", false)?)
                }
                "brief" => client.execute(named_command_request(options, "world.brief", false)?),
                "recipe" => client.execute(named_command_request(options, "world.recipe", false)?),
                "script" | "authoring-script" => {
                    client.execute(named_command_request(options, "world.script", false)?)
                }
                "visual-diff" | "image-diff" => {
                    client.execute(named_command_request(options, "scene.visual_diff", false)?)
                }
                "spatial" | "spatial-map" => client.execute(observation_command_request(
                    options,
                    "scene.spatial_map",
                    json!({}),
                )?),
                "design" | "design-audit" | "layout-audit" => client.execute(
                    observation_command_request(options, "scene.design_audit", json!({}))?,
                ),
                "navigation" | "reachability" => client.execute(
                    observation_command_request(options, "scene.navigation_audit", json!({}))?,
                ),
                "query" => client.execute(observation_command_request(
                    options,
                    "scene.query",
                    json!({"query": options.value("query").map(str::to_string).unwrap_or_else(|| options.positionals.get(3..).map(|values| values.join(" ")).unwrap_or_default())}),
                )?),
                "inspect" => client.execute(observation_command_request(
                    options,
                    "scene.inspect",
                    json!({"target": options.value("target").map(str::to_string).or_else(|| options.positionals.get(3).cloned())}),
                )?),
                "selection" => client.execute(observation_command_request(options, "selection.get", json!({}))?),
                "verify" => client.execute(observation_command_request(
                    options,
                    "scene.verify",
                    json!({"target": options.value("target").map(str::to_string).or_else(|| options.positionals.get(3).cloned())}),
                )?),
                "create" => client.execute(named_command_request(options, "game.add", false)?),
                "update" => client.execute(named_command_request(options, "game.update", false)?),
                "build" => client.execute(named_command_request(options, "game.build", false)?),
                "reconcile" => {
                    client.execute(named_command_request(options, "game.reconcile", false)?)
                }
                "repair" => client.execute(named_command_request(options, "game.repair", false)?),
                "plan" => client.execute(named_command_request(options, "game.build", true)?),
                "apply" => client.execute(named_command_request(options, "game.build", false)?),
                "batch" => client.execute(named_command_request(options, "game.batch", false)?),
                other => return Err(format!("Unknown attached scene command: {other}.")),
            }
        }
        Some("selection") => client.execute(observation_command_request(options, "selection.get", json!({}))?),
        Some("assets")
            if matches!(
                options.positionals.get(2).map(String::as_str),
                Some("search" | "inspect")
            ) =>
        {
            let subcommand = options.positionals.get(2).map(String::as_str).unwrap_or("search");
            let name = if subcommand == "inspect" {
                "assets.inspect"
            } else {
                "assets.catalog"
            };
            let value = options
                .value(if subcommand == "inspect" { "target" } else { "query" })
                .map(str::to_string)
                .or_else(|| {
                    options
                        .positionals
                        .get(3..)
                        .map(|values| values.join(" "))
                })
                .unwrap_or_default();
            client.execute(observation_command_request(
                options,
                name,
                if subcommand == "inspect" {
                    json!({"target": value})
                } else {
                    json!({"query": value})
                },
            )?)
        }
        Some("scripts") if options.positionals.get(2).map(String::as_str) == Some("search") => {
            client.execute(observation_command_request(
                options,
                "scripts.catalog",
                json!({"query": options.value("query").map(str::to_string).or_else(|| options.positionals.get(3..).map(|values| values.join(" "))).unwrap_or_default()}),
            )?)
        }
        Some("health") | Some("project.health") => {
            client.execute(observation_command_request(options, "project.health", json!({}))?)
        }
        Some(other) => return Err(format!("Unknown attached command: {other}.")),
        None => client.execute(EngineCommandRequest::new(
            "engine.status",
            json!({}),
            CommandSource::Cli,
        )),
    };
    print_response(&response, format)
}

fn editor_binary_path() -> CliResult<PathBuf> {
    if let Some(path) = std::env::var_os("AURA_RAFI_EDITOR") {
        return Ok(PathBuf::from(path));
    }
    let current = std::env::current_exe()
        .map_err(|error| format!("Could not resolve the current CLI executable: {error}"))?;
    let name = if cfg!(windows) {
        "aura_rafi_editor.exe"
    } else {
        "aura_rafi_editor"
    };
    let candidate = current
        .parent()
        .map(|parent| parent.join(name))
        .ok_or_else(|| "The CLI executable has no parent directory.".to_string())?;
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(format!(
            "Could not find the editor binary next to the CLI ({}). Set AURA_RAFI_EDITOR to its path.",
            candidate.display()
        ))
    }
}

fn editor_is_live(path: &Path) -> bool {
    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    discovery::discover_editors(Some(path))
        .iter()
        .any(|editor| {
            editor.alive
                && editor
                    .project_path
                    .canonicalize()
                    .unwrap_or_else(|_| editor.project_path.clone())
                    == target
        })
}

pub(super) fn launch_editor_if_needed(path: &Path) -> CliResult<()> {
    if !path.is_dir() {
        return Err(format!(
            "Project path does not exist or is not a directory: {}. Run `raf editors` to list known projects.",
            path.display()
        ));
    }
    if editor_is_live(path) {
        return Ok(());
    }
    let editor = editor_binary_path()?;
    // MCP owns stdin/stdout for JSON-RPC. A launched editor must never inherit
    // those handles: its tracing output uses ANSI colors and corrupts the
    // protocol stream for the whole session.
    // The editor resolves its startup project from the explicit `--open`
    // flag. A bare positional argument is ignored and the editor would open
    // the Hub instead.
    std::process::Command::new(&editor)
        .arg("--open")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not launch {}: {error}", editor.display()))?;
    // A real project can spend well over fifteen seconds loading before it
    // publishes its endpoint; keep the launch bounded, not premature.
    for _ in 0..360 {
        std::thread::sleep(Duration::from_millis(250));
        if editor_is_live(path) {
            return Ok(());
        }
    }
    Err(format!(
        "The editor started but did not publish a live endpoint for {} within 90 seconds.",
        path.display()
    ))
}

pub(super) fn open_editor_project(options: &Options) -> CliResult<()> {
    let path = options
        .positionals
        .get(1)
        .map(PathBuf::from)
        .or_else(|| options.path("project"))
        .ok_or_else(|| "raf open requires a project path.".to_string())?;
    if !path.is_dir() {
        return Err(format!(
            "Project path does not exist or is not a directory: {}",
            path.display()
        ));
    }
    launch_editor_if_needed(&path)?;
    println!("Editor ready for {}", path.display());
    Ok(())
}

pub(super) fn project_save_request(options: &Options) -> CliResult<EngineCommandRequest> {
    let mut request = named_command_request(options, "project.save", false)?;
    if options.has("wait") {
        if let Some(object) = request.params.as_object_mut() {
            object.insert("wait".to_string(), json!(true));
        }
    }
    Ok(request)
}
