//! Local game simulation. Rendering, windows and editor authoring are host concerns.
pub mod animation;
pub mod input;
pub mod manifest;
pub mod mind;
pub mod motion;
pub mod navigation;
pub mod navigation_asset;
pub mod physics;
mod physics_character;
mod physics_constraints;
mod physics_contacts;
mod physics_dynamics;
mod physics_joints;
#[cfg(test)]
mod physics_project_test;
#[cfg(test)]
mod physics_tests;
pub mod session_loader;
pub mod storage;
pub mod terrain;
mod validation;
mod wind;
pub mod wire;
pub mod world;

pub use navigation::{NavigationSnapshot, NavigationTickStats, RuntimeNavigation};
pub use world::{RuntimeControl, RuntimePhase, RuntimeStatus, RuntimeWorld};
