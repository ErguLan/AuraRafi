//! Event-driven frame pacing shared by Scene, CAD, and RafUI composition.
//!
//! Rendering throughput and presentation rate are separate concerns. The
//! scheduler permits an uncapped benchmark lane while normal editor profiles
//! sleep when no visible state changed.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FramePacingProfile {
    Eco,
    Balanced,
    Performance,
    Benchmark,
}

impl Default for FramePacingProfile {
    fn default() -> Self {
        Self::Eco
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FramePacingBudget {
    pub foreground_fps: u16,
    pub background_fps: u16,
    pub passive_fps: u16,
    pub min_resolution_scale: f32,
    pub max_resolution_scale: f32,
    pub event_driven_idle: bool,
}

impl FramePacingBudget {
    pub const fn eco() -> Self {
        Self {
            foreground_fps: 60,
            background_fps: 5,
            passive_fps: 30,
            min_resolution_scale: 0.60,
            max_resolution_scale: 1.0,
            event_driven_idle: true,
        }
    }

    pub const fn balanced() -> Self {
        Self {
            foreground_fps: 120,
            background_fps: 10,
            passive_fps: 60,
            min_resolution_scale: 0.75,
            max_resolution_scale: 1.0,
            event_driven_idle: true,
        }
    }

    pub const fn performance() -> Self {
        Self {
            foreground_fps: 240,
            background_fps: 15,
            passive_fps: 120,
            min_resolution_scale: 0.85,
            max_resolution_scale: 1.0,
            event_driven_idle: true,
        }
    }

    pub const fn benchmark() -> Self {
        Self {
            foreground_fps: 0,
            background_fps: 0,
            passive_fps: 0,
            min_resolution_scale: 1.0,
            max_resolution_scale: 1.0,
            event_driven_idle: false,
        }
    }

    pub const fn for_profile(profile: FramePacingProfile) -> Self {
        match profile {
            FramePacingProfile::Eco => Self::eco(),
            FramePacingProfile::Balanced => Self::balanced(),
            FramePacingProfile::Performance => Self::performance(),
            FramePacingProfile::Benchmark => Self::benchmark(),
        }
    }
}

impl Default for FramePacingBudget {
    fn default() -> Self {
        Self::eco()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FrameInvalidation(u32);

impl FrameInvalidation {
    pub const NONE: Self = Self(0);
    pub const WINDOW: Self = Self(1 << 0);
    pub const DOCUMENT: Self = Self(1 << 1);
    pub const CAMERA: Self = Self(1 << 2);
    pub const POINTER_CAPTURE: Self = Self(1 << 3);
    pub const ANIMATION: Self = Self(1 << 4);
    pub const SIMULATION: Self = Self(1 << 5);
    pub const ASSET_UPLOAD: Self = Self(1 << 6);
    pub const UI: Self = Self(1 << 7);
    pub const OVERLAY: Self = Self(1 << 8);
    pub const EXPLICIT: Self = Self(1 << 9);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// Compact diagnostic label for the last frame request. The scheduler
    /// keeps the full bitset for policy decisions; the editor only needs a
    /// stable human-readable primary cause in its lightweight status line.
    pub const fn primary_label(self) -> &'static str {
        if self.intersects(Self::DOCUMENT) {
            "Scene"
        } else if self.intersects(Self::CAMERA) {
            "Camera"
        } else if self.intersects(Self::SIMULATION) {
            "Sim"
        } else if self.intersects(Self::ASSET_UPLOAD) {
            "Asset"
        } else if self.intersects(Self::WINDOW) {
            "Window"
        } else if self.intersects(Self::POINTER_CAPTURE) {
            "Input"
        } else if self.intersects(Self::OVERLAY) {
            "Overlay"
        } else if self.intersects(Self::ANIMATION) {
            "Anim"
        } else if self.intersects(Self::UI) {
            "UI"
        } else if self.intersects(Self::EXPLICIT) {
            "Explicit"
        } else {
            "Idle"
        }
    }
}

impl std::ops::BitOr for FrameInvalidation {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for FrameInvalidation {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameActivity {
    Idle,
    Passive,
    Interactive,
    Benchmark,
}

impl FrameActivity {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Passive => "Passive",
            Self::Interactive => "Interactive",
            Self::Benchmark => "Benchmark",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FramePermit {
    pub frame_index: u64,
    pub reasons: FrameInvalidation,
    pub activity: FrameActivity,
    pub requested_at_seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct FrameSchedulerMetrics {
    pub frames_permitted: u64,
    pub idle_frames_skipped: u64,
    pub paced_frames_deferred: u64,
    /// CPU time measured from the scheduler permit until presentation.
    ///
    /// This is the renderer/compositor work window. The editor also records
    /// the end-to-end redraw time separately so input, retained UI sync and
    /// other pre-frame work cannot hide behind this value.
    pub last_frame_cpu_ms: f32,
    /// End-to-end CPU time measured by the native event-loop redraw.
    #[serde(default)]
    pub last_frame_total_cpu_ms: f32,
    pub last_frame_gpu_ms: f32,
    pub last_present_seconds: f64,
    /// Smoothed presentation rate measured from completed frames.
    ///
    /// This is deliberately separate from the configured frame budget. The
    /// budget is a ceiling; this value describes what the editor actually
    /// presented while it was active.
    pub presented_fps: f32,
    /// Effective scheduler ceiling for the most recently permitted frame.
    #[serde(default)]
    pub target_fps: u16,
    /// Ceiling before a native presentation constraint (for example VSync)
    /// is applied.
    #[serde(default)]
    pub requested_target_fps: u16,
    /// Latest active frame interval. Idle gaps are deliberately excluded.
    #[serde(default)]
    pub frame_time_ms: f32,
    /// Rolling 95th percentile of active frame intervals.
    #[serde(default)]
    pub p95_frame_time_ms: f32,
    /// Frames that exceeded 150% of their active pacing budget.
    #[serde(default)]
    pub hitch_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DynamicResolutionController {
    scale: f32,
    smoothed_frame_ms: f32,
    under_budget_frames: u16,
    #[serde(default = "default_resolution_limits")]
    resolution_limits: [f32; 2],
    #[serde(default)]
    override_profile_minimum: bool,
}

fn default_resolution_limits() -> [f32; 2] {
    [0.60, 1.0]
}

impl Default for DynamicResolutionController {
    fn default() -> Self {
        Self {
            scale: 1.0,
            smoothed_frame_ms: 0.0,
            under_budget_frames: 0,
            resolution_limits: default_resolution_limits(),
            override_profile_minimum: false,
        }
    }
}

impl DynamicResolutionController {
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Sets project-local resolution limits without changing frame pacing.
    /// Explicit efficiency mode may lower the profile's minimum scale.
    pub fn set_resolution_limits(
        &mut self,
        min: f32,
        max: f32,
        override_profile_minimum: bool,
    ) -> bool {
        let max = if max.is_finite() {
            max.clamp(0.35, 1.0)
        } else {
            1.0
        };
        let min = if min.is_finite() {
            min.clamp(0.35, max)
        } else {
            0.60_f32.min(max)
        };
        if self.resolution_limits == [min, max]
            && self.override_profile_minimum == override_profile_minimum
        {
            return false;
        }
        self.resolution_limits = [min, max];
        self.override_profile_minimum = override_profile_minimum;
        self.scale = self.scale.clamp(min, max);
        self.under_budget_frames = 0;
        true
    }

    fn effective_resolution_limits(&self, budget: FramePacingBudget) -> (f32, f32) {
        let max = budget
            .max_resolution_scale
            .min(self.resolution_limits[1])
            .clamp(0.35, 1.0);
        let min = if self.override_profile_minimum {
            self.resolution_limits[0]
        } else {
            budget.min_resolution_scale.max(self.resolution_limits[0])
        }
        .min(max);
        (min, max)
    }

    pub fn reset(&mut self, budget: FramePacingBudget) {
        self.scale = self.effective_resolution_limits(budget).1;
        self.smoothed_frame_ms = 0.0;
        self.under_budget_frames = 0;
    }

    pub fn update(
        &mut self,
        budget: FramePacingBudget,
        activity: FrameActivity,
        cpu_ms: f32,
        gpu_ms: f32,
    ) -> f32 {
        let (min_resolution_scale, max_resolution_scale) = self.effective_resolution_limits(budget);
        if budget.foreground_fps == 0 {
            self.scale = max_resolution_scale;
            return self.scale;
        }
        let measured = cpu_ms.max(gpu_ms).max(0.0);
        if measured <= f32::EPSILON {
            return self.scale.clamp(min_resolution_scale, max_resolution_scale);
        }
        self.smoothed_frame_ms = if self.smoothed_frame_ms <= f32::EPSILON {
            measured
        } else {
            self.smoothed_frame_ms * 0.86 + measured * 0.14
        };
        let fps = match activity {
            FrameActivity::Passive => budget.passive_fps,
            FrameActivity::Idle | FrameActivity::Interactive => budget.foreground_fps,
            FrameActivity::Benchmark => 0,
        };
        if fps == 0 {
            self.scale = max_resolution_scale;
            return self.scale;
        }
        let target_ms = 1000.0 / f32::from(fps);
        if self.smoothed_frame_ms > target_ms * 1.08 {
            let pressure = (target_ms / self.smoothed_frame_ms)
                .sqrt()
                .clamp(0.82, 0.96);
            self.scale = (self.scale * pressure).max(min_resolution_scale);
            self.under_budget_frames = 0;
        } else if self.smoothed_frame_ms < target_ms * 0.70 {
            self.under_budget_frames = self.under_budget_frames.saturating_add(1);
            let recovery_delay = if activity == FrameActivity::Interactive {
                45
            } else {
                24
            };
            if self.under_budget_frames >= recovery_delay {
                self.scale = (self.scale + 0.025).min(max_resolution_scale);
                self.under_budget_frames = 0;
            }
        } else {
            self.under_budget_frames = 0;
        }
        self.scale = self.scale.clamp(min_resolution_scale, max_resolution_scale);
        self.scale
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameScheduler {
    profile: FramePacingProfile,
    budget: FramePacingBudget,
    /// Optional user ceiling from EngineSettings. `Some(0)` means uncapped
    /// while the window is focused; `None` keeps the profile default.
    #[serde(default)]
    frame_limit: Option<u16>,
    /// Refresh rate of the active native presentation target. When VSync is
    /// active, the scheduler must not submit work faster than this cadence.
    #[serde(default)]
    present_refresh_hz: Option<u16>,
    pending: FrameInvalidation,
    continuous: FrameInvalidation,
    window_focused: bool,
    suspended: bool,
    next_frame_index: u64,
    next_present_seconds: f64,
    metrics: FrameSchedulerMetrics,
    #[serde(skip, default = "empty_frame_intervals")]
    frame_intervals_ms: [f32; 120],
    #[serde(skip)]
    frame_interval_cursor: usize,
    #[serde(skip)]
    frame_interval_len: usize,
}

fn empty_frame_intervals() -> [f32; 120] {
    [0.0; 120]
}

impl Default for FrameScheduler {
    fn default() -> Self {
        Self::new(FramePacingProfile::Eco)
    }
}

impl FrameScheduler {
    pub fn new(profile: FramePacingProfile) -> Self {
        Self {
            profile,
            budget: FramePacingBudget::for_profile(profile),
            frame_limit: None,
            present_refresh_hz: None,
            pending: FrameInvalidation::WINDOW | FrameInvalidation::EXPLICIT,
            continuous: FrameInvalidation::NONE,
            window_focused: true,
            suspended: false,
            next_frame_index: 1,
            next_present_seconds: 0.0,
            metrics: FrameSchedulerMetrics::default(),
            frame_intervals_ms: [0.0; 120],
            frame_interval_cursor: 0,
            frame_interval_len: 0,
        }
    }

    pub fn profile(&self) -> FramePacingProfile {
        self.profile
    }

    pub fn budget(&self) -> FramePacingBudget {
        self.budget
    }

    pub fn frame_limit(&self) -> Option<u16> {
        self.frame_limit
    }

    pub fn present_refresh_hz(&self) -> Option<u16> {
        self.present_refresh_hz
    }

    /// Synchronizes pacing with the native swapchain. A missing or zero rate
    /// means that no presentation-side ceiling is known.
    pub fn set_present_refresh_hz(&mut self, refresh_hz: Option<u16>) {
        let refresh_hz = refresh_hz.filter(|value| *value > 0);
        if self.present_refresh_hz == refresh_hz {
            return;
        }
        self.present_refresh_hz = refresh_hz;
        self.next_present_seconds = 0.0;
        self.request(FrameInvalidation::WINDOW);
    }

    pub fn set_frame_limit(&mut self, fps_limit: u32) {
        let next = if fps_limit == 0 {
            Some(0)
        } else {
            Some(fps_limit.clamp(15, 240) as u16)
        };
        if self.frame_limit == next {
            return;
        }
        self.frame_limit = next;
        self.rebuild_effective_budget();
        self.next_present_seconds = 0.0;
        self.request(FrameInvalidation::EXPLICIT);
    }

    pub fn metrics(&self) -> FrameSchedulerMetrics {
        self.metrics
    }

    pub fn pending(&self) -> FrameInvalidation {
        self.pending | self.continuous
    }

    pub fn set_profile(&mut self, profile: FramePacingProfile) {
        if self.profile == profile {
            return;
        }
        self.profile = profile;
        self.rebuild_effective_budget();
        self.next_present_seconds = 0.0;
        self.request(FrameInvalidation::EXPLICIT);
    }

    pub fn set_window_focused(&mut self, focused: bool) {
        if self.window_focused != focused {
            self.window_focused = focused;
            self.request(FrameInvalidation::WINDOW);
        }
    }

    /// Current window-focus state used by the pacing policy.
    pub fn window_focused(&self) -> bool {
        self.window_focused
    }

    pub fn set_suspended(&mut self, suspended: bool) {
        if self.suspended == suspended {
            return;
        }
        self.suspended = suspended;
        if !suspended {
            self.next_present_seconds = 0.0;
            self.request(FrameInvalidation::WINDOW);
        }
    }

    /// True while the window is minimized and frame permits are withheld.
    pub fn suspended(&self) -> bool {
        self.suspended
    }

    pub fn request(&mut self, reason: FrameInvalidation) {
        self.pending.insert(reason);
    }

    pub fn set_continuous(&mut self, reason: FrameInvalidation, active: bool) {
        if active {
            self.continuous.insert(reason);
        } else {
            self.continuous.remove(reason);
        }
    }

    pub fn request_frame(&mut self, now_seconds: f64) -> Option<FramePermit> {
        if self.suspended {
            self.metrics.idle_frames_skipped = self.metrics.idle_frames_skipped.saturating_add(1);
            return None;
        }

        let reasons = self.pending | self.continuous;
        let benchmark = self.profile == FramePacingProfile::Benchmark;
        if reasons.is_empty() && self.budget.event_driven_idle && !benchmark {
            self.metrics.idle_frames_skipped = self.metrics.idle_frames_skipped.saturating_add(1);
            return None;
        }

        let activity = if benchmark {
            FrameActivity::Benchmark
        } else if reasons.intersects(FrameInvalidation::CAMERA | FrameInvalidation::POINTER_CAPTURE)
        {
            FrameActivity::Interactive
        } else if !self.continuous.is_empty() {
            FrameActivity::Passive
        } else {
            FrameActivity::Idle
        };
        let requested_fps = self.target_fps(activity);
        let fps = self.effective_target_fps(activity);
        self.metrics.requested_target_fps = requested_fps;
        self.metrics.target_fps = fps;
        if fps > 0 && now_seconds + f64::EPSILON < self.next_present_seconds {
            self.metrics.paced_frames_deferred =
                self.metrics.paced_frames_deferred.saturating_add(1);
            return None;
        }

        let permit = FramePermit {
            frame_index: self.next_frame_index,
            reasons,
            activity,
            requested_at_seconds: now_seconds.max(0.0),
        };
        self.next_frame_index = self.next_frame_index.wrapping_add(1).max(1);
        self.pending = FrameInvalidation::NONE;
        self.metrics.frames_permitted = self.metrics.frames_permitted.saturating_add(1);
        if fps > 0 {
            self.next_present_seconds = permit.requested_at_seconds + 1.0 / f64::from(fps);
        } else {
            self.next_present_seconds = permit.requested_at_seconds;
        }
        Some(permit)
    }

    pub fn finish_frame(
        &mut self,
        permit: FramePermit,
        presented_at_seconds: f64,
        cpu_ms: f32,
        gpu_ms: f32,
        total_cpu_ms: f32,
    ) {
        let presented_at_seconds = presented_at_seconds.max(permit.requested_at_seconds);
        let previous_present_seconds = self.metrics.last_present_seconds;
        let interval = presented_at_seconds - previous_present_seconds;

        // Event-driven idle time is not a rendered frame interval. Reset the
        // rolling presentation samples so opening a panel after being idle
        // does not keep showing stale FPS/P95 values from before the pause.
        let idle_gap = permit.requested_at_seconds - previous_present_seconds > 0.5;
        if previous_present_seconds > 0.0 && interval.is_finite() && idle_gap {
            self.metrics.presented_fps = 0.0;
            self.metrics.frame_time_ms = 0.0;
            self.metrics.p95_frame_time_ms = 0.0;
            self.frame_intervals_ms.fill(0.0);
            self.frame_interval_cursor = 0;
            self.frame_interval_len = 0;
        }

        // Active intervals are the only samples used for FPS/P95/hitch
        // diagnostics. Long gaps are intentionally excluded above.
        if previous_present_seconds > 0.0
            && interval.is_finite()
            && interval > 0.0001
            && !idle_gap
        {
            let frame_time_ms = (interval * 1000.0) as f32;
            self.metrics.frame_time_ms = frame_time_ms;
            self.frame_intervals_ms[self.frame_interval_cursor] = frame_time_ms;
            self.frame_interval_cursor =
                (self.frame_interval_cursor + 1) % self.frame_intervals_ms.len();
            self.frame_interval_len =
                (self.frame_interval_len + 1).min(self.frame_intervals_ms.len());
            // Count presentations per elapsed time. Averaging reciprocal
            // intervals overweights near-simultaneous presents after a stall.
            let count = self.frame_interval_len.min(16);
            let capacity = self.frame_intervals_ms.len();
            let elapsed_ms: f32 = (1..=count)
                .map(|i| self.frame_intervals_ms[(self.frame_interval_cursor + capacity - i) % capacity])
                .sum();
            self.metrics.presented_fps = 1000.0 * count as f32 / elapsed_ms;
            if self.frame_interval_len >= 8 && permit.frame_index % 15 == 0 {
                let mut samples = self.frame_intervals_ms;
                let active = &mut samples[..self.frame_interval_len];
                active.sort_by(f32::total_cmp);
                let p95_index = ((active.len() - 1) * 95) / 100;
                self.metrics.p95_frame_time_ms = active[p95_index];
            }
            let target_fps = self.effective_target_fps(permit.activity);
            if target_fps > 0 && frame_time_ms > (1000.0 / f32::from(target_fps)) * 1.5 {
                self.metrics.hitch_count = self.metrics.hitch_count.saturating_add(1);
            }
        }
        self.metrics.last_present_seconds = presented_at_seconds;
        self.metrics.last_frame_cpu_ms = cpu_ms.max(0.0);
        self.metrics.last_frame_total_cpu_ms = if total_cpu_ms.is_finite() && total_cpu_ms > 0.0 {
            total_cpu_ms
        } else {
            cpu_ms.max(0.0)
        };
        self.metrics.last_frame_gpu_ms = gpu_ms.max(0.0);
    }

    pub fn seconds_until_next_frame(&self, now_seconds: f64) -> Option<f64> {
        if self.suspended {
            return None;
        }
        let reasons = self.pending | self.continuous;
        if reasons.is_empty()
            && self.budget.event_driven_idle
            && self.profile != FramePacingProfile::Benchmark
        {
            return None;
        }
        Some((self.next_present_seconds - now_seconds).max(0.0))
    }

    fn target_fps(&self, activity: FrameActivity) -> u16 {
        if activity == FrameActivity::Benchmark {
            return 0;
        }
        // Active camera/keyboard work is interactive even if the platform focus
        // event is stale. Do not strand an editing gesture on the 5 FPS
        // background ceiling; idle/passive background frames still throttle.
        if !self.window_focused && activity != FrameActivity::Interactive {
            let background_limit = self
                .frame_limit
                .filter(|limit| *limit > 0)
                .unwrap_or(u16::MAX);
            return self.budget.background_fps.min(background_limit);
        }
        let profile_fps = match activity {
            FrameActivity::Idle | FrameActivity::Interactive => self.budget.foreground_fps,
            FrameActivity::Passive => self.budget.passive_fps,
            FrameActivity::Benchmark => 0,
        };
        match self.frame_limit {
            Some(0) if activity == FrameActivity::Passive => self.budget.passive_fps,
            Some(0) => 0,
            Some(limit) if profile_fps == 0 => limit,
            Some(limit) => profile_fps.min(limit),
            None => profile_fps,
        }
    }

    fn effective_target_fps(&self, activity: FrameActivity) -> u16 {
        let target_fps = self.target_fps(activity);
        if target_fps == 0 {
            // `0` is the user's uncapped request, but an uncapped scheduler
            // still has nothing useful to gain by submitting faster than a
            // VSync swapchain. Benchmark mode is the explicit exception:
            // keep it truly uncapped for profiling.
            return (activity != FrameActivity::Benchmark)
                .then_some(self.present_refresh_hz)
                .flatten()
                .unwrap_or(0);
        }
        self.present_refresh_hz
            .map(|refresh_hz| target_fps.min(refresh_hz))
            .unwrap_or(target_fps)
    }

    fn rebuild_effective_budget(&mut self) {
        self.budget = FramePacingBudget::for_profile(self.profile);
        if self.profile == FramePacingProfile::Benchmark {
            return;
        }
        let Some(limit) = self.frame_limit else {
            return;
        };
        if limit == 0 {
            // Unlimited applies to the interactive viewport. RafUI motion is
            // intentionally bounded: static UI remains event-driven and a
            // menu transition gains nothing from consuming thousands of FPS.
            self.budget.foreground_fps = 0;
            self.budget.passive_fps = FramePacingBudget::performance().passive_fps;
        } else {
            // An explicit user limit is authoritative. Profiles still own
            // resolution and background policy, but may not silently clamp a
            // requested 120/240 Hz viewport back to Eco's 60 Hz.
            self.budget.foreground_fps = limit;
            self.budget.passive_fps = limit.min(FramePacingBudget::performance().passive_fps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permit(requested_at_seconds: f64) -> FramePermit {
        FramePermit {
            frame_index: 1,
            reasons: FrameInvalidation::EXPLICIT,
            activity: FrameActivity::Interactive,
            requested_at_seconds,
        }
    }

    #[test]
    fn measures_completed_presentation_rate() {
        let mut scheduler = FrameScheduler::default();
        scheduler.finish_frame(permit(0.016), 0.016, 0.0, 0.0, 0.0);
        scheduler.finish_frame(permit(0.032), 0.032, 0.0, 0.0, 0.0);

        assert!((scheduler.metrics().presented_fps - 62.5).abs() < 0.01);
    }

    #[test]
    fn presentation_rate_counts_bursts_and_slow_render_work() {
        let mut scheduler = FrameScheduler::default();
        for t in [1.0, 1.001, 1.040] {
            scheduler.finish_frame(permit(t), t, 0.0, 0.0, 0.0);
        }
        assert!((scheduler.metrics().presented_fps - 50.0).abs() < 0.01);
        scheduler.finish_frame(permit(1.041), 1.740, 0.0, 0.0, 0.0);
        assert_eq!(scheduler.metrics().frame_time_ms, 700.0);
    }

    #[test]
    fn keeps_render_and_end_to_end_cpu_samples_distinct() {
        let mut scheduler = FrameScheduler::default();
        scheduler.finish_frame(permit(0.016), 0.016, 1.5, 0.0, 4.0);

        assert_eq!(scheduler.metrics().last_frame_cpu_ms, 1.5);
        assert_eq!(scheduler.metrics().last_frame_total_cpu_ms, 4.0);
    }

    #[test]
    fn ignores_event_driven_idle_gap() {
        let mut scheduler = FrameScheduler::default();
        scheduler.finish_frame(permit(0.016), 0.016, 0.0, 0.0, 0.0);
        scheduler.finish_frame(permit(2.016), 2.016, 0.0, 0.0, 0.0);

        assert_eq!(scheduler.metrics().presented_fps, 0.0);
    }

    #[test]
    fn resets_active_rate_after_event_driven_idle_gap() {
        let mut scheduler = FrameScheduler::default();
        scheduler.finish_frame(permit(0.016), 0.016, 0.0, 0.0, 0.0);
        scheduler.finish_frame(permit(0.032), 0.032, 0.0, 0.0, 0.0);
        assert!(scheduler.metrics().presented_fps > 0.0);

        scheduler.finish_frame(permit(2.032), 2.032, 0.0, 0.0, 0.0);
        assert_eq!(scheduler.metrics().presented_fps, 0.0);
        assert_eq!(scheduler.metrics().frame_time_ms, 0.0);
        assert_eq!(scheduler.metrics().p95_frame_time_ms, 0.0);
    }

    #[test]
    fn explicit_limit_is_not_clamped_by_hidden_profile() {
        let mut scheduler = FrameScheduler::default();
        scheduler.set_frame_limit(240);

        assert_eq!(scheduler.budget().foreground_fps, 240);
        assert_eq!(scheduler.target_fps(FrameActivity::Interactive), 240);
        assert_eq!(scheduler.target_fps(FrameActivity::Passive), 120);
    }

    #[test]
    fn presentation_refresh_caps_scheduler_without_losing_requested_limit() {
        let mut scheduler = FrameScheduler::default();
        scheduler.set_frame_limit(240);
        scheduler.set_present_refresh_hz(Some(60));

        assert!(scheduler.request_frame(0.0).is_some());
        assert_eq!(scheduler.metrics().requested_target_fps, 240);
        assert_eq!(scheduler.metrics().target_fps, 60);
        assert_eq!(scheduler.present_refresh_hz(), Some(60));
    }

    #[test]
    fn refresh_cap_prevents_normal_vsync_frames_from_being_hitches() {
        let mut scheduler = FrameScheduler::default();
        scheduler.set_frame_limit(240);
        scheduler.set_present_refresh_hz(Some(60));
        scheduler.finish_frame(permit(0.016), 0.016, 0.0, 0.0, 0.0);
        scheduler.finish_frame(permit(0.032), 0.032, 0.0, 0.0, 0.0);

        assert_eq!(scheduler.metrics().hitch_count, 0);
    }

    #[test]
    fn unlimited_request_is_still_bound_by_vsync() {
        let mut scheduler = FrameScheduler::default();
        scheduler.set_frame_limit(0);
        scheduler.set_present_refresh_hz(Some(60));

        assert!(scheduler.request_frame(0.0).is_some());
        assert_eq!(scheduler.metrics().requested_target_fps, 0);
        assert_eq!(scheduler.metrics().target_fps, 60);
    }

    #[test]
    fn minimized_window_withholds_permits_until_restored() {
        let mut scheduler = FrameScheduler::default();
        scheduler.set_suspended(true);
        assert!(scheduler.suspended());
        assert!(scheduler.request_frame(1.0).is_none());

        scheduler.set_suspended(false);
        assert!(!scheduler.suspended());
        let permit = scheduler.request_frame(2.0).expect("restore permits a frame");
        assert!(permit.reasons.contains(FrameInvalidation::WINDOW));
    }

    #[test]
    fn static_ui_returns_to_event_driven_idle() {
        let mut scheduler = FrameScheduler::default();
        scheduler.set_frame_limit(240);
        assert!(scheduler.request_frame(0.0).is_some());

        assert_eq!(scheduler.seconds_until_next_frame(1.0), None);
    }

    #[test]
    fn project_resolution_limits_bound_adaptation_without_changing_frame_pacing() {
        let budget = FramePacingBudget::eco();
        let mut controller = DynamicResolutionController::default();
        assert!(controller.set_resolution_limits(0.50, 0.85, true));
        controller.reset(budget);
        assert_eq!(controller.scale(), 0.85);

        for _ in 0..12 {
            controller.update(budget, FrameActivity::Interactive, 50.0, 0.0);
        }
        assert!((0.50..=0.85).contains(&controller.scale()));
        assert!((controller.scale() - 0.50).abs() < f32::EPSILON);
        assert_eq!(budget.foreground_fps, 60);

        let performance_budget = FramePacingBudget::performance();
        controller.reset(performance_budget);
        for _ in 0..12 {
            controller.update(performance_budget, FrameActivity::Interactive, 100.0, 0.0);
        }
        assert_eq!(controller.scale(), 0.50);

        assert!(controller.set_resolution_limits(1.0, 1.0, false));
        controller.update(budget, FrameActivity::Interactive, 50.0, 0.0);
        assert_eq!(controller.scale(), 1.0);

        assert!(controller.set_resolution_limits(0.60, 1.0, false));
        controller.reset(performance_budget);
        for _ in 0..12 {
            controller.update(performance_budget, FrameActivity::Interactive, 100.0, 0.0);
        }
        assert_eq!(controller.scale(), 0.85);
    }
}
