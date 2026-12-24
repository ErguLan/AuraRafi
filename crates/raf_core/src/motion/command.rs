//! Command enums shared by scripts, world hosts and the motion runtime.

use super::timeline::{MotionEasing, MotionTarget};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Procedural layer commands bound to an actor entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProceduralCommand {
    BindBody {
        actor: Uuid,
        profile: String,
    },
    Reach {
        actor: Uuid,
        chain: String,
        target_entity: Option<Uuid>,
        target: [f32; 3],
        weight: f32,
    },
    LookAt {
        actor: Uuid,
        target_entity: Option<Uuid>,
        target: [f32; 3],
        weight: f32,
    },
    Grip {
        actor: Uuid,
        item: Uuid,
        socket: String,
    },
    Release {
        actor: Uuid,
        item: Uuid,
    },
    Avoid {
        actor: Uuid,
        obstacle: Option<Uuid>,
        point: [f32; 3],
        radius: f32,
        strength: f32,
        active: bool,
    },
    Clear {
        actor: Uuid,
    },
}

/// Timeline, tween and global motion commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MotionCommand {
    PlayAsset {
        path: String,
    },
    Tween {
        target: MotionTarget,
        property: String,
        to: [f32; 4],
        duration: f32,
        easing: MotionEasing,
    },
    /// Stop timelines and tweens matching the target, or every timeline/tween
    /// when the target is absent.
    Stop {
        target: Option<MotionTarget>,
    },
}
