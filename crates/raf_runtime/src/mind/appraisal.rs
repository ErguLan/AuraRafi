//! Emotion decay and subjective appraisal.

use super::agent::{EmotionState, MindAgent};

fn clamp_to_channel(value: f32, min: f32, max: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    if min.is_finite() && max.is_finite() && min <= max {
        value.clamp(min, max)
    } else {
        value
    }
}

/// Move every continuous channel toward its baseline using channel decay plus
/// the remaining appraisal impulse window.
pub(crate) fn decay_emotions(agent: &mut MindAgent, dt: f32) {
    let Some(profile) = agent.profile.clone() else {
        return;
    };
    let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    for channel in &profile.emotions {
        let min = channel.min;
        let max = channel.max;
        let baseline =
            if min.is_finite() && max.is_finite() && min <= max && channel.baseline.is_finite() {
                channel.baseline.clamp(min, max)
            } else if channel.baseline.is_finite() {
                channel.baseline
            } else {
                0.0
            };
        let base_rate = if channel.decay_per_second.is_finite() {
            channel.decay_per_second.max(0.0)
        } else {
            0.0
        };
        let state = agent
            .emotions
            .entry(channel.name.clone())
            .or_insert_with(|| EmotionState {
                value: baseline,
                impulse_rate: 0.0,
                impulse_remaining: 0.0,
            });
        if !state.value.is_finite() {
            state.value = baseline;
        }
        if !state.impulse_rate.is_finite() {
            state.impulse_rate = 0.0;
        }
        if !state.impulse_remaining.is_finite() {
            state.impulse_remaining = 0.0;
        }
        if dt > 0.0 {
            let extra_rate = if state.impulse_remaining > 0.0 {
                state.impulse_rate.max(0.0)
            } else {
                0.0
            };
            let step = (base_rate + extra_rate) * dt;
            if step.is_finite() && step > 0.0 {
                if state.value > baseline {
                    state.value = (state.value - step).max(baseline);
                } else if state.value < baseline {
                    state.value = (state.value + step).min(baseline);
                }
            }
            if state.impulse_remaining > 0.0 {
                state.impulse_remaining = (state.impulse_remaining - dt).max(0.0);
                if state.impulse_remaining <= 1.0e-6 {
                    state.impulse_remaining = 0.0;
                    state.impulse_rate = 0.0;
                }
            }
        }
        state.value = clamp_to_channel(state.value, min, max);
    }
}

/// Apply every matching appraisal rule once for a stimulus kind and strength.
///
/// Returns true when at least one rule matched an emotion channel.
pub(crate) fn apply_stimulus(agent: &mut MindAgent, kind: &str, strength: f32) -> bool {
    let Some(profile) = agent.profile.clone() else {
        return false;
    };
    if !strength.is_finite() || strength == 0.0 {
        return false;
    }
    let mut matched = false;
    for rule in &profile.appraisal {
        if !rule.stimulus.eq_ignore_ascii_case(kind) {
            continue;
        }
        let Some(channel) = profile.channel(&rule.channel) else {
            continue;
        };
        if !rule.gain.is_finite() {
            continue;
        }
        let raw_delta = rule.gain * strength;
        if !raw_delta.is_finite() {
            continue;
        }
        let min = channel.min;
        let max = channel.max;
        let baseline =
            if min.is_finite() && max.is_finite() && min <= max && channel.baseline.is_finite() {
                channel.baseline.clamp(min, max)
            } else {
                0.0
            };
        let Some(state) = agent.emotions.get_mut(&rule.channel) else {
            continue;
        };
        let before = if state.value.is_finite() {
            state.value
        } else {
            baseline
        };
        let after = clamp_to_channel(before + raw_delta, min, max);
        state.value = after;
        let applied_delta = after - before;
        if rule.decay_seconds.is_finite()
            && rule.decay_seconds > 0.0
            && applied_delta.abs() > 1.0e-6
        {
            let rate = applied_delta.abs() / rule.decay_seconds;
            if state.impulse_remaining > 0.0 {
                state.impulse_rate = state.impulse_rate.max(rate);
                state.impulse_remaining = state.impulse_remaining.max(rule.decay_seconds);
            } else {
                state.impulse_rate = rate;
                state.impulse_remaining = rule.decay_seconds;
            }
        }
        matched = true;
    }
    matched
}

/// Sound and alarm stimuli propagate socially between agents.
pub(crate) fn is_social_kind(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("sound") || kind.eq_ignore_ascii_case("alarm")
}

/// Stimuli remembered as the latest threat source for fleeing.
pub(crate) fn is_threat_kind(kind: &str) -> bool {
    let kind = kind.trim();
    is_social_kind(kind)
        || ["threat", "danger", "damage", "attack", "hit", "hurt"]
            .iter()
            .any(|candidate| kind.eq_ignore_ascii_case(candidate))
}
