//! Standalone AuraRafi agent cursor overlay process.
//!
//! This binary never links into or mutates the editor/game process. It polls
//! the editor collaboration feed under `<project>/.aura_rafi/`, publishes a
//! heartbeat so the editor can detect it, and draws a transparent,
//! click-through layered window over the editor client area on Windows.

mod model;
#[cfg(windows)]
#[path = "platform_windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "platform_stub.rs"]
mod platform;
mod render;
mod scene;

use platform::{OverlayRect, OverlayWindow};
use scene::Scene;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DEFAULT_FPS: u32 = 30;
const MIN_FPS: u32 = 15;
const MAX_FPS: u32 = 60;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(900);
const FRAME_RETRY_INTERVAL: Duration = Duration::from_millis(50);
const FEED_STALE_HIDE_MS: u64 = 30_000;
const FEED_STALE_EXIT_MS: u64 = 120_000;
const IDLE_EXIT_AFTER: Duration = Duration::from_secs(10);

const USAGE: &str = "Usage: raf-agent-cursors [OPTIONS]

Options:
  --project <PATH>    Project root containing .aura_rafi/ (default: current directory)
  --fps <N>           Render rate while visible, clamped to 15..=60 (default: 30)
  --print             Log feed/event activity without drawing a window (headless testing)
  --exit-when-idle    Exit after 10 seconds without an active 2+ agent overlay
  --help, -h          Show this help text
  --version           Show the overlay version";

struct Options {
    project: PathBuf,
    fps: u32,
    print: bool,
    exit_when_idle: bool,
}

fn parse_fps(value: &str) -> Result<u32, String> {
    let parsed: u32 = value
        .parse()
        .map_err(|_| format!("invalid --fps value: {value}"))?;
    let clamped = parsed.clamp(MIN_FPS, MAX_FPS);
    if clamped != parsed {
        eprintln!("raf-agent-cursors: --fps {parsed} clamped to {clamped}");
    }
    Ok(clamped)
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut project: Option<PathBuf> = None;
    let mut fps = DEFAULT_FPS;
    let mut print = false;
    let mut exit_when_idle = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("raf-agent-cursors {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--print" => {
                print = true;
            }
            "--exit-when-idle" => {
                exit_when_idle = true;
            }
            "--project" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--project requires a path".to_string())?;
                if value.trim().is_empty() {
                    return Err("--project path cannot be empty".to_string());
                }
                project = Some(PathBuf::from(value));
            }
            "--fps" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--fps requires a number".to_string())?;
                fps = parse_fps(&value)?;
            }
            other => {
                if let Some(value) = other.strip_prefix("--project=") {
                    if value.trim().is_empty() {
                        return Err("--project path cannot be empty".to_string());
                    }
                    project = Some(PathBuf::from(value));
                } else if let Some(value) = other.strip_prefix("--fps=") {
                    fps = parse_fps(value)?;
                } else {
                    return Err(format!("unknown argument: {other}"));
                }
            }
        }
    }
    let project = match project {
        Some(path) => path,
        None => std::env::current_dir()
            .map_err(|error| format!("current directory unavailable: {error}"))?,
    };
    if !project.exists() {
        return Err(format!(
            "project path does not exist: {}",
            project.display()
        ));
    }
    if !project.is_dir() {
        return Err(format!(
            "project path is not a directory: {}",
            project.display()
        ));
    }
    Ok(Some(Options {
        project,
        fps,
        print,
        exit_when_idle,
    }))
}

fn main() {
    let options = match parse_args() {
        Ok(Some(options)) => options,
        Ok(None) => return,
        Err(error) => {
            eprintln!("raf-agent-cursors: {error}");
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Some(notice) = platform::startup_notice() {
        eprintln!("raf-agent-cursors: {notice}");
    }
    if options.print {
        println!(
            "[raf-agent-cursors] project={} fps={} print=true exit_when_idle={}",
            options.project.display(),
            options.fps,
            options.exit_when_idle
        );
    }
    run(options);
}

fn run(options: Options) {
    let project = options.project;
    let feed_path = model::feed_path(&project);
    let endpoint_path = model::endpoint_path(&project);
    let override_path = model::override_path(&project);
    let frame_interval = Duration::from_secs_f64(1.0 / options.fps as f64);
    let my_pid = std::process::id();
    let started_at = Instant::now();

    let mut scene = Scene::new();
    let mut editor_pid: Option<u32> = None;
    let mut logical_active = false;
    let mut last_poll: Option<Instant> = None;
    let mut last_frame: Option<Instant> = None;
    let mut last_heartbeat: Option<Instant> = None;
    let mut last_fresh_seen: Option<Instant> = None;
    let mut hidden_since = Some(started_at);
    let mut last_print_state = String::new();
    let mut overlay: Option<OverlayWindow> = None;
    let mut overlay_visible = false;
    let mut overlay_new_logged = false;
    let mut present_error_logged = false;
    let mut heartbeat_error_at: Option<Instant> = None;

    loop {
        let loop_now = Instant::now();

        if last_heartbeat.map_or(true, |at| loop_now.duration_since(at) >= HEARTBEAT_INTERVAL) {
            let now_ms = model::wall_clock_ms();
            if let Err(error) = model::write_heartbeat(&project, my_pid, now_ms) {
                if heartbeat_error_at.map_or(true, |at| {
                    loop_now.duration_since(at) >= Duration::from_secs(10)
                }) {
                    eprintln!("raf-agent-cursors: heartbeat warning: {error}");
                    heartbeat_error_at = Some(loop_now);
                }
            }
            last_heartbeat = Some(loop_now);
        }

        if last_poll.map_or(true, |at| loop_now.duration_since(at) >= POLL_INTERVAL) {
            last_poll = Some(loop_now);
            let poll_instant = Instant::now();
            let now_ms = model::wall_clock_ms();
            let override_enabled = model::read_override(&override_path)
                .map(|file| file.enabled)
                .unwrap_or(true);
            let endpoint = model::read_endpoint(&endpoint_path);
            let mut exit_reason: Option<String> = None;

            match model::read_feed(&feed_path) {
                Ok(feed) => {
                    let pid = if feed.process_id > 0 {
                        Some(feed.process_id)
                    } else {
                        endpoint
                            .as_ref()
                            .map(|info| info.process_id)
                            .filter(|pid| *pid > 0)
                    };
                    if let Some(pid) = pid {
                        editor_pid = Some(pid);
                    }
                    if let Some(pid) = editor_pid {
                        if !platform::process_is_alive(pid) {
                            exit_reason =
                                Some(format!("editor process {pid} is no longer running"));
                        }
                    }
                    let age_ms = if feed.updated_at_ms > now_ms {
                        0
                    } else {
                        now_ms.saturating_sub(feed.updated_at_ms)
                    };
                    let fresh = feed.updated_at_ms > 0 && age_ms <= FEED_STALE_HIDE_MS;
                    if feed.updated_at_ms > 0 && age_ms > FEED_STALE_EXIT_MS {
                        exit_reason
                            .get_or_insert_with(|| format!("cursor feed stale for {age_ms} ms"));
                    }
                    if fresh {
                        last_fresh_seen = Some(poll_instant);
                    }
                    let alive_agents = feed
                        .agents
                        .iter()
                        .filter(|agent| scene::agent_is_alive(*agent, now_ms))
                        .count();
                    let active = exit_reason.is_none()
                        && fresh
                        && feed.enabled
                        && override_enabled
                        && alive_agents >= 2;
                    if active {
                        scene.set_active(true);
                        scene.sync_roster(&feed.agents, now_ms);
                    } else {
                        scene.set_active(false);
                    }
                    let event_lines = scene.observe_events(&feed.events, poll_instant);
                    if options.print {
                        for line in event_lines {
                            println!("{line}");
                        }
                        let pid_label = editor_pid
                            .map(|pid| pid.to_string())
                            .unwrap_or_else(|| "-".to_string());
                        let state_line = format!(
                            "[state] active={active} enabled={} fresh={fresh} alive_agents={alive_agents} pid={pid_label} age_ms={age_ms} override={override_enabled}",
                            feed.enabled
                        );
                        if state_line != last_print_state {
                            println!("{state_line}");
                            last_print_state = state_line;
                        }
                    }
                    logical_active = active;
                }
                Err(error) => {
                    if let Some(pid) = endpoint
                        .as_ref()
                        .map(|info| info.process_id)
                        .filter(|pid| *pid > 0)
                    {
                        if editor_pid.is_none() {
                            editor_pid = Some(pid);
                        }
                    }
                    if let Some(pid) = editor_pid {
                        if !platform::process_is_alive(pid) {
                            exit_reason =
                                Some(format!("editor process {pid} is no longer running"));
                        }
                    }
                    let within_grace = last_fresh_seen.map_or(false, |at| {
                        poll_instant.duration_since(at) <= Duration::from_millis(FEED_STALE_HIDE_MS)
                    });
                    let keep_active =
                        logical_active && within_grace && override_enabled && exit_reason.is_none();
                    if keep_active {
                        scene.set_active(true);
                    } else {
                        scene.set_active(false);
                        logical_active = false;
                    }
                    if options.print {
                        let state_line =
                            format!("[state] active={keep_active} feed=unavailable reason={error}");
                        if state_line != last_print_state {
                            println!("{state_line}");
                            last_print_state = state_line;
                        }
                    }
                }
            }

            if exit_reason.is_none() {
                let since_fresh = last_fresh_seen.unwrap_or(started_at);
                if poll_instant.duration_since(since_fresh)
                    >= Duration::from_millis(FEED_STALE_EXIT_MS)
                {
                    exit_reason = Some("no fresh cursor feed for 120 s".to_string());
                }
            }

            if let Some(reason) = exit_reason {
                if options.print {
                    println!("[exit] {reason}");
                } else {
                    eprintln!("raf-agent-cursors: {reason}");
                }
                break;
            }

            if logical_active {
                hidden_since = None;
            } else if hidden_since.is_none() {
                hidden_since = Some(poll_instant);
            }
            if options.exit_when_idle {
                if let Some(hidden_at) = hidden_since {
                    if poll_instant.duration_since(hidden_at) >= IDLE_EXIT_AFTER {
                        if options.print {
                            println!("[exit] idle timeout");
                        } else {
                            eprintln!("raf-agent-cursors: idle timeout");
                        }
                        break;
                    }
                }
            }
        }

        let mut min_sleep = Duration::from_millis(1);
        if logical_active && !options.print {
            let frame_now = Instant::now();
            scene.update(frame_now);
            let rect: Option<OverlayRect> = editor_pid.and_then(platform::find_editor_rect);
            match rect {
                Some(rect) => {
                    let due = last_frame
                        .map_or(true, |at| frame_now.duration_since(at) >= frame_interval);
                    if due {
                        last_frame = Some(frame_now);
                        if overlay.is_none() {
                            match OverlayWindow::new() {
                                Ok(window) => overlay = Some(window),
                                Err(error) => {
                                    if !overlay_new_logged {
                                        eprintln!(
                                            "raf-agent-cursors: overlay window unavailable: {error}"
                                        );
                                        overlay_new_logged = true;
                                    }
                                }
                            }
                        }
                        if let Some(window) = overlay.as_mut() {
                            let draw_now = Instant::now();
                            let result = window.present(rect, |frame| {
                                render::draw_scene(frame, &scene, draw_now);
                            });
                            match result {
                                Ok(()) => {
                                    present_error_logged = false;
                                    overlay_visible = true;
                                }
                                Err(error) => {
                                    if !present_error_logged {
                                        eprintln!(
                                            "raf-agent-cursors: overlay present warning: {error}"
                                        );
                                        present_error_logged = true;
                                    }
                                }
                            }
                        }
                    }
                    if let Some(window) = overlay.as_mut() {
                        window.pump();
                    }
                }
                None => {
                    if overlay_visible {
                        if let Some(window) = overlay.as_mut() {
                            window.hide();
                        }
                        overlay_visible = false;
                    }
                    if let Some(window) = overlay.as_mut() {
                        window.pump();
                    }
                    min_sleep = FRAME_RETRY_INTERVAL;
                }
            }
        } else {
            if overlay_visible {
                if let Some(window) = overlay.as_mut() {
                    window.hide();
                }
                overlay_visible = false;
            }
            if let Some(window) = overlay.as_mut() {
                window.pump();
            }
        }

        let now = Instant::now();
        let mut sleep_for = POLL_INTERVAL;
        if let Some(at) = last_poll {
            sleep_for = sleep_for.min(POLL_INTERVAL.saturating_sub(now.duration_since(at)));
        }
        if let Some(at) = last_heartbeat {
            sleep_for = sleep_for.min(HEARTBEAT_INTERVAL.saturating_sub(now.duration_since(at)));
        }
        if logical_active && !options.print {
            if let Some(at) = last_frame {
                sleep_for = sleep_for.min(frame_interval.saturating_sub(now.duration_since(at)));
            } else {
                sleep_for = Duration::ZERO;
            }
            if sleep_for < min_sleep {
                sleep_for = min_sleep;
            }
        }
        if sleep_for < Duration::from_millis(1) {
            sleep_for = Duration::from_millis(1);
        }
        if sleep_for > POLL_INTERVAL {
            sleep_for = POLL_INTERVAL;
        }
        std::thread::sleep(sleep_for);
    }

    if let Some(window) = overlay.as_mut() {
        window.hide();
    }
    model::remove_heartbeat_if_ours(&project, my_pid);
}
