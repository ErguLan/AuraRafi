//! Errors shared by the navigation core.

use std::fmt;

use crate::config::NavProfileId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavError {
    InvalidSettings(&'static str),
    InvalidProfile(NavProfileId, &'static str),
    EmptyGeometry,
    InvalidGeometry(String),
    NoProfiles,
    TooManyProfiles(usize),
    TileNotLoaded(String),
    InvalidRequest(String),
    Traffic(String),
}

impl NavError {
    pub(crate) fn invalid_settings(message: &'static str) -> Self {
        Self::InvalidSettings(message)
    }

    pub(crate) fn invalid_profile(id: NavProfileId, message: &'static str) -> Self {
        Self::InvalidProfile(id, message)
    }

    pub(crate) fn invalid_geometry(message: impl Into<String>) -> Self {
        Self::InvalidGeometry(message.into())
    }
}

impl fmt::Display for NavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSettings(message) => write!(f, "invalid bake settings: {message}"),
            Self::InvalidProfile(id, message) => {
                write!(f, "invalid agent profile {id}: {message}")
            }
            Self::EmptyGeometry => write!(f, "navigation geometry is empty"),
            Self::InvalidGeometry(message) => write!(f, "invalid navigation geometry: {message}"),
            Self::NoProfiles => write!(f, "at least one agent profile is required"),
            Self::TooManyProfiles(count) => {
                write!(f, "at most 64 agent profiles are supported, got {count}")
            }
            Self::TileNotLoaded(message) => write!(f, "tile not loaded: {message}"),
            Self::InvalidRequest(message) => write!(f, "invalid path request: {message}"),
            Self::Traffic(message) => write!(f, "traffic error: {message}"),
        }
    }
}

impl std::error::Error for NavError {}

pub type NavResult<T> = Result<T, NavError>;
