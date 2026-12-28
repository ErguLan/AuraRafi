//! Command translation for the native RafUI editor.
//!
//! This module is intentionally a boundary, not a second editor runtime. RafUI,
//! menus and context actions emit the same small set of intents; this file
//! translates those intents into operations owned by [`NativeEditorRuntime`].

use raf_core::project::{EditorViewMode, Project};
use raf_core::scene::{Primitive, SceneGraph, SceneNodeId};

use crate::color_math::{hsv_to_node_color, rgb_to_hsv, HsvColor};
use crate::commands::game::{GameCommandContext, GameViewportPort, SceneSelectionState};
use crate::commands::output::{CommandLevel, CommandOutput};
use crate::commands::parser::{parse_console_input, ParsedInput};
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::native_project_controller::save_project_document;
use crate::native_workbench::NativeWorkbenchIntent;

mod assets;
mod behavior;
mod console;
mod inspector;
mod intents;
mod lighting_bake;

use assets::*;
use behavior::*;
use console::*;
use inspector::*;
use lighting_bake::*;

pub(crate) use assets::{
    asset_absolute_path_of, asset_billboard_row, asset_duplicate_row, asset_file_row,
    asset_particle_row, asset_rename_row, asset_script_row, delete_asset_file,
    duplicate_asset_file, parse_primitive_slug, rename_asset_file,
};
pub(crate) use intents::apply_workbench_intents;

#[cfg(test)]
mod tests;
