//! Contextual inline add palette.
//!
//! A retained, pointer-anchored popover with declarative entries, inline
//! subpages, quick entity icon actions and real command-backed creation.

mod controller;
mod pages;
pub(crate) mod registry;
mod state;
pub(crate) mod surface;

pub(crate) use state::InlinePaletteState;
pub(crate) use surface::{
    build_inline_palette_surface, particle_picker_cards, place_inline_palette,
    InlinePaletteSurfaceParams,
};
