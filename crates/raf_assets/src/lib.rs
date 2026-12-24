//! # raf_assets
//!
//! Asset management for AuraRafi: importing, hot-reloading, and browsing.

pub mod animation_import;
pub mod skeletal_model;
pub mod animation_asset;
pub mod asset_paths;
pub mod audio_asset;
pub mod browser;
pub mod authoring_catalog;
pub mod billboard_asset;
pub mod image_asset;
pub mod importer;
pub mod item_document;
pub mod material_catalog;
pub mod material_document;
pub mod mind_asset;
pub mod motion_asset;
pub mod ingress;
pub mod lighting;
pub mod model_asset;
pub mod model_export;
pub mod recommendation;
pub mod primitive_manifest;
pub mod primitives;
pub mod terrain;

pub use browser::AssetBrowser;
pub use image_asset::{decode_image, image_output_dimensions, DecodedImage};
pub use importer::{
    import_model_package, import_model_package_with_destination, AssetImporter, AssetType,
    ImportReport, ModelImportMetadata,
};
pub use model_asset::{
    load_static_model, load_static_model_with_embedded_images, ImportedImage, ImportedMesh,
    ImportedModel, ModelBounds, ModelDependency, ModelDependencyKind, ModelMaterial,
    MAX_MODEL_FILE_BYTES, MAX_MODEL_MATERIALS, MAX_MODEL_NODE_DEPTH, MAX_MODEL_TEXTURES,
    MAX_MODEL_TRIANGLES,
};
pub use ingress::{
    decode_texture, thumbnail, AssetIngressError, DecodedTexture, TextureDecodeLimits,
    MAX_THUMBNAIL_DIMENSION,
};
pub use material_catalog::{
    default_material_templates, find_material_document, list_material_documents,
    MaterialCatalogEntry,
};
pub use mind_asset::{
    load_actions, load_profile, normalize_mind_reference, MindActionsDocument, MindProfile,
    MindProfileDocument,
};
pub use motion_asset::{
    load_body, load_motion, normalize_body_reference, normalize_motion_reference,
};
pub use primitive_manifest::{
    builtin_primitive_model_kinds, PrimitiveManifestError, PrimitiveModelManifest,
    PrimitiveModelPart,
};
pub use primitives::{Primitive3D, PrimitiveShape};
