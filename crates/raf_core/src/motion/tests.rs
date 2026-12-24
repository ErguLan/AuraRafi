use super::*;

fn clip_with(tracks: Vec<MotionTrack>, duration: f32) -> MotionClip {
    MotionClip {
        name: "test".into(),
        duration,
        looping: false,
        tracks,
        events: Vec::new(),
    }
}

fn linear_track(target: MotionTarget, property: &str, keys: Vec<(f32, [f32; 4])>) -> MotionTrack {
    MotionTrack {
        target,
        property: property.into(),
        keys: keys
            .into_iter()
            .map(|(time, value)| MotionKey { time, value })
            .collect(),
        easing: MotionEasing::Linear,
    }
}

#[test]
fn easing_endpoints_and_step_hold() {
    for easing in [
        MotionEasing::Linear,
        MotionEasing::EaseIn,
        MotionEasing::EaseOut,
        MotionEasing::EaseInOut,
        MotionEasing::Step,
        MotionEasing::CubicBezier {
            x1: 0.25,
            y1: 0.1,
            x2: 0.25,
            y2: 1.0,
        },
        MotionEasing::Spring {
            stiffness: 180.0,
            damping: 24.0,
            mass: 1.0,
        },
    ] {
        assert_eq!(sample_easing(easing, 0.0), 0.0);
        assert_eq!(sample_easing(easing, 1.0), 1.0);
        assert_eq!(sample_easing(easing, f32::NAN), 0.0);
    }
    assert_eq!(sample_easing(MotionEasing::Step, 0.99), 0.0);
    assert_eq!(sample_easing(MotionEasing::Linear, 0.25), 0.25);
    assert!((sample_easing(MotionEasing::EaseIn, 0.5) - 0.125).abs() < 1e-6);
    assert!((sample_easing(MotionEasing::EaseOut, 0.5) - 0.875).abs() < 1e-6);
    assert!((sample_easing(MotionEasing::EaseInOut, 0.5) - 0.5).abs() < 1e-6);
    let bezier = sample_easing(
        MotionEasing::CubicBezier {
            x1: 1.0 / 3.0,
            y1: 1.0 / 3.0,
            x2: 2.0 / 3.0,
            y2: 2.0 / 3.0,
        },
        0.4,
    );
    assert!(
        (bezier - 0.4).abs() < 1e-4,
        "linear bezier sampled {bezier}"
    );
    let spring = sample_easing(
        MotionEasing::Spring {
            stiffness: 120.0,
            damping: 18.0,
            mass: 1.0,
        },
        0.5,
    );
    assert!(spring.is_finite() && spring > 0.0);
}

#[test]
fn track_sampling_interpolates_and_holds_edges() {
    let target = MotionTarget::Entity {
        uuid: uuid::Uuid::nil(),
    };
    let track = linear_track(
        target,
        "position",
        vec![(0.0, [0.0, 0.0, 0.0, 0.0]), (2.0, [10.0, 0.0, 0.0, 0.0])],
    );
    assert_eq!(sample_track(&track, -1.0), [0.0, 0.0, 0.0, 0.0]);
    let middle = sample_track(&track, 1.0);
    assert!((middle[0] - 5.0).abs() < 1e-5);
    assert_eq!(sample_track(&track, 9.0), [10.0, 0.0, 0.0, 0.0]);

    let mut stepped = track.clone();
    stepped.easing = MotionEasing::Step;
    assert_eq!(sample_track(&stepped, 1.99)[0], 0.0);
    assert_eq!(sample_track(&stepped, 2.0)[0], 10.0);
}

#[test]
fn clip_validation_enforces_ranges_budgets_and_order() {
    let entity = MotionTarget::Entity {
        uuid: uuid::Uuid::nil(),
    };
    let valid = MotionClipDocument::new(clip_with(
        vec![linear_track(
            entity.clone(),
            "position",
            vec![(0.0, [0.0; 4]), (1.0, [1.0, 0.0, 0.0, 0.0])],
        )],
        1.0,
    ));
    valid.validate().unwrap();

    let mut bad_duration = valid.clone();
    bad_duration.clip.duration = 0.0;
    assert!(bad_duration.validate().is_err());
    bad_duration.clip.duration = 3600.1;
    assert!(bad_duration.validate().is_err());

    let mut unordered = valid.clone();
    unordered.clip.tracks[0].keys[1].time = 0.0;
    assert!(unordered.validate().is_err());

    let mut out_of_range = valid.clone();
    out_of_range.clip.tracks[0].keys[1].time = 2.0;
    assert!(out_of_range.validate().is_err());

    let mut non_finite = valid.clone();
    non_finite.clip.tracks[0].keys[0].value[1] = f32::NAN;
    assert!(non_finite.validate().is_err());

    let mut unsupported = valid.clone();
    unsupported.clip.tracks[0].property = "opacity".into();
    assert!(unsupported.validate().is_err());

    let mut bad_curve = valid.clone();
    bad_curve.clip.tracks[0].easing = MotionEasing::CubicBezier {
        x1: 1.2,
        y1: 0.0,
        x2: 0.5,
        y2: 1.0,
    };
    assert!(bad_curve.validate().is_err());
    bad_curve.clip.tracks[0].easing = MotionEasing::Spring {
        stiffness: -1.0,
        damping: 2.0,
        mass: 1.0,
    };
    assert!(bad_curve.validate().is_err());

    let too_many_tracks = MotionClipDocument::new(clip_with(
        (0..=MAX_MOTION_TRACKS)
            .map(|_| linear_track(entity.clone(), "position", vec![(0.0, [0.0; 4])]))
            .collect(),
        1.0,
    ));
    assert!(too_many_tracks.validate().is_err());
}

#[test]
fn body_profile_validation_rejects_invalid_definitions() {
    let valid = BodyProfileDocument::new(BodyProfile {
        name: "Body".into(),
        chains: vec![BodyChain {
            name: "Arm".into(),
            joints: vec!["Shoulder".into(), "Elbow".into(), "Hand".into()],
            pole: [0.0, -0.2, 0.3],
        }],
        look_chain: vec!["Head".into()],
        lean_chain: vec!["Spine".into()],
        sockets: vec![GripSocket {
            name: "hand".into(),
            node: "Hand".into(),
        }],
    });
    valid.validate().unwrap();

    let mut short_chain = valid.clone();
    short_chain.body.chains[0].joints.truncate(1);
    assert!(short_chain.validate().is_err());

    let mut duplicate_chain = valid.clone();
    let repeated_chain = duplicate_chain.body.chains[0].clone();
    duplicate_chain.body.chains.push(repeated_chain);
    assert!(duplicate_chain.validate().is_err());

    let mut bad_pole = valid.clone();
    bad_pole.body.chains[0].pole[2] = f32::INFINITY;
    assert!(bad_pole.validate().is_err());

    let mut duplicate_socket = valid.clone();
    let repeated_socket = duplicate_socket.body.sockets[0].clone();
    duplicate_socket.body.sockets.push(repeated_socket);
    assert!(duplicate_socket.validate().is_err());

    let mut bad_version = valid.clone();
    bad_version.format_version = 2;
    assert!(bad_version.validate().is_err());
}
