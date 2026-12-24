//! UI property compilation, sampling through `raf_ui::motion` keyframes and
//! batched document edits through the real `UiGameRuntime::edit` API.

use std::collections::BTreeMap;

use raf_core::motion::{MotionEasing, MotionKey, MotionTarget};
use raf_ui::authoring::{UiEdit, UiNodePatch};
use raf_ui::game_ui::UiGameRuntime;
use raf_ui::motion::{UiCurve, UiKeyframe, UiKeyframeTween};
use raf_ui::UiNode;
use serde_json::{json, Value};

const UI_LINEAR_BEZIER: [f32; 4] = [1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0];
const UI_EASE_IN_BEZIER: [f32; 4] = [1.0 / 3.0, 0.0, 2.0 / 3.0, 0.0];
const UI_EASE_OUT_BEZIER: [f32; 4] = [1.0 / 3.0, 1.0, 2.0 / 3.0, 1.0];
const UI_EASE_IN_OUT_FALLBACK: [f32; 4] = [0.65, 0.0, 0.35, 1.0];

/// UI properties the runtime applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UiProperty {
    Opacity,
    OffsetX,
    OffsetY,
    Visible,
}

impl UiProperty {
    pub(crate) fn parse(property: &str) -> Option<Self> {
        match property {
            "opacity" => Some(Self::Opacity),
            "offset_x" => Some(Self::OffsetX),
            "offset_y" => Some(Self::OffsetY),
            "visible" => Some(Self::Visible),
            _ => None,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Opacity => "opacity",
            Self::OffsetX => "offset_x",
            Self::OffsetY => "offset_y",
            Self::Visible => "visible",
        }
    }
}

/// Final requested UI values for one node during a tick.
#[derive(Debug, Clone, Default)]
pub(crate) struct PendingUiProps {
    opacity: Option<f32>,
    offset_x: Option<f32>,
    offset_y: Option<f32>,
    visible: Option<f32>,
}

impl PendingUiProps {
    pub(crate) fn set(&mut self, property: UiProperty, value: f32) {
        if !value.is_finite() {
            return;
        }
        match property {
            UiProperty::Opacity => self.opacity = Some(value),
            UiProperty::OffsetX => self.offset_x = Some(value),
            UiProperty::OffsetY => self.offset_y = Some(value),
            UiProperty::Visible => self.visible = Some(value),
        }
    }
}

/// Batched UI changes keyed by (instance, node).
pub(crate) type PendingUi = BTreeMap<(String, String), PendingUiProps>;

pub(crate) fn queue_ui_property(
    pending: &mut PendingUi,
    instance: &str,
    node: &str,
    property: UiProperty,
    value: f32,
) {
    if !value.is_finite() {
        return;
    }
    pending
        .entry((instance.to_string(), node.to_string()))
        .or_default()
        .set(property, value);
}

/// Pure curve/keyframe driver used for compiled UI tracks and tweens.
pub(crate) enum UiCurveDriver {
    Keyframes(UiKeyframeTween),
    Step { keys: Vec<(f32, f32)> },
}

impl UiCurveDriver {
    pub(crate) fn sample(&self, time_seconds: f32) -> f32 {
        match self {
            Self::Keyframes(tween) => tween.sample(time_seconds),
            Self::Step { keys } => sample_step_keys(keys, time_seconds),
        }
    }
}

fn sample_step_keys(keys: &[(f32, f32)], time_seconds: f32) -> f32 {
    if keys.is_empty() {
        return 0.0;
    }
    let first = keys[0];
    let last = keys[keys.len() - 1];
    let time = if time_seconds.is_finite() {
        time_seconds
    } else {
        first.0
    };
    if time <= first.0 {
        return first.1;
    }
    if time >= last.0 {
        return last.1;
    }
    let right = keys.partition_point(|(key_time, _)| *key_time <= time);
    if right == 0 {
        first.1
    } else {
        keys[right - 1].1
    }
}

pub(crate) struct UiCompiledTrack {
    pub(crate) property: UiProperty,
    pub(crate) driver: UiCurveDriver,
}

pub(crate) fn compile_ui_track(
    property: &str,
    keys: &[MotionKey],
    easing: MotionEasing,
) -> Result<UiCompiledTrack, String> {
    let property = UiProperty::parse(property).ok_or_else(|| {
        format!("motion.ui_property_unsupported: UI property '{property}' is not supported.")
    })?;
    let driver = compile_ui_keys(keys, easing)?;
    Ok(UiCompiledTrack { property, driver })
}

/// Compile core motion keys into a `UiKeyframeTween` driven sampler.
///
/// Linear, EaseIn, EaseOut, CubicBezier and Spring map to exact UI curves.
/// EaseInOut is represented exactly by splitting each segment at its midpoint
/// with an EaseIn first half and an EaseOut second half. Step is kept as a
/// discrete hold schedule because UI curves are continuous.
pub(crate) fn compile_ui_keys(
    keys: &[MotionKey],
    easing: MotionEasing,
) -> Result<UiCurveDriver, String> {
    if keys.is_empty() {
        return Err("motion.ui_keys_empty: UI property keys must not be empty.".to_string());
    }
    match easing {
        MotionEasing::Step => Ok(UiCurveDriver::Step {
            keys: keys.iter().map(|key| (key.time, key.value[0])).collect(),
        }),
        MotionEasing::EaseInOut => {
            let mut keyframes = Vec::with_capacity(keys.len() * 2);
            for (index, key) in keys.iter().enumerate() {
                if let Some(next) = keys.get(index + 1) {
                    let midpoint_time = (key.time + next.time) * 0.5;
                    if !(midpoint_time > key.time && midpoint_time < next.time) {
                        return Err(
                            "motion.ui_key_order: EaseInOut requires strictly increasing key times."
                                .to_string(),
                        );
                    }
                    let midpoint_value = (key.value[0] + next.value[0]) * 0.5;
                    keyframes.push(UiKeyframe::new(
                        key.time,
                        key.value[0],
                        UiCurve::CubicBezier(UI_EASE_IN_BEZIER),
                    ));
                    keyframes.push(UiKeyframe::new(
                        midpoint_time,
                        midpoint_value,
                        UiCurve::CubicBezier(UI_EASE_OUT_BEZIER),
                    ));
                } else {
                    keyframes.push(UiKeyframe::new(
                        key.time,
                        key.value[0],
                        UiCurve::CubicBezier(UI_LINEAR_BEZIER),
                    ));
                }
            }
            let tween = UiKeyframeTween::new(keyframes)
                .map_err(|error| format!("motion.ui_keyframes: {error}"))?;
            Ok(UiCurveDriver::Keyframes(tween))
        }
        other => {
            let curve = ui_curve_for_easing(other);
            let mut keyframes = Vec::with_capacity(keys.len());
            for (index, key) in keys.iter().enumerate() {
                let segment_curve = if index + 1 < keys.len() {
                    curve
                } else {
                    UiCurve::CubicBezier(UI_LINEAR_BEZIER)
                };
                keyframes.push(UiKeyframe::new(key.time, key.value[0], segment_curve));
            }
            let tween = UiKeyframeTween::new(keyframes)
                .map_err(|error| format!("motion.ui_keyframes: {error}"))?;
            Ok(UiCurveDriver::Keyframes(tween))
        }
    }
}

pub(crate) fn ui_curve_for_easing(easing: MotionEasing) -> UiCurve {
    match easing {
        MotionEasing::Linear => UiCurve::CubicBezier(UI_LINEAR_BEZIER),
        MotionEasing::EaseIn => UiCurve::CubicBezier(UI_EASE_IN_BEZIER),
        MotionEasing::EaseOut => UiCurve::CubicBezier(UI_EASE_OUT_BEZIER),
        MotionEasing::EaseInOut => UiCurve::CubicBezier(UI_EASE_IN_OUT_FALLBACK),
        MotionEasing::Step => UiCurve::CubicBezier(UI_LINEAR_BEZIER),
        MotionEasing::CubicBezier {
            x1,
            y1,
            x2,
            y2,
        } => UiCurve::CubicBezier([x1, y1, x2, y2]),
        MotionEasing::Spring {
            stiffness,
            damping,
            mass,
        } => UiCurve::Spring {
            stiffness,
            damping,
            mass,
        },
    }
}

/// Read the current scalar value of one UI property from the live game UI.
pub(crate) fn read_ui_property(
    ui: &UiGameRuntime,
    instance: &str,
    node: &str,
    property: UiProperty,
) -> Result<f32, String> {
    let item = ui.instances().get(instance).ok_or_else(|| {
        format!("motion.ui_instance_missing: UI instance '{instance}' was not found.")
    })?;
    let target = item.document.find_node(node).ok_or_else(|| {
        format!("motion.ui_node_missing: UI node '{node}' was not found in instance '{instance}'.")
    })?;
    let value = match property {
        UiProperty::Opacity => target.style.opacity,
        UiProperty::OffsetX => read_offset(target, 0).ok_or_else(|| {
            format!(
                "motion.ui_offset_unsupported: UI node '{node}' in instance '{instance}' has neither anchored nor rect layout."
            )
        })?,
        UiProperty::OffsetY => read_offset(target, 1).ok_or_else(|| {
            format!(
                "motion.ui_offset_unsupported: UI node '{node}' in instance '{instance}' has neither anchored nor rect layout."
            )
        })?,
        UiProperty::Visible => {
            if target.hidden {
                0.0
            } else {
                1.0
            }
        }
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!(
            "motion.ui_property_non_finite: UI property '{}' on node '{node}' is not finite.",
            property.name()
        ))
    }
}

fn read_offset(node: &UiNode, axis: usize) -> Option<f32> {
    if let Some(anchored) = &node.layout.anchored {
        return anchored.offset.get(axis).copied();
    }
    if let Some(rect) = &node.layout.rect {
        return Some(if axis == 0 { rect.x } else { rect.y });
    }
    None
}

/// Stateful UI tween driven by a `UiKeyframeTween`.
pub(crate) struct UiTweenState {
    pub(crate) instance: String,
    pub(crate) node: String,
    pub(crate) property: UiProperty,
    driver: UiCurveDriver,
    duration: f32,
    elapsed: f32,
}

impl UiTweenState {
    pub(crate) fn new(
        instance: String,
        node: String,
        property: UiProperty,
        start: f32,
        to: f32,
        duration: f32,
        easing: MotionEasing,
    ) -> Result<Self, String> {
        if !duration.is_finite() || duration <= 0.0 {
            return Err(
                "motion.ui_tween_duration: UI tween duration must be finite and positive."
                    .to_string(),
            );
        }
        let keys = [
            MotionKey {
                time: 0.0,
                value: [start, 0.0, 0.0, 0.0],
            },
            MotionKey {
                time: duration,
                value: [to, 0.0, 0.0, 0.0],
            },
        ];
        let driver = compile_ui_keys(&keys, easing)?;
        Ok(Self {
            instance,
            node,
            property,
            driver,
            duration,
            elapsed: 0.0,
        })
    }

    pub(crate) fn advance(&mut self, dt: f32, pending: &mut PendingUi) {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        self.elapsed = (self.elapsed + dt).min(self.duration);
        let value = self.driver.sample(self.elapsed);
        queue_ui_property(
            pending,
            &self.instance,
            &self.node,
            self.property,
            value,
        );
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    pub(crate) fn matches(&self, target: &MotionTarget) -> bool {
        match target {
            MotionTarget::Ui { instance, node } => {
                *instance == self.instance && *node == self.node
            }
            MotionTarget::Entity { .. } => false,
        }
    }

    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "instance": self.instance.clone(),
            "node": self.node.clone(),
            "property": self.property.name(),
            "time": self.elapsed,
            "duration": self.duration,
        })
    }
}

/// Apply all queued UI property changes using atomic `UiEdit::Patch` batches.
///
/// `UiDocumentUpdate` only exposes text, visibility, enabled state and images,
/// so opacity and layout offsets travel through `UiGameRuntime::edit` with
/// cloned node style/layout snapshots. Edits are chunked to the 128 edit budget
/// of `apply_ui_edits`; missing instances and nodes are skipped safely.
pub(crate) fn apply_pending_ui(ui: &mut UiGameRuntime, pending: PendingUi) {
    let mut grouped: BTreeMap<String, Vec<(String, PendingUiProps)>> = BTreeMap::new();
    for ((instance, node), props) in pending {
        grouped.entry(instance).or_default().push((node, props));
    }
    for (instance, entries) in grouped {
        let mut edits: Vec<UiEdit> = Vec::new();
        for (node_id, props) in entries {
            let edit = {
                let Some(item) = ui.instances().get(&instance) else {
                    continue;
                };
                let Some(node) = item.document.find_node(&node_id) else {
                    continue;
                };
                let mut patch = UiNodePatch::default();
                let mut changed = false;
                if let Some(opacity) = props.opacity {
                    let mut style = node.style.clone();
                    style.opacity = opacity.clamp(0.0, 1.0);
                    patch.style = Some(style);
                    changed = true;
                }
                if props.offset_x.is_some() || props.offset_y.is_some() {
                    let mut layout = node.layout.clone();
                    let mut applied = false;
                    if let Some(anchored) = layout.anchored.as_mut() {
                        if let Some(value) = props.offset_x {
                            anchored.offset[0] = value;
                            applied = true;
                        }
                        if let Some(value) = props.offset_y {
                            anchored.offset[1] = value;
                            applied = true;
                        }
                    } else if let Some(rect) = layout.rect.as_mut() {
                        if let Some(value) = props.offset_x {
                            rect.x = value;
                            applied = true;
                        }
                        if let Some(value) = props.offset_y {
                            rect.y = value;
                            applied = true;
                        }
                    }
                    if applied {
                        patch.layout = Some(layout);
                        changed = true;
                    }
                }
                if let Some(visible) = props.visible {
                    patch.visible = Some(visible >= 0.5);
                    changed = true;
                }
                if changed {
                    Some(UiEdit::Patch {
                        node: node_id,
                        patch,
                    })
                } else {
                    None
                }
            };
            if let Some(edit) = edit {
                edits.push(edit);
                if edits.len() >= 128 {
                    let _ = ui.edit(&instance, &edits);
                    edits.clear();
                }
            }
        }
        if !edits.is_empty() {
            let _ = ui.edit(&instance, &edits);
        }
    }
}