//! Unit tests for RafMind data validation and serialization.

use std::collections::{BTreeMap, HashSet};

use super::*;

fn sample_profile() -> MindProfile {
    MindProfile {
        name: "Citizen".to_string(),
        focus_tag: "player".to_string(),
        emotions: vec![EmotionChannelProfile {
            name: "curiosity".to_string(),
            baseline: 0.2,
            min: 0.0,
            max: 1.0,
            decay_per_second: 0.1,
            weight: 1.0,
        }],
        appraisal: vec![AppraisalRule {
            stimulus: "visual".to_string(),
            channel: "curiosity".to_string(),
            gain: 0.25,
            decay_seconds: 2.0,
        }],
        actions: vec!["foundations/mind/basic.rafaction".to_string()],
        ..MindProfile::default()
    }
}

#[test]
fn profile_accepts_arbitrary_channels_and_rejects_unknown_appraisal_channel() {
    let profile = sample_profile();
    assert!(profile.validate().is_ok());

    let mut broken = profile;
    broken.appraisal[0].channel = "missing".to_string();
    assert!(broken.validate().is_err());
}

#[test]
fn actions_roundtrip_ron_with_snake_case_steps() {
    let document = MindActionsDocument::new(vec![MindAction {
        name: "observe".to_string(),
        base_utility: 0.3,
        cooldown_seconds: 1.0,
        weights: BTreeMap::from([("curiosity".to_string(), 0.5)]),
        min_utility: 0.0,
        steps: vec![
            MindStep::new(MindStepKind::FaceFocus),
            MindStep::new(MindStepKind::Wait { seconds: 0.5 }),
            MindStep::new(MindStepKind::EmitEvent {
                name: "mind.observe".to_string(),
                payload: "done".to_string(),
            }),
        ],
        interruptible: true,
    }]);
    document.validate().unwrap();
    let encoded = ron::ser::to_string(&document).unwrap();
    assert!(encoded.contains("face_focus"));
    let decoded: MindActionsDocument = ron::from_str(&encoded).unwrap();
    assert_eq!(decoded, document);
}

#[test]
fn profile_document_defaults_metadata_to_none() {
    let document = MindProfileDocument::new(sample_profile());
    assert_eq!(document.format_version, MIND_FORMAT_VERSION);
    assert_eq!(document.metadata, MindDocumentMetadata::default());
    assert!(document.validate().is_ok());
}

#[test]
fn emotion_channel_weight_defaults_to_one_and_validates_bounds() {
    let channel: EmotionChannelProfile = ron::from_str(
        "(name: \"curiosity\", baseline: 0.3, min: 0.0, max: 1.0, decay_per_second: 0.1)",
    )
    .unwrap();
    assert_eq!(channel.weight, 1.0);
    assert!(channel.validate().is_ok());

    let mut heavy = channel.clone();
    heavy.weight = MAX_MIND_EMOTION_WEIGHT;
    assert!(heavy.validate().is_ok());

    for invalid in [f32::NAN, f32::INFINITY, -0.01, 8.01] {
        let mut broken = channel.clone();
        broken.weight = invalid;
        assert!(
            broken.validate().is_err(),
            "weight {invalid} must be rejected"
        );
    }

    let encoded = ron::ser::to_string(&channel).unwrap();
    let decoded: EmotionChannelProfile = ron::from_str(&encoded).unwrap();
    assert_eq!(decoded.weight, 1.0);
    assert_eq!(decoded, channel);
}

#[test]
fn wander_step_defaults_roundtrip_and_validates_radius() {
    let step: MindStep = ron::from_str("(kind: wander(radius: 4.0))").unwrap();
    match &step.kind {
        MindStepKind::Wander {
            radius,
            speed_scale,
            arrival_distance,
            timeout_seconds,
        } => {
            assert_eq!(*radius, 4.0);
            assert_eq!(*speed_scale, 1.0);
            assert_eq!(*arrival_distance, 0.25);
            assert_eq!(*timeout_seconds, 0.0);
        }
        other => panic!("unexpected step {other:?}"),
    }
    step.validate().unwrap();
    assert_eq!(step.kind.label(), "wander");

    let encoded = ron::ser::to_string(&step).unwrap();
    assert!(encoded.contains("wander"));
    let decoded: MindStep = ron::from_str(&encoded).unwrap();
    assert_eq!(decoded, step);

    let valid = MindStepKind::Wander {
        radius: MAX_MIND_WANDER_RADIUS,
        speed_scale: 0.6,
        arrival_distance: 0.4,
        timeout_seconds: 6.0,
    };
    assert!(valid.validate().is_ok());

    for invalid in [
        MindStepKind::Wander {
            radius: MAX_MIND_WANDER_RADIUS + 0.1,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
        },
        MindStepKind::Wander {
            radius: -1.0,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
        },
        MindStepKind::Wander {
            radius: f32::NAN,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
        },
        MindStepKind::Wander {
            radius: 3.0,
            speed_scale: -0.1,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
        },
        MindStepKind::Wander {
            radius: 3.0,
            speed_scale: 1.0,
            arrival_distance: -0.1,
            timeout_seconds: 0.0,
        },
        MindStepKind::Wander {
            radius: 3.0,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: -1.0,
        },
    ] {
        assert!(invalid.validate().is_err(), "{invalid:?} must be rejected");
    }
}

#[test]
fn stimulus_steps_defaults_roundtrip_and_validate_bounds() {
    let investigate: MindStep = ron::from_str("(kind: investigate_stimulus())").unwrap();
    match &investigate.kind {
        MindStepKind::InvestigateStimulus {
            speed_scale,
            arrival_distance,
            timeout_seconds,
            fallback_radius,
        } => {
            assert_eq!(*speed_scale, 1.0);
            assert_eq!(*arrival_distance, 0.25);
            assert_eq!(*timeout_seconds, 0.0);
            assert_eq!(*fallback_radius, 4.0);
        }
        other => panic!("unexpected step {other:?}"),
    }
    investigate.validate().unwrap();
    assert_eq!(investigate.kind.label(), "investigate_stimulus");
    let encoded = ron::ser::to_string(&investigate).unwrap();
    assert!(encoded.contains("investigate_stimulus"));
    let decoded: MindStep = ron::from_str(&encoded).unwrap();
    assert_eq!(decoded, investigate);

    let flee: MindStep = ron::from_str("(kind: flee_stimulus(distance: 7.0))").unwrap();
    match &flee.kind {
        MindStepKind::FleeStimulus {
            distance,
            speed_scale,
            arrival_distance,
            timeout_seconds,
            fallback_radius,
        } => {
            assert_eq!(*distance, 7.0);
            assert_eq!(*speed_scale, 1.0);
            assert_eq!(*arrival_distance, 0.25);
            assert_eq!(*timeout_seconds, 0.0);
            assert_eq!(*fallback_radius, 4.0);
        }
        other => panic!("unexpected step {other:?}"),
    }
    flee.validate().unwrap();
    assert_eq!(flee.kind.label(), "flee_stimulus");
    let encoded = ron::ser::to_string(&flee).unwrap();
    assert!(encoded.contains("flee_stimulus"));
    let decoded: MindStep = ron::from_str(&encoded).unwrap();
    assert_eq!(decoded, flee);

    let valid = [
        MindStepKind::InvestigateStimulus {
            speed_scale: 0.6,
            arrival_distance: 0.4,
            timeout_seconds: 6.0,
            fallback_radius: MAX_MIND_WANDER_RADIUS,
        },
        MindStepKind::FleeStimulus {
            distance: MAX_MIND_WANDER_RADIUS,
            speed_scale: 1.5,
            arrival_distance: 0.8,
            timeout_seconds: 4.5,
            fallback_radius: 0.0,
        },
    ];
    for step in valid {
        assert!(step.validate().is_ok(), "{step:?} must be valid");
    }

    for invalid in [
        MindStepKind::InvestigateStimulus {
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: MAX_MIND_WANDER_RADIUS + 0.1,
        },
        MindStepKind::InvestigateStimulus {
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: -0.1,
        },
        MindStepKind::InvestigateStimulus {
            speed_scale: -0.1,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: 4.0,
        },
        MindStepKind::InvestigateStimulus {
            speed_scale: 1.0,
            arrival_distance: f32::NAN,
            timeout_seconds: 0.0,
            fallback_radius: 4.0,
        },
        MindStepKind::InvestigateStimulus {
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: -1.0,
            fallback_radius: 4.0,
        },
        MindStepKind::FleeStimulus {
            distance: MAX_MIND_WANDER_RADIUS + 0.1,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: 4.0,
        },
        MindStepKind::FleeStimulus {
            distance: -0.1,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: 4.0,
        },
        MindStepKind::FleeStimulus {
            distance: 7.0,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: MAX_MIND_WANDER_RADIUS + 0.1,
        },
        MindStepKind::FleeStimulus {
            distance: 7.0,
            speed_scale: 1.0,
            arrival_distance: 0.25,
            timeout_seconds: 0.0,
            fallback_radius: f32::NAN,
        },
        MindStepKind::FleeStimulus {
            distance: 7.0,
            speed_scale: 1.0,
            arrival_distance: -0.1,
            timeout_seconds: 0.0,
            fallback_radius: 4.0,
        },
    ] {
        assert!(invalid.validate().is_err(), "{invalid:?} must be rejected");
    }
}

#[test]
fn bundled_starter_profile_and_actions_parse_and_validate() {
    let profile_document: MindProfileDocument = ron::from_str(include_str!(
        "../../../../assets/foundations/mind/citizen.rafmind"
    ))
    .unwrap();
    profile_document.validate().unwrap();
    let profile = &profile_document.asset;
    assert!(profile
        .actions
        .iter()
        .any(|reference| reference == "foundations/mind/basic.rafaction"));
    let channels: HashSet<&str> = profile
        .emotions
        .iter()
        .map(|channel| channel.name.as_str())
        .collect();
    for name in ["fear", "stress", "trust", "curiosity", "wonder", "unease"] {
        assert!(
            channels.contains(name),
            "starter profile missing channel {name}"
        );
    }
    for channel in &profile.emotions {
        assert!(channel.weight.is_finite());
        assert!((0.0..=MAX_MIND_EMOTION_WEIGHT).contains(&channel.weight));
    }
    assert!(profile.channel("wonder").unwrap().weight > 1.0);
    assert!(profile.channel("trust").unwrap().weight < 1.0);

    let actions_document: MindActionsDocument = ron::from_str(include_str!(
        "../../../../assets/foundations/mind/basic.rafaction"
    ))
    .unwrap();
    actions_document.validate().unwrap();
    for name in [
        "wander_ambient",
        "ponder_existential",
        "nervous_fidget",
        "greet_focus",
    ] {
        assert!(
            actions_document
                .actions
                .iter()
                .any(|action| action.name == name),
            "starter actions missing {name}"
        );
    }
    assert!(actions_document
        .actions
        .iter()
        .flat_map(|action| action.steps.iter())
        .any(|step| matches!(&step.kind, MindStepKind::Wander { .. })));
    for (name, expected) in [
        ("flee_point", "flee_stimulus"),
        ("investigate_noise", "investigate_stimulus"),
    ] {
        let action = actions_document
            .actions
            .iter()
            .find(|action| action.name == name)
            .unwrap_or_else(|| panic!("starter actions missing {name}"));
        assert!(
            action
                .steps
                .iter()
                .any(|step| step.kind.label() == expected),
            "{name} must use {expected}: {:?}",
            action.steps
        );
        assert!(
            !action
                .steps
                .iter()
                .any(|step| matches!(&step.kind, MindStepKind::Wander { .. })),
            "{name} must not blindly wander"
        );
    }
    for action in &actions_document.actions {
        for channel in action.weights.keys() {
            assert!(
                channels.contains(channel.as_str()),
                "action {} references unknown channel {channel}",
                action.name
            );
        }
    }
    assert!(actions_document
        .actions
        .iter()
        .flat_map(|action| action.steps.iter())
        .any(|step| matches!(
            &step.kind,
            MindStepKind::EmitEvent { name, .. } if name == "mind.thought"
        )));
    assert!(actions_document
        .actions
        .iter()
        .flat_map(|action| action.steps.iter())
        .any(|step| matches!(
            &step.kind,
            MindStepKind::EmitEvent { name, .. } if name == "mind.fidget"
        )));
}
