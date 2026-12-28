#![recursion_limit = "512"]

//! # raf_editor
//!
//! AuraRafi editor boundary.
//!
//! The editor-chrome layer is being rebuilt as retained RafUI surfaces. This
//! crate currently owns the loading/Hub entry surfaces, project/document
//! wiring, domain commands, the beta downbar, and full-client Game/Electronics
//! canvas hosts. The engine and renderer remain independent.

pub(crate) mod agent_artifacts;
mod agent_asset_tools;
pub mod agent_context;
pub mod agent_executor;
mod agent_map_capture;
mod agent_media;
mod agent_preview;
mod agent_project_store;
mod agent_scene_capture;
mod agent_service;
mod agent_workspace_layout;
mod agent_workspace_surface;
mod agent_workspace_surface_host;
pub mod application_bar_host;
pub mod application_bar_surface;
pub mod application_menu;
mod asset_previews;
pub(crate) mod attach_status;
pub mod attached;
mod authoring_placement;
pub mod building_mode;
pub(crate) mod color_math;
pub mod commands;
pub mod console;
pub mod editor_command_registry;
pub mod editor_layout;
pub mod editor_workspace;
pub mod editor_shortcuts;
pub mod editor_viewport_app;
pub mod electronics_action;
pub mod electronics_assets;
pub mod electronics_controller;
pub mod electronics_history;
mod electronics_lab;
mod electronics_lab_field;
mod electronics_lab_surface;
pub(crate) mod electronics_minimap;
#[cfg(test)]
mod electronics_workspace_qa;
pub mod folder_picker;
pub mod game_runtime;
pub mod lighting_bake_authoring;
pub mod lighting_bake_job;
pub mod lighting_bake_panel;
#[cfg(windows)]
mod native_accessibility;
pub mod native_application;
pub(crate) mod native_attached_executor;
pub(crate) mod native_behavior_authoring;
pub(crate) mod native_editor_commands;
pub mod native_editor_runtime;
pub mod native_electronics;
pub mod native_game_runtime;
pub mod native_input;
pub(crate) mod native_project_controller;
pub mod native_runtime_log;
pub(crate) mod native_session_switch;
pub mod native_studio;
pub mod native_surface;
pub mod native_workbench;
pub mod navigation;
pub mod navigation_job;
pub mod navigation_panel;
pub(crate) mod nodes_history;
pub mod panels;
pub mod billboard_assets;
pub(crate) mod native_billboard_ui;
pub mod particle_assets;
pub mod pcb_document;
pub(crate) mod performance_pressure;
pub mod performance_telemetry;
pub(crate) mod pilot_controller;
pub(crate) mod pilot_play;
pub(crate) mod pilot_production;
pub(crate) mod pilot_presence;
pub(crate) mod pilot_world;
pub mod project_catalog;
pub mod project_settings_surface;
mod runtime_project_settings;
pub mod scene_history;
pub mod schematic_document;
pub(crate) mod script_relationships;
pub mod script_support;
pub mod settings_surface;
pub mod studio_surface;
pub mod terrain_authoring;
pub mod terrain_job;
pub mod terrain_panel;
pub mod terrain_region;
pub mod terrain_workspace;
pub mod theme;
pub mod ui_atoms;
mod ui_document_store;
