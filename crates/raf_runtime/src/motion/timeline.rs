//! Timeline playback: advancing clips, sampling tracks, firing events once per
//! crossing and compiling UI tracks into `raf_ui::motion` keyframe drivers.

use serde_json::{json, Value};
use std::cmp::Ordering;

use raf_core::motion::{sample_track, MotionClip, MotionEvent, MotionTarget};
use raf_core::scene::SceneGraph;

use super::ui_apply::{compile_ui_track, queue_ui_property, PendingUi, UiCompiledTrack};
use super::util::apply_entity_property;

const MAX_EVENT_FIRES_PER_TICK: usize = 4096;
const MAX_EVENT_CATCHUP_OCCURRENCES: u32 = 256;

pub(crate) struct TimelinePlayback {
    pub(crate) reference: String,
    pub(crate) clip: MotionClip,
    pub(crate) elapsed: f32,
    fired_events: Vec<bool>,
    ui_tracks: Vec<Option<UiCompiledTrack>>,
}

impl TimelinePlayback {
    pub(crate) fn new(reference: String, clip: MotionClip) -> Result<Self, String> {
        let mut ui_tracks = Vec::with_capacity(clip.tracks.len());
        for track in &clip.tracks {
            match &track.target {
                MotionTarget::Ui { .. } => {
                    let compiled =
                        compile_ui_track(&track.property, &track.keys, track.easing)?;
                    ui_tracks.push(Some(compiled));
                }
                MotionTarget::Entity { .. } => ui_tracks.push(None),
            }
        }
        let fired_events = vec![false; clip.events.len()];
        Ok(Self {
            reference,
            clip,
            elapsed: 0.0,
            fired_events,
            ui_tracks,
        })
    }

    pub(crate) fn has_target(&self, target: &MotionTarget) -> bool {
        self.clip.tracks.iter().any(|track| &track.target == target)
    }

    /// Advance by `dt` and apply the sampled pose. Returns events paired with
    /// their occurrence time and whether a non-looping clip finished.
    pub(crate) fn tick(
        &mut self,
        dt: f32,
        scene: &mut SceneGraph,
        pending_ui: &mut PendingUi,
    ) -> (Vec<(f32, MotionEvent)>, bool) {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let duration = self.clip.duration;
        if !duration.is_finite() || duration <= 0.0 {
            return (Vec::new(), true);
        }
        let mut emitted: Vec<(f32, MotionEvent)> = Vec::new();
        let finished;
        if self.clip.looping {
            let previous = if self.elapsed.is_finite() {
                self.elapsed.rem_euclid(duration)
            } else {
                0.0
            };
            if dt > 0.0 {
                self.collect_looping_events(previous, dt, duration, &mut emitted);
            }
            let next = if dt > 0.0 {
                (previous + dt).rem_euclid(duration)
            } else {
                previous
            };
            self.elapsed = if next.is_finite() { next } else { 0.0 };
            finished = false;
        } else {
            let previous = if self.elapsed.is_finite() {
                self.elapsed.clamp(0.0, duration)
            } else {
                0.0
            };
            let next = (previous + dt).min(duration);
            if dt > 0.0 {
                self.collect_linear_events(previous, next, duration, &mut emitted);
            }
            self.elapsed = next;
            finished = next >= duration;
        }
        emitted.sort_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(Ordering::Equal)
        });
        let sample_time = self.elapsed;
        for (index, track) in self.clip.tracks.iter().enumerate() {
            match &track.target {
                MotionTarget::Entity { uuid } => {
                    let value = sample_track(track, sample_time);
                    let _ = apply_entity_property(scene, *uuid, &track.property, value);
                }
                MotionTarget::Ui { instance, node } => {
                    if let Some(Some(compiled)) = self.ui_tracks.get(index) {
                        let value = compiled.driver.sample(sample_time);
                        queue_ui_property(
                            pending_ui,
                            instance,
                            node,
                            compiled.property,
                            value,
                        );
                    }
                }
            }
        }
        (emitted, finished)
    }

    fn collect_looping_events(
        &self,
        previous: f32,
        dt: f32,
        duration: f32,
        emitted: &mut Vec<(f32, MotionEvent)>,
    ) {
        let start = f64::from(previous);
        let end = start + f64::from(dt);
        let period = f64::from(duration);
        if period <= f64::EPSILON {
            return;
        }
        for event in &self.clip.events {
            let time = f64::from(event.time);
            if !time.is_finite() || time < 0.0 || time > period {
                continue;
            }
            let first_cycle = if time >= start {
                0.0
            } else {
                ((start - time) / period).ceil().max(0.0)
            };
            let first_cycle = if first_cycle.is_finite() {
                first_cycle as u64
            } else {
                0
            };
            let mut cycle = first_cycle;
            let mut processed = 0u32;
            while processed < MAX_EVENT_CATCHUP_OCCURRENCES {
                let occurrence = time + (cycle as f64) * period;
                if occurrence > end + 1.0e-6 || emitted.len() >= MAX_EVENT_FIRES_PER_TICK {
                    break;
                }
                let at_initial_start = start <= 1.0e-6
                    && time <= 1.0e-6
                    && occurrence <= 1.0e-6
                    && end > start;
                let crossed = (occurrence > start && occurrence <= end) || at_initial_start;
                if crossed {
                    emitted.push((
                        occurrence.max(0.0) as f32,
                        event.clone(),
                    ));
                }
                cycle = cycle.saturating_add(1);
                processed = processed.saturating_add(1);
            }
        }
    }

    fn collect_linear_events(
        &mut self,
        previous: f32,
        next: f32,
        duration: f32,
        emitted: &mut Vec<(f32, MotionEvent)>,
    ) {
        if self.fired_events.len() != self.clip.events.len() {
            self.fired_events = vec![false; self.clip.events.len()];
        }
        for (index, event) in self.clip.events.iter().enumerate() {
            if self.fired_events[index] {
                continue;
            }
            let time = event.time;
            if !time.is_finite() {
                continue;
            }
            let first_tick = previous <= f32::EPSILON && next > previous;
            let crossed = time <= next
                && (time > previous
                    || (first_tick && time <= f32::EPSILON)
                    || (next >= duration && time >= previous));
            if crossed {
                emitted.push((time, event.clone()));
                self.fired_events[index] = true;
            }
        }
    }

    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "reference": self.reference.clone(),
            "clip": self.clip.name.clone(),
            "time": self.elapsed,
            "duration": self.clip.duration,
            "looping": self.clip.looping,
            "tracks": self.clip.tracks.len(),
            "events": self.clip.events.len(),
        })
    }
}
