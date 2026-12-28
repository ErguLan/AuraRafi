//! Editor-owned persistent runtime lane for Pilot Play mode.
//!
//! The lane starts the existing player stream host from an authored-scene
//! snapshot, connects as an authenticated client, forwards real input horizons
//! (or user takeover input), and keeps only the latest RGBA frame for the Stage
//! and for model observation. No runtime state is written back to the project.

use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use raf_core::config::EngineSettings;
use raf_core::input::{
    InputKey, InputKeySet, InputModifiers, InputSnapshot, PointerButton, PointerButtonSet,
};
use raf_core::project::{Project, ProjectType};
use raf_core::scene::SceneGraph;
use raf_core::session::ProjectSession;
use raf_net::{epoch_millis, InputFrame, StreamConfig, StreamMessage, StreamPeer, VideoFrame};
use raf_runtime::manifest::{RuntimeHostSettings, RuntimeManifest};
use uuid::Uuid;

const PLAY_WIDTH: u32 = 640;
const PLAY_HEIGHT: u32 = 360;
const PLAY_STREAM_FPS: u16 = 14;
const INPUT_INTERVAL: Duration = Duration::from_millis(40);
const CONNECT_RETRY: Duration = Duration::from_millis(140);
const START_TIMEOUT: Duration = Duration::from_secs(90);
const PILOT_RUNTIME_DIR: &str = ".aura_rafi/pilot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PilotPlayStatus {
    Starting,
    Handshaking,
    Running,
    Stopped,
    Error,
}

impl PilotPlayStatus {
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Starting => "pilot.play.starting",
            Self::Handshaking => "pilot.play.handshaking",
            Self::Running => "pilot.play.running",
            Self::Stopped => "pilot.play.stopped",
            Self::Error => "pilot.play.error",
        }
    }
}

/// One bounded Play input horizon or a single user takeover sample.
#[derive(Debug, Clone)]
pub struct PlayInputSpec {
    pub keys: Vec<InputKey>,
    pub modifiers: InputModifiers,
    pub buttons: Vec<PointerButton>,
    pub pointer_delta: [f32; 2],
    pub wheel: [f32; 2],
    pub ticks: u32,
}

impl PlayInputSpec {
    pub fn neutral() -> Self {
        Self {
            keys: Vec::new(),
            modifiers: InputModifiers::default(),
            buttons: Vec::new(),
            pointer_delta: [0.0; 2],
            wheel: [0.0; 2],
            ticks: 0,
        }
    }

    fn same_hold(&self, other: &Self) -> bool {
        self.keys == other.keys
            && self.modifiers == other.modifiers
            && self.buttons == other.buttons
            && self.pointer_delta == other.pointer_delta
            && self.wheel == other.wheel
    }
}

/// User takeover sample assembled from the editor input snapshot. The pointer
/// is already mapped into runtime stream coordinates.
#[derive(Debug, Clone)]
pub struct PlayTakeoverInput {
    pub keys: InputKeySet,
    pub buttons: PointerButtonSet,
    pub modifiers: InputModifiers,
    pub pointer: [f32; 2],
    pub pointer_delta: [f32; 2],
    pub wheel: [f32; 2],
}

pub enum PlayKey {
    Key(InputKey),
    Modifier(&'static str),
}

/// Maps model- and user-facing key names to the canonical engine keys.
pub fn play_key(name: &str) -> Option<PlayKey> {
    let normalized = name.trim().to_ascii_lowercase();
    let key = match normalized.as_str() {
        "a" => InputKey::A,
        "b" => InputKey::B,
        "c" => InputKey::C,
        "d" => InputKey::D,
        "e" => InputKey::E,
        "f" => InputKey::F,
        "g" => InputKey::G,
        "h" => InputKey::H,
        "i" => InputKey::I,
        "j" => InputKey::J,
        "k" => InputKey::K,
        "l" => InputKey::L,
        "m" => InputKey::M,
        "n" => InputKey::N,
        "o" => InputKey::O,
        "p" => InputKey::P,
        "q" => InputKey::Q,
        "r" => InputKey::R,
        "s" => InputKey::S,
        "t" => InputKey::T,
        "u" => InputKey::U,
        "v" => InputKey::V,
        "w" => InputKey::W,
        "x" => InputKey::X,
        "y" => InputKey::Y,
        "z" => InputKey::Z,
        "0" => InputKey::Digit0,
        "1" => InputKey::Digit1,
        "2" => InputKey::Digit2,
        "3" => InputKey::Digit3,
        "4" => InputKey::Digit4,
        "5" => InputKey::Digit5,
        "6" => InputKey::Digit6,
        "7" => InputKey::Digit7,
        "8" => InputKey::Digit8,
        "9" => InputKey::Digit9,
        "space" | "spacebar" => InputKey::Space,
        "enter" | "return" => InputKey::Enter,
        "escape" | "esc" => InputKey::Escape,
        "tab" => InputKey::Tab,
        "up" | "arrowup" => InputKey::ArrowUp,
        "down" | "arrowdown" => InputKey::ArrowDown,
        "left" | "arrowleft" => InputKey::ArrowLeft,
        "right" | "arrowright" => InputKey::ArrowRight,
        "shift" => return Some(PlayKey::Modifier("shift")),
        "control" | "ctrl" => return Some(PlayKey::Modifier("control")),
        "alt" => return Some(PlayKey::Modifier("alt")),
        "command" | "cmd" | "meta" => return Some(PlayKey::Modifier("command")),
        _ => return None,
    };
    Some(PlayKey::Key(key))
}

pub fn pointer_button(name: &str) -> Option<PointerButton> {
    match name.trim().to_ascii_lowercase().as_str() {
        "left" | "primary" => Some(PointerButton::Primary),
        "right" | "secondary" => Some(PointerButton::Secondary),
        "middle" => Some(PointerButton::Middle),
        _ => None,
    }
}

pub struct PilotPlaySession {
    child: Child,
    peer: Option<StreamPeer>,
    addr: SocketAddr,
    token: Uuid,
    instance: Uuid,
    fixed_hz: u32,
    width: u32,
    height: u32,
    status: PilotPlayStatus,
    error: Option<String>,
    started_at: Instant,
    next_connect_at: Instant,
    latest_frame: Option<VideoFrame>,
    frame_dirty: bool,
    frames_received: u64,
    horizon: Option<(PlayInputSpec, Instant)>,
    last_send_at: Option<Instant>,
    last_sent: Option<PlayInputSpec>,
    seq: u32,
    pointer: [f32; 2],
    log_paths: (PathBuf, PathBuf),
}

impl PilotPlaySession {
    pub fn start(
        project: &Project,
        scene: &SceneGraph,
        node_graph: &raf_nodes::NodeGraph,
        session: &ProjectSession,
        settings: &EngineSettings,
    ) -> Result<Self, String> {
        if project.project_type != ProjectType::Game {
            return Err("Play mode is available for Game projects.".to_string());
        }
        let directory = project.path.join(PILOT_RUNTIME_DIR);
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("Pilot runtime directory: {error}"))?;
        let presentation = session.presentation;
        let mut play_settings = presentation.project_settings(&project.settings);
        session.apply_camera(&mut play_settings);
        let mut host_settings = RuntimeHostSettings::from_engine(settings);
        host_settings.language = settings.language;
        let fixed_hz = project.settings.runtime.fixed_hz.clamp(15, 120);
        let instance = Uuid::new_v4();
        let manifest = RuntimeManifest {
            project_id: project.id,
            session_id: Some(session.id.0),
            presentation,
            development_slot: 0,
            save_root_grant: settings.runtime_save_roots.get(&project.id).cloned(),
            node_graph: Some(node_graph.clone()),
            protocol: 1,
            instance,
            project_root: project.path.clone(),
            project_name: project.name.clone(),
            ui_document_file: Some(session.ui_document_file.clone()),
            scene: scene.clone(),
            project_settings: play_settings,
            host_settings,
        };
        let manifest_path = directory.join("play-runtime.ron");
        manifest.write(&manifest_path)?;
        let token = Uuid::new_v4();
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|error| format!("Pilot Play bind: {error}"))?;
        let addr = listener
            .local_addr()
            .map_err(|error| format!("Pilot Play address: {error}"))?;
        drop(listener);
        let player = player_executable()?;
        let stdout_path = directory.join("play.stdout.log");
        let stderr_path = directory.join("play.stderr.log");
        let report_path = directory.join("play-report.json");
        let mut command = Command::new(&player);
        command
            .arg("--stream")
            .arg(addr.to_string())
            .arg("--manifest")
            .arg(&manifest_path)
            .arg("--stream-token")
            .arg(token.to_string())
            .arg("--size")
            .arg(format!("{PLAY_WIDTH}x{PLAY_HEIGHT}"))
            .arg("--stream-fps")
            .arg(PLAY_STREAM_FPS.to_string())
            .arg("--fixed-hz")
            .arg(fixed_hz.to_string())
            .arg("--idle-timeout")
            .arg("120")
            .arg("--report")
            .arg(&report_path)
            .stdin(Stdio::null())
            .stdout(Stdio::from(
                std::fs::File::create(&stdout_path)
                    .map_err(|error| format!("Pilot Play stdout log: {error}"))?,
            ))
            .stderr(Stdio::from(
                std::fs::File::create(&stderr_path)
                    .map_err(|error| format!("Pilot Play stderr log: {error}"))?,
            ));
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let child = command
            .spawn()
            .map_err(|error| format!("start aurarafi-player: {error}"))?;
        let now = Instant::now();
        Ok(Self {
            child,
            peer: None,
            addr,
            token,
            instance,
            fixed_hz,
            width: PLAY_WIDTH,
            height: PLAY_HEIGHT,
            status: PilotPlayStatus::Starting,
            error: None,
            started_at: now,
            next_connect_at: now + Duration::from_millis(180),
            latest_frame: None,
            frame_dirty: false,
            frames_received: 0,
            horizon: None,
            last_send_at: None,
            last_sent: None,
            seq: 0,
            pointer: [PLAY_WIDTH as f32 * 0.5, PLAY_HEIGHT as f32 * 0.5],
            log_paths: (stdout_path, stderr_path),
        })
    }

    pub fn status(&self) -> PilotPlayStatus {
        self.status
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    pub fn frames_received(&self) -> u64 {
        self.frames_received
    }

    pub fn latest_frame(&self) -> Option<&VideoFrame> {
        self.latest_frame.as_ref()
    }

    pub fn take_frame_dirty(&mut self) -> bool {
        std::mem::take(&mut self.frame_dirty)
    }


    /// Applies a bounded agent input horizon. ticks=0 releases input at once.
    pub fn apply_agent_input(&mut self, spec: PlayInputSpec, now: Instant) {
        if spec.ticks == 0 {
            self.horizon = None;
            return;
        }
        let ticks = u64::from(spec.ticks.max(1));
        let duration = Duration::from_secs_f64(ticks as f64 / f64::from(self.fixed_hz.max(1)));
        self.horizon = Some((spec, now + duration.min(Duration::from_secs(8))));
    }

    pub fn release_input(&mut self) {
        self.horizon = None;
    }

    /// Advances the lane: process handshake, frames and child exit; send the
    /// active input horizon or takeover input at a bounded cadence.
    pub fn poll(
        &mut self,
        now: Instant,
        takeover: bool,
        user: Option<&PlayTakeoverInput>,
    ) {
        if let Ok(Some(exit)) = self.child.try_wait() {
            if self.status != PilotPlayStatus::Stopped {
                self.status = PilotPlayStatus::Error;
                self.error = Some(format!(
                    "Player exited ({exit}). {}",
                    log_tail(&self.log_paths.0, &self.log_paths.1)
                ));
            }
            self.horizon = None;
            return;
        }
        if self.peer.is_none() && now >= self.next_connect_at {
            self.next_connect_at = now + CONNECT_RETRY;
            let config = StreamConfig::new(self.token, self.instance);
            match StreamPeer::connect(self.addr, &config, "aura-rafi-pilot") {
                Ok(peer) => {
                    self.peer = Some(peer);
                    self.status = PilotPlayStatus::Handshaking;
                }
                Err(error) => {
                    if now.duration_since(self.started_at) >= START_TIMEOUT {
                        self.status = PilotPlayStatus::Error;
                        self.error = Some(format!(
                            "Pilot Play could not connect to the runtime lane: {error}. {}",
                            log_tail(&self.log_paths.0, &self.log_paths.1)
                        ));
                    }
                }
            }
        }
        if let Some(peer) = self.peer.as_mut() {
            match peer.poll() {
                Ok(messages) => {
                    for message in messages {
                        match message {
                            StreamMessage::Welcome {
                                width, height, ..
                            } => {
                                if width > 0 && height > 0 {
                                    self.width = u32::from(width);
                                    self.height = u32::from(height);
                                }
                                self.status = PilotPlayStatus::Running;
                                self.error = None;
                            }
                            StreamMessage::Video(frame) => {
                                self.width = u32::from(frame.width);
                                self.height = u32::from(frame.height);
                                self.latest_frame = Some(frame);
                                self.frame_dirty = true;
                                self.frames_received = self.frames_received.saturating_add(1);
                                if self.status == PilotPlayStatus::Handshaking {
                                    self.status = PilotPlayStatus::Running;
                                }
                            }
                            StreamMessage::Bye { reason } => {
                                self.status = PilotPlayStatus::Stopped;
                                self.error = Some(format!("Runtime lane closed the stream ({reason})."));
                            }
                            _ => {}
                        }
                    }
                    if peer.is_open() && self.status == PilotPlayStatus::Handshaking {
                        self.status = PilotPlayStatus::Running;
                    }
                    if peer.is_closed() && self.status == PilotPlayStatus::Running {
                        self.status = PilotPlayStatus::Stopped;
                    }
                }
                Err(error) => {
                    self.status = PilotPlayStatus::Error;
                    self.error = Some(format!("Pilot Play stream error: {error}"));
                }
            }
        }
        let Some(peer) = self.peer.as_mut() else {
            return;
        };
        if !peer.is_open() {
            return;
        }
        if now.duration_since(self.started_at) > START_TIMEOUT
            && self.status != PilotPlayStatus::Running
        {
            self.status = PilotPlayStatus::Error;
            self.error = Some("Pilot Play handshake timed out.".to_string());
            return;
        }
        let active_agent = self
            .horizon
            .as_ref()
            .is_some_and(|(_, until)| now < *until);
        if !active_agent && self.horizon.is_some() {
            self.horizon = None;
        }
        let mut snapshot = InputSnapshot {
            window_focused: true,
            ..InputSnapshot::default()
        };
        let mut current_spec = PlayInputSpec::neutral();
        let holding = if takeover {
            if let Some(takeover) = user {
                snapshot.keys_down = takeover.keys;
                snapshot.pointer_buttons_down = takeover.buttons;
                snapshot.modifiers = takeover.modifiers;
                snapshot.pointer_position = Some(takeover.pointer);
                snapshot.pointer_delta = takeover.pointer_delta;
                snapshot.scroll_delta = takeover.wheel;
                current_spec.keys = motion_keys(&takeover.keys);
                current_spec.modifiers = takeover.modifiers;
                current_spec.buttons = buttons_from_set(&takeover.buttons);
                current_spec.pointer_delta = takeover.pointer_delta;
                current_spec.wheel = takeover.wheel;
                self.pointer = takeover.pointer;
                true
            } else {
                snapshot.pointer_position = Some(self.pointer);
                false
            }
        } else if active_agent {
            let spec = self.horizon.as_ref().unwrap().0.clone();
            snapshot.keys_down = key_set(&spec.keys);
            snapshot.pointer_buttons_down = button_set(&spec.buttons);
            snapshot.modifiers = spec.modifiers;
            snapshot.pointer_position = Some(self.pointer);
            snapshot.pointer_delta = spec.pointer_delta;
            snapshot.scroll_delta = spec.wheel;
            current_spec = spec;
            true
        } else {
            snapshot.pointer_position = Some(self.pointer);
            false
        };
        let changed = self
            .last_sent
            .as_ref()
            .is_none_or(|previous| !previous.same_hold(&current_spec));
        let due = self
            .last_send_at
            .is_none_or(|sent| now.duration_since(sent) >= INPUT_INTERVAL);
        let need_send = if holding {
            changed || due
        } else {
            self.last_sent.is_some()
        };
        if need_send {
            self.seq = self.seq.wrapping_add(1).max(1);
            let frame = InputFrame::from_snapshot(self.seq, epoch_millis(), &snapshot);
            if peer.send(StreamMessage::Input(frame)).is_ok() {
                self.last_send_at = Some(now);
                if holding {
                    self.last_sent = Some(current_spec);
                } else {
                    self.last_sent = None;
                }
            }
        }
    }

    /// Writes the latest runtime frame as a PNG artifact for model observation.
    pub fn save_frame_png(&self, project_root: &Path) -> Result<raf_ai::chat_media::ChatImage, String> {
        let frame = self
            .latest_frame
            .as_ref()
            .ok_or_else(|| "No runtime frame has arrived yet.".to_string())?;
        let directory = project_root.join(".aura_rafi/agent_artifacts/pilot");
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("Pilot frame directory: {error}"))?;
        let name = format!("play-{}.png", Uuid::new_v4().simple());
        let path = directory.join(&name);
        let width = u32::from(frame.width);
        let height = u32::from(frame.height);
        let image = image::RgbaImage::from_raw(width, height, frame.pixels.clone())
            .ok_or_else(|| "Runtime frame pixel dimensions are invalid.".to_string())?;
        image
            .save_with_format(&path, image::ImageFormat::Png)
            .map_err(|error| format!("Pilot frame save: {error}"))?;
        Ok(raf_ai::chat_media::ChatImage {
            file: format!(".aura_rafi/agent_artifacts/pilot/{name}"),
            width,
            height,
        })
    }

    pub fn shutdown(&mut self) {
        if let Some(peer) = self.peer.as_mut() {
            let _ = peer.close(raf_net::protocol::bye_reason::NORMAL);
            let deadline = Instant::now() + Duration::from_millis(120);
            while !peer.is_closed() && Instant::now() < deadline {
                let _ = peer.poll();
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        self.peer = None;
        self.horizon = None;
        self.status = PilotPlayStatus::Stopped;
        let deadline = Instant::now() + Duration::from_millis(350);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                _ if Instant::now() >= deadline => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(12)),
            }
        }
    }
}

impl Drop for PilotPlaySession {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn key_set(keys: &[InputKey]) -> InputKeySet {
    let mut set = InputKeySet::empty();
    for key in keys {
        set.insert(*key);
    }
    set
}

fn button_set(buttons: &[PointerButton]) -> PointerButtonSet {
    let mut set = PointerButtonSet::default();
    for button in buttons {
        set.insert(*button);
    }
    set
}

fn motion_keys(set: &InputKeySet) -> Vec<InputKey> {
    const CANDIDATES: &[InputKey] = &[
        InputKey::W,
        InputKey::A,
        InputKey::S,
        InputKey::D,
        InputKey::Q,
        InputKey::E,
        InputKey::Space,
        InputKey::Enter,
        InputKey::Escape,
        InputKey::Tab,
        InputKey::ArrowUp,
        InputKey::ArrowDown,
        InputKey::ArrowLeft,
        InputKey::ArrowRight,
    ];
    CANDIDATES
        .iter()
        .copied()
        .filter(|key| set.contains(*key))
        .collect()
}

fn buttons_from_set(set: &PointerButtonSet) -> Vec<PointerButton> {
    [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle]
        .into_iter()
        .filter(|button| set.contains(*button))
        .collect()
}

fn player_executable() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("AURARAFI_PLAYER") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "AURARAFI_PLAYER does not point to a file: {}",
            path.display()
        ));
    }
    let editor = std::env::current_exe()
        .map_err(|error| format!("resolve editor executable: {error}"))?;
    let name = if cfg!(windows) {
        "aurarafi-player.exe"
    } else {
        "aurarafi-player"
    };
    let sibling = editor
        .parent()
        .map(|directory| directory.join(name))
        .unwrap_or_else(|| PathBuf::from(name));
    if sibling.is_file() {
        Ok(sibling)
    } else {
        Err(format!(
            "aurarafi-player was not found beside the editor ({}). Build the player binary or set AURARAFI_PLAYER.",
            sibling.display()
        ))
    }
}

fn log_tail(stdout_path: &Path, stderr_path: &Path) -> String {
    fn tail(path: &Path) -> String {
        let bytes = std::fs::read(path).unwrap_or_default();
        let start = bytes.len().saturating_sub(600);
        String::from_utf8_lossy(&bytes[start..])
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" | ")
    }
    let out = tail(stdout_path);
    let err = tail(stderr_path);
    match (out.is_empty(), err.is_empty()) {
        (false, false) => format!("{out} | {err}"),
        (false, true) => out,
        (true, false) => err,
        (true, true) => "No player log output.".to_string(),
    }
}
