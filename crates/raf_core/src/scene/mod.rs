//! Scene graph module - parent-child hierarchy, colliders, mesh operations.

pub mod anim_collider;
pub mod animation;
pub mod billboard;
pub mod character;
pub mod collider;
pub mod editable;
pub mod geometry;
pub mod graph;
pub mod ik;
pub mod inventory;
pub mod instance_grid;
pub mod light;
pub mod material;
pub mod merge;
pub mod mesh_asset;
pub mod particles;
pub mod prefab;
pub mod runtime;
pub mod transforms;
pub mod vehicle;

pub use anim_collider::{
    AnimCollider, AnimCollisionConfig, AnimCollisionHit, AnimCollisionResponse,
};
pub use billboard::{
    BillboardAsset, BillboardComponent, BILLBOARD_DOCUMENT_EXTENSION, BILLBOARD_STARTER_TEXTURE,
    MAX_BILLBOARD_CONTENT_HASH_BYTES, MAX_BILLBOARD_NAME_BYTES, MAX_BILLBOARD_SIZE_METERS,
    MAX_BILLBOARD_TEXTURE_PATH_BYTES,
};
pub use character::{CharacterController, CharacterState};
pub use collider::{Aabb, Collider, ColliderType};
pub use editable::{
    EditableMeshData, LinkedAssembly, MeshEditOutcome, PivotMode, SpawnMarker, SurfaceStyle,
    MAX_EDITABLE_TRIANGLES, MAX_EDITABLE_VERTICES,
};
pub use graph::{NodeColor, Primitive, SceneGraph, SceneNode, SceneNodeId};
pub use ik::{IkChain, IkError, IkSolution};
pub use inventory::{Container, ItemDefinition, ItemInstance, Slot};
pub use light::{LightKind, SceneLight};
pub use material::{
    HighlightMode, HighlightSettings, MaterialAlphaMode, MaterialAsset, MaterialBillboardMode,
    MaterialRef, MAX_MATERIAL_CONTENT_HASH_BYTES, MAX_MATERIAL_HIGHLIGHT_INTENSITY,
    MAX_MATERIAL_HIGHLIGHT_PULSE_SPEED, MAX_MATERIAL_NAME_BYTES, MAX_MATERIAL_NORMAL_SCALE,
    MAX_MATERIAL_TEXTURE_PATH_BYTES, MAX_MATERIAL_TEXTURE_SLOTS, MAX_MATERIAL_TILING,
};
pub use merge::{merge_meshes, weld_vertices, MergedMesh, MeshGroup};
pub use mesh_asset::{normalize_reference, MeshAssetRef};
pub use particles::{
    ParticlePlayback, ParticlePreviewSettings, ParticleQuality, ParticleRuntimeSettings,
    ParticleSystemComponent,
};
pub use runtime::{AudioBus, AudioSource, RigidBody, RigidBodyType, SceneVariable, VariableValue};

/// Node variable that carries the authored display label of an entity.
///
/// A label is presentation only. It never changes how an entity is addressed,
/// so many entities may share one readable label while their authored names
/// stay unique.
pub const DISPLAY_LABEL_VARIABLE: &str = "display_name";
pub use transforms::WorldTransformCache;
pub mod joint;
