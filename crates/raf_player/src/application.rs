use crate::{PlayerSession, PlayerSource};
use raf_render::api_graphic_basic::ui_surface::{
    NativeUiInputBridge, NativeUiWindowHost, PresentationHealth,
};
use raf_render::api_graphic_basic::NativeEditorCompositor;
use raf_runtime::manifest::RuntimeHostSettings;
use raf_runtime::wire::{RuntimeDiagnostic, RuntimeDiagnosticSeverity, RuntimePacket, RuntimePeer};
use raf_runtime::RuntimeControl;
use raf_ui::{UiResizeEdge, UiWindowCommand};
use serde::{Deserialize, Serialize};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct PlayerLaunch {
    pub manifest: PathBuf,
    pub settings: RuntimeHostSettings,
    pub project_name: String,
    pub instance: Uuid,
    pub control_address: Option<SocketAddr>,
    pub control_token: Uuid,
}
pub fn run(launch: PlayerLaunch) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let mut app = PlayerApplication {
        launch,
        window: None,
        host: None,
        compositor: None,
        session: None,
        input: NativeUiInputBridge::default(),
        peer: None,
        next_frame: Instant::now(),
        last_status: Instant::now(),
        last_render: Instant::now(),
        minimized: false,
        cursor_position: [0.0, 0.0],
        presentation_warning_active: false,
        presentation_fatal_reported: false,
        exit_error: None,
    };
    let result = event_loop
        .run_app(&mut app)
        .map_err(|e| format!("runtime event loop: {e}"));
    if let Some(error) = app.exit_error {
        return Err(error);
    }
    result
}
struct PlayerApplication {
    launch: PlayerLaunch,
    window: Option<Arc<Window>>,
    host: Option<NativeUiWindowHost>,
    compositor: Option<NativeEditorCompositor>,
    session: Option<PlayerSession>,
    input: NativeUiInputBridge,
    peer: Option<RuntimePeer>,
    next_frame: Instant,
    last_status: Instant,
    last_render: Instant,
    minimized: bool,
    cursor_position: [f32; 2],
    presentation_warning_active: bool,
    presentation_fatal_reported: bool,
    /// Startup/presentation failure that must reach the process exit code.
    exit_error: Option<String>,
}
impl PlayerApplication {
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: impl Into<String>) {
        if self.exit_error.is_none() {
            self.exit_error = Some(error.into());
        }
        event_loop.exit();
    }

    fn stop(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(session) = &mut self.session {
            session.control(RuntimeControl::Stop);
            if !session.should_close() {
                self.next_frame = Instant::now();
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                return;
            }
        }
        if let Some(peer) = &mut self.peer {
            if let Some(session) = &self.session {
                let _ = peer.send(RuntimePacket::Status(session.status().clone()));
            }
            let _ = peer.poll();
        }
        event_loop.exit();
    }
    fn poll_control(&mut self, event_loop: &ActiveEventLoop) {
        let packets = match self.peer.as_mut().map(|peer| peer.poll()) {
            None => return,
            Some(Ok(packets)) => packets,
            Some(Err(error)) => {
                tracing::warn!(%error, "runtime parent disconnected");
                self.peer = None;
                self.stop(event_loop);
                return;
            }
        };
        for packet in packets {
            if let RuntimePacket::Control(control) = packet {
                if let Some(session) = &mut self.session {
                    session.control(control);
                }
                self.next_frame = Instant::now();
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
        }
    }
    fn update_window_suspension(&mut self, minimized: bool) {
        if self.minimized == minimized { return; }
        self.minimized = minimized;
        if let Some(session) = self.session.as_mut() {
            session.reset_frame_clock();
        }
        if !minimized {
            self.next_frame = Instant::now();
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
    }
}
fn runtime_resize_edge(position: [f32; 2], size: [f32; 2]) -> Option<UiResizeEdge> {
    const BORDER: f32 = 6.0;
    let [x, y] = position;
    let [width, height] = size;
    if width <= 0.0 || height <= 0.0 || x < 0.0 || y < 0.0 || x > width || y > height {
        return None;
    }
    let left = x <= BORDER;
    let right = x >= width - BORDER;
    let top = y <= BORDER;
    let bottom = y >= height - BORDER;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(UiResizeEdge::NorthWest),
        (_, true, true, _) => Some(UiResizeEdge::NorthEast),
        (true, _, _, true) => Some(UiResizeEdge::SouthWest),
        (_, true, _, true) => Some(UiResizeEdge::SouthEast),
        (true, _, _, _) => Some(UiResizeEdge::West),
        (_, true, _, _) => Some(UiResizeEdge::East),
        (_, _, true, _) => Some(UiResizeEdge::North),
        (_, _, _, true) => Some(UiResizeEdge::South),
        _ => None,
    }

}

impl ApplicationHandler for PlayerApplication {
    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let winit::event::DeviceEvent::MouseMotion { delta } = event {
            if self.window.as_ref().is_some_and(|w| w.has_focus()) {
                self.input.ingest_relative_motion(delta);
                self.next_frame = self.next_frame.min(
                    Instant::now()
                        + Duration::from_secs_f64(
                            1.0 / self.launch.settings.runtime.fps_limit.clamp(15, 120) as f64,
                        ),
                );
            }
        }
    }
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        if let Some(address) = self.launch.control_address {
            if !address.ip().is_loopback() {
                self.fail(event_loop, "runtime control address is not loopback");
                return;
            }
            let result = TcpStream::connect_timeout(&address, Duration::from_millis(250))
                .map_err(|e| e.to_string())
                .and_then(RuntimePeer::new);
            match result {
                Ok(mut peer) => {
                    let _ = peer.send(RuntimePacket::Hello {
                        token: self.launch.control_token,
                        instance: self.launch.instance,
                    });
                    let _ = peer.poll();
                    self.peer = Some(peer);
                }
                Err(error) => {
                    tracing::error!(%error, "runtime control connection failed");
                    self.fail(
                        event_loop,
                        format!("runtime control connection failed: {error}"),
                    );
                    return;
                }
            }
        }
        let configured = self.launch.settings.runtime.window_size;
        let initial = [configured[0].max(800) as f64, configured[1].max(520) as f64];
        let attributes = Window::default_attributes()
            .with_title(format!("{} — Runtime", self.launch.project_name))
            .with_inner_size(LogicalSize::new(initial[0], initial[1]))
            .with_min_inner_size(LogicalSize::new(800.0, 520.0))
            .with_decorations(false)
            .with_resizable(true);
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                tracing::error!(%error);
                self.fail(
                    event_loop,
                    format!("runtime window creation failed: {error}"),
                );
                return;
            }
        };
        if let Some(monitor) = window.current_monitor() {
            let position = monitor.position();
            let size = monitor.size();
            let win = window.outer_size();
            window.set_outer_position(PhysicalPosition::new(
                position.x + (size.width as i32 - win.width as i32) / 2,
                position.y + (size.height as i32 - win.height as i32) / 2,
            ));
        }
        let config = {
            let size = window.inner_size();
            crate::graphics::window_config(
                self.launch.settings.render_execution_policy,
                [size.width.max(1), size.height.max(1)],
            )
        };
        let mut host = match pollster::block_on(NativeUiWindowHost::create_with_config(
            window.clone(),
            config,
        )) {
            Ok(host) => host,
            Err(error) => {
                tracing::error!(%error);
                self.fail(event_loop, format!("runtime graphics host failed: {error}"));
                return;
            }
        };
        host.set_vsync(self.launch.settings.vsync);
        let clear = if self.launch.settings.theme == raf_core::config::Theme::Light {
            [250, 250, 250, 255]
        } else {
            [9, 9, 10, 255]
        };
        self.compositor = Some(NativeEditorCompositor::new(&host.graphics_context(), clear));
        self.session = Some(PlayerSession::new(
            &host,
            PlayerSource::File(self.launch.manifest.clone()),
            self.launch.settings.clone(),
            self.launch.instance,
            self.launch.project_name.clone(),
        ));
        self.input.set_scale_factor(window.scale_factor());
        self.window = Some(window.clone());
        self.host = Some(host);
        window.request_redraw();
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => {
                self.stop(event_loop);
                return;
            }
            WindowEvent::Resized(size) => {
                let minimized = size.width == 0 || size.height == 0
                    || self.window.as_ref().and_then(|window| window.is_minimized()) == Some(true);
                self.update_window_suspension(minimized);
                if !self.minimized {
                    if let Some(host) = &mut self.host {
                        host.resize(size.width, size.height);
                    }
                }
            }
            WindowEvent::Focused(focused) => {
                if let Some(session) = &mut self.session {
                    session.set_focused(*focused);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_position = [position.x as f32, position.y as f32];
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let size = self.window.as_ref().map(|window| window.inner_size());
                if let (Some(size), Some(host)) = (size, self.host.as_mut()) {
                    if let Some(edge) = runtime_resize_edge(
                        self.cursor_position,
                        [size.width as f32, size.height as f32],
                    ) {
                        let _ = host.execute_window_command(UiWindowCommand::BeginResize(edge));
                        return;
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.poll_control(event_loop);
                let frame_started = Instant::now();
                let mut presentation_retry = None;
                if !self.minimized {
                    if let (Some(session), Some(host), Some(compositor)) =
                        (&mut self.session, &mut self.host, &mut self.compositor)
                    {
                        match session.draw(host, compositor, &self.input) {
                            Ok(()) => {
                                self.presentation_warning_active = false;
                                self.presentation_fatal_reported = false;
                            }
                            Err(error) => {
                                // A live runtime that never presented a frame is a
                                // startup failure, even if the device still reports a
                                // recoverable health state. Exit nonzero so the editor
                                // classifies Play as failed instead of waiting.
                                if !session.has_presented_game_frame() {
                                    self.presentation_fatal_reported = true;
                                    tracing::error!(%error, "runtime first frame failed");
                                    self.fail(
                                        event_loop,
                                        format!("runtime first frame failed: {error}"),
                                    );
                                    return;
                                }
                                let health = host.presentation_health();
                                if let PresentationHealth::Failed { fault } = health {
                                    if !self.presentation_fatal_reported {
                                        self.presentation_fatal_reported = true;
                                        tracing::error!(
                                            fault = fault.label(),
                                            %error,
                                            "runtime presentation failed"
                                        );
                                    }
                                    self.fail(
                                        event_loop,
                                        format!("runtime presentation failed: {error}"),
                                    );
                                    return;
                                }
                                if !self.presentation_warning_active {
                                    self.presentation_warning_active = true;
                                    tracing::warn!(
                                        %error,
                                        "runtime presentation interrupted; retrying"
                                    );
                                }
                                if let PresentationHealth::Recovering { next_retry, .. } = health {
                                    presentation_retry = Some(next_retry);
                                }
                            }
                        }
                        for diagnostic in session.drain_diagnostic_events().into_iter().take(16) {
                            match diagnostic.severity {
                                RuntimeDiagnosticSeverity::Error => tracing::error!(
                                    code = %diagnostic.code,
                                    source = %diagnostic.source,
                                    detail = ?diagnostic.detail,
                                    at_ms = diagnostic.at_ms,
                                    "{}",
                                    diagnostic.message
                                ),
                                RuntimeDiagnosticSeverity::Warning => tracing::warn!(
                                    code = %diagnostic.code,
                                    source = %diagnostic.source,
                                    detail = ?diagnostic.detail,
                                    at_ms = diagnostic.at_ms,
                                    "{}",
                                    diagnostic.message
                                ),
                                RuntimeDiagnosticSeverity::Info => tracing::info!(
                                    code = %diagnostic.code,
                                    source = %diagnostic.source,
                                    detail = ?diagnostic.detail,
                                    at_ms = diagnostic.at_ms,
                                    "{}",
                                    diagnostic.message
                                ),
                            }
                            if let Some(peer) = &mut self.peer {
                                let _ = peer.send(RuntimePacket::DiagnosticEvent(diagnostic));
                            }
                        }
                        for message in session.drain_diagnostics().into_iter().take(16) {
                            let lower = message.to_ascii_lowercase();
                            let diagnostic = if lower.starts_with("error:")
                                || lower.contains(" error:")
                                || lower.starts_with("panic")
                            {
                                tracing::error!(%message, "runtime");
                                RuntimeDiagnostic::error("runtime.error", "runtime", message)
                            } else if lower.starts_with("warning:") {
                                tracing::warn!(%message, "runtime");
                                RuntimeDiagnostic::warning("runtime.warning", "runtime", message)
                            } else {
                                tracing::info!(%message, "runtime");
                                RuntimeDiagnostic::info("runtime.info", "runtime", message)
                            };
                            if let Some(peer) = &mut self.peer {
                                let _ = peer.send(RuntimePacket::DiagnosticEvent(diagnostic));
                            }
                        }
                        if self.last_status.elapsed() >= Duration::from_millis(250) {
                            if let Some(peer) = &mut self.peer {
                                let _ = peer.send(RuntimePacket::Status(session.status().clone()));
                                let _ = peer.poll();
                            }
                            self.last_status = Instant::now();
                        }
                    }
                }
                self.input.begin_frame();
                self.last_render = Instant::now();
                if self.session.as_ref().is_some_and(|s| s.should_close()) {
                    self.stop(event_loop);
                    return;
                }
                let now = Instant::now();
                let interval = self.session.as_ref()
                    .map_or(Duration::from_millis(250), |s| s.frame_interval());
                let mut next_frame = (frame_started + interval).max(now);
                if let Some(retry_at) = presentation_retry {
                    next_frame = next_frame.max(retry_at);
                }
                self.next_frame = next_frame;
                return;
            }
            _ => {}
        }
        if self.input.ingest(&event) {
            let input_deadline = self.last_render
                + Duration::from_secs_f64(
                    1.0 / self.launch.settings.runtime.fps_limit.clamp(15, 120) as f64,
                );
            self.next_frame = self.next_frame.min(input_deadline);
            if Instant::now() >= input_deadline {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_control(event_loop);
        if self.session.as_ref().is_some_and(|s| s.should_close()) {
            self.stop(event_loop);
            return;
        }
        if let Some(minimized) = self.window.as_ref().and_then(|window| window.is_minimized()) {
            self.update_window_suspension(minimized);
        }
        let now = Instant::now();
        if self.minimized {
            // Keep the control channel alive without requesting invisible
            // frames or replaying elapsed time after restoring the window.
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(100)));
            return;
        }
        if now >= self.next_frame {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            self.next_frame.max(now + Duration::from_millis(1)),
        ));
    }
}
