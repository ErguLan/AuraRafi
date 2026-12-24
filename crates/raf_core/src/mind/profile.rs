//! Data-driven RafMind profile schema and validation.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::validation::{
    validate_finite, validate_label, validate_non_negative, validate_reference,
};
use super::{MAX_MIND_EMOTION_WEIGHT, MIND_FORMAT_VERSION};

const MAX_MIND_PROFILE_CHANNELS: usize = 64;
const MAX_MIND_APPRAISAL_RULES: usize = 128;
const MAX_MIND_PROFILE_ACTIONS: usize = 64;
const MAX_MIND_METADATA_BYTES: usize = 2048;

/// One continuous emotional channel defined purely as profile data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmotionChannelProfile {
    /// Arbitrary channel name, for example `fear` or `curiosity`.
    pub name: String,
    /// Resting value approached when no stimulus is active.
    pub baseline: f32,
    /// Lower bound while clamped.
    pub min: f32,
    /// Upper bound while clamped.
    pub max: f32,
    /// Base return rate toward `baseline` in value units per second.
    pub decay_per_second: f32,
    /// Subjective salience multiplier applied to this channel in action utility.
    /// Defaults to `1.0` so profiles without weights keep authored behavior.
    pub weight: f32,
}

impl Default for EmotionChannelProfile {
    fn default() -> Self {
        Self {
            name: "emotion".to_string(),
            baseline: 0.0,
            min: 0.0,
            max: 1.0,
            decay_per_second: 0.1,
            weight: 1.0,
        }
    }
}

impl EmotionChannelProfile {
    /// Validate the channel name, range and decay setup.
    pub fn validate(&self) -> Result<(), String> {
        validate_label("Emotion channel name", &self.name)?;
        validate_finite("Emotion channel baseline", self.baseline)?;
        validate_finite("Emotion channel min", self.min)?;
        validate_finite("Emotion channel max", self.max)?;
        validate_non_negative("Emotion channel decay_per_second", self.decay_per_second)?;
        validate_finite("Emotion channel weight", self.weight)?;
        if !(0.0..=MAX_MIND_EMOTION_WEIGHT).contains(&self.weight) {
            return Err(format!(
                "Emotion channel '{}' weight must lie in 0..={MAX_MIND_EMOTION_WEIGHT}.",
                self.name
            ));
        }
        if self.min > self.max {
            return Err(format!(
                "Emotion channel '{}' has min greater than max.",
                self.name
            ));
        }
        if !(self.min..=self.max).contains(&self.baseline) {
            return Err(format!(
                "Emotion channel '{}' baseline must lie inside min..=max.",
                self.name
            ));
        }
        Ok(())
    }

    /// Clamp a value into this channel's authored range.
    pub fn clamp(&self, value: f32) -> f32 {
        if !value.is_finite() || self.min > self.max {
            return self.baseline;
        }
        value.clamp(self.min, self.max)
    }
}

/// Maps one stimulus kind onto one emotional channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppraisalRule {
    /// Stimulus kind matched case-insensitively.
    pub stimulus: String,
    /// Emotional channel name to adjust.
    pub channel: String,
    /// Value gain per unit of stimulus strength.
    pub gain: f32,
    /// Extra decay window in seconds; zero uses only the channel decay rate.
    pub decay_seconds: f32,
}

impl Default for AppraisalRule {
    fn default() -> Self {
        Self {
            stimulus: String::new(),
            channel: String::new(),
            gain: 0.0,
            decay_seconds: 0.0,
        }
    }
}

impl AppraisalRule {
    /// Validate the rule and check that the referenced channel exists.
    pub fn validate(&self, channels: &HashSet<&str>) -> Result<(), String> {
        validate_label("Appraisal stimulus", &self.stimulus)?;
        validate_label("Appraisal channel", &self.channel)?;
        validate_finite("Appraisal gain", self.gain)?;
        validate_non_negative("Appraisal decay_seconds", self.decay_seconds)?;
        if !channels.contains(self.channel.as_str()) {
            return Err(format!(
                "Appraisal rule references unknown emotion channel '{}'.",
                self.channel
            ));
        }
        Ok(())
    }
}

/// Optional authoring metadata that never affects simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MindDocumentMetadata {
    /// Tool that last wrote the document.
    pub generator: String,
    /// Free-form author notes.
    pub notes: String,
}

impl Default for MindDocumentMetadata {
    fn default() -> Self {
        Self {
            generator: Self::default_generator(),
            notes: String::new(),
        }
    }
}

impl MindDocumentMetadata {
    fn default_generator() -> String {
        format!("AuraRafi {}", env!("CARGO_PKG_VERSION"))
    }

    /// True when every metadata field matches the default value.
    pub fn is_default(&self) -> bool {
        self.generator == Self::default_generator() && self.notes.is_empty()
    }

    /// Validate metadata length and control characters.
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [("generator", &self.generator), ("notes", &self.notes)] {
            if value.len() > MAX_MIND_METADATA_BYTES {
                return Err(format!(
                    "Mind document {label} exceeds {MAX_MIND_METADATA_BYTES} bytes."
                ));
            }
            if value
                .chars()
                .any(|character| character.is_control() && character != '\n' && character != '\t')
            {
                return Err(format!(
                    "Mind document {label} contains control characters."
                ));
            }
        }
        Ok(())
    }
}

/// Portable RafMind profile payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MindProfile {
    /// Human-readable profile name.
    pub name: String,
    /// Scene tag that marks perceptible visual focus entities.
    pub focus_tag: String,
    /// Maximum visual focus distance in scene units.
    pub vision_distance: f32,
    /// Horizontal field of view in degrees.
    pub vision_fov_degrees: f32,
    /// Perception scan frequency per agent in hertz.
    pub scan_hz: f32,
    /// Maximum audible distance for sound and alarm stimuli.
    pub hearing_radius: f32,
    /// Radius used to propagate sound and alarm stimuli socially.
    pub social_radius: f32,
    /// Susceptibility multiplier in `0..=1` for social propagation.
    pub social_susceptibility: f32,
    /// Movement speed in scene units per second.
    pub move_speed: f32,
    /// Turn rate in degrees per second.
    pub turn_speed_degrees: f32,
    /// Continuous emotional channels; names are arbitrary data.
    pub emotions: Vec<EmotionChannelProfile>,
    /// Appraisal rules mapping stimuli to channels.
    pub appraisal: Vec<AppraisalRule>,
    /// Project-relative `.rafaction` references below `assets/`.
    pub actions: Vec<String>,
}

impl Default for MindProfile {
    fn default() -> Self {
        Self {
            name: "Mind Profile".to_string(),
            focus_tag: "player".to_string(),
            vision_distance: 12.0,
            vision_fov_degrees: 90.0,
            scan_hz: 2.0,
            hearing_radius: 8.0,
            social_radius: 4.0,
            social_susceptibility: 0.5,
            move_speed: 2.0,
            turn_speed_degrees: 180.0,
            emotions: Vec::new(),
            appraisal: Vec::new(),
            actions: Vec::new(),
        }
    }
}

impl MindProfile {
    /// Find a channel definition by its data-driven name.
    pub fn channel(&self, name: &str) -> Option<&EmotionChannelProfile> {
        self.emotions.iter().find(|channel| channel.name == name)
    }

    /// Validate all profile fields, channels, appraisal rules, and references.
    pub fn validate(&self) -> Result<(), String> {
        validate_label("Profile name", &self.name)?;
        validate_label("Profile focus_tag", &self.focus_tag)?;
        validate_non_negative("vision_distance", self.vision_distance)?;
        validate_finite("vision_fov_degrees", self.vision_fov_degrees)?;
        if !(0.0..=360.0).contains(&self.vision_fov_degrees) {
            return Err("vision_fov_degrees must lie in 0..=360.".to_string());
        }
        validate_finite("scan_hz", self.scan_hz)?;
        if self.scan_hz <= 0.0 {
            return Err("scan_hz must be greater than zero.".to_string());
        }
        validate_non_negative("hearing_radius", self.hearing_radius)?;
        validate_non_negative("social_radius", self.social_radius)?;
        validate_finite("social_susceptibility", self.social_susceptibility)?;
        if !(0.0..=1.0).contains(&self.social_susceptibility) {
            return Err("social_susceptibility must lie in 0..=1.".to_string());
        }
        validate_non_negative("move_speed", self.move_speed)?;
        validate_non_negative("turn_speed_degrees", self.turn_speed_degrees)?;

        if self.emotions.len() > MAX_MIND_PROFILE_CHANNELS {
            return Err(format!(
                "Mind profile exceeds {MAX_MIND_PROFILE_CHANNELS} emotion channels."
            ));
        }
        let mut channels = HashSet::new();
        for channel in &self.emotions {
            channel.validate()?;
            if !channels.insert(channel.name.as_str()) {
                return Err(format!(
                    "Mind profile contains duplicate emotion channel '{}'.",
                    channel.name
                ));
            }
        }

        if self.appraisal.len() > MAX_MIND_APPRAISAL_RULES {
            return Err(format!(
                "Mind profile exceeds {MAX_MIND_APPRAISAL_RULES} appraisal rules."
            ));
        }
        for rule in &self.appraisal {
            rule.validate(&channels)?;
        }

        if self.actions.len() > MAX_MIND_PROFILE_ACTIONS {
            return Err(format!(
                "Mind profile exceeds {MAX_MIND_PROFILE_ACTIONS} action references."
            ));
        }
        for action in &self.actions {
            validate_reference("Mind profile action reference", action)?;
        }
        Ok(())
    }
}

/// Versioned `.rafmind` profile document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MindProfileDocument {
    /// Schema version. Only `MIND_FORMAT_VERSION` is accepted.
    pub format_version: u32,
    /// Profile payload.
    pub asset: MindProfile,
    /// Optional authoring metadata; omitted fields use defaults.
    #[serde(default, skip_serializing_if = "MindDocumentMetadata::is_default")]
    pub metadata: MindDocumentMetadata,
}

impl Default for MindProfileDocument {
    fn default() -> Self {
        Self {
            format_version: MIND_FORMAT_VERSION,
            asset: MindProfile::default(),
            metadata: MindDocumentMetadata::default(),
        }
    }
}

impl MindProfileDocument {
    /// Wrap a profile in a current-version document.
    pub fn new(asset: MindProfile) -> Self {
        Self {
            asset,
            ..Self::default()
        }
    }

    /// Validate version, metadata, and profile payload.
    pub fn validate(&self) -> Result<(), String> {
        if self.format_version != MIND_FORMAT_VERSION {
            return Err(format!(
                "Unsupported mind profile format version {}; expected {MIND_FORMAT_VERSION}.",
                self.format_version
            ));
        }
        self.metadata.validate()?;
        self.asset.validate()
    }
}
