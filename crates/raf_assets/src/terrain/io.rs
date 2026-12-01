//! File I/O for `RTH1`/`RTW1` pages.
//!
//! Writes go through the project's atomic write helper so a crash cannot leave
//! a partially written page in the terrain cache.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use raf_core::terrain::ChunkCoord;

use super::page::{
    TerrainHeightPage, TerrainLayerPage, TerrainPageError, TERRAIN_HEIGHT_PAGE_HEADER_BYTES,
    TERRAIN_LAYER_PAGE_HEADER_BYTES, TERRAIN_MAX_PAGE_BYTES,
};

/// Page file I/O error.
#[derive(Debug)]
pub enum TerrainPageIoError {
    Io(std::io::Error),
    Page(TerrainPageError),
    Write(String),
    TooLarge { bytes: u64, limit: u64 },
}

impl fmt::Display for TerrainPageIoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "Terrain page I/O error: {error}"),
            Self::Page(error) => write!(formatter, "{error}"),
            Self::Write(message) => write!(formatter, "Terrain page write error: {message}"),
            Self::TooLarge { bytes, limit } => write!(
                formatter,
                "Terrain page is {bytes} bytes; the read limit is {limit} bytes."
            ),
        }
    }
}

impl std::error::Error for TerrainPageIoError {}

impl From<std::io::Error> for TerrainPageIoError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<TerrainPageError> for TerrainPageIoError {
    fn from(value: TerrainPageError) -> Self {
        Self::Page(value)
    }
}

/// Track filename for one height page.
pub fn height_page_file_name(chunk: ChunkCoord, lod: u8) -> String {
    format!("chunk_{}_{}_lod{}.rth", chunk.x, chunk.z, lod)
}

/// Track filename for one layer-weight page.
pub fn layer_page_file_name(chunk: ChunkCoord, lod: u8) -> String {
    format!("chunk_{}_{}_lod{}.rtw", chunk.x, chunk.z, lod)
}

pub fn height_page_path(root: impl AsRef<Path>, chunk: ChunkCoord, lod: u8) -> PathBuf {
    root.as_ref().join(height_page_file_name(chunk, lod))
}

pub fn layer_page_path(root: impl AsRef<Path>, chunk: ChunkCoord, lod: u8) -> PathBuf {
    root.as_ref().join(layer_page_file_name(chunk, lod))
}

pub fn write_height_page(
    path: impl AsRef<Path>,
    page: &TerrainHeightPage,
) -> Result<(), TerrainPageIoError> {
    let bytes = page.to_bytes()?;
    write_bytes(path.as_ref(), &bytes)
}

pub fn read_height_page(
    path: impl AsRef<Path>,
) -> Result<TerrainHeightPage, TerrainPageIoError> {
    let bytes = read_bytes(path.as_ref(), TERRAIN_HEIGHT_PAGE_HEADER_BYTES)?;
    TerrainHeightPage::from_bytes(&bytes).map_err(TerrainPageIoError::Page)
}

pub fn write_layer_page(
    path: impl AsRef<Path>,
    page: &TerrainLayerPage,
) -> Result<(), TerrainPageIoError> {
    let bytes = page.to_bytes()?;
    write_bytes(path.as_ref(), &bytes)
}

pub fn read_layer_page(
    path: impl AsRef<Path>,
) -> Result<TerrainLayerPage, TerrainPageIoError> {
    let bytes = read_bytes(path.as_ref(), TERRAIN_LAYER_PAGE_HEADER_BYTES)?;
    TerrainLayerPage::from_bytes(&bytes).map_err(TerrainPageIoError::Page)
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), TerrainPageIoError> {
    if bytes.len() as u64 > TERRAIN_MAX_PAGE_BYTES as u64 {
        return Err(TerrainPageIoError::TooLarge {
            bytes: bytes.len() as u64,
            limit: TERRAIN_MAX_PAGE_BYTES as u64,
        });
    }
    crate::asset_paths::write_atomic(path, bytes).map_err(TerrainPageIoError::Write)
}

fn read_bytes(path: &Path, header_bytes: usize) -> Result<Vec<u8>, TerrainPageIoError> {
    let metadata = fs::metadata(path)?;
    let limit = TERRAIN_MAX_PAGE_BYTES as u64 + header_bytes as u64;
    if metadata.len() > limit {
        return Err(TerrainPageIoError::TooLarge {
            bytes: metadata.len(),
            limit,
        });
    }
    Ok(fs::read(path)?)
}
