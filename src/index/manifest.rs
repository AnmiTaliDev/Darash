// SPDX-License-Identifier: AGPL-3.0-only

use std::fs;
use std::path::{Path, PathBuf};

use super::Mode;
use super::format::*;
use crate::Error;

const MANIFEST_NAME: &str = "manifest";
const LOCK_NAME: &str = "lock";
const SEGMENT_PREFIX: &str = "segment-";

#[derive(Debug, Clone)]
pub(super) struct SegmentEntry {
    pub id: u64,
    pub dead_files: Vec<u32>,
}

#[derive(Debug, Clone)]
pub(super) struct Manifest {
    pub mode: Mode,
    pub root: String,
    pub next_segment: u64,
    pub segments: Vec<SegmentEntry>,
}

pub(super) fn manifest_path(directory: &Path) -> PathBuf {
    directory.join(MANIFEST_NAME)
}

pub(super) fn lock_path(directory: &Path) -> PathBuf {
    directory.join(LOCK_NAME)
}

pub(super) fn segment_path(directory: &Path, id: u64) -> PathBuf {
    directory.join(format!("{SEGMENT_PREFIX}{id}"))
}

impl Manifest {
    pub fn read(directory: &Path) -> Result<Self, Error> {
        let path = manifest_path(directory);
        let bytes = fs::read(&path).map_err(|source| Error::io(&path, source))?;
        if !bytes.starts_with(&MANIFEST_MAGIC) {
            return Err(Error::NotAnIndex);
        }
        let version = u32_at(&bytes, 4)?;
        if version != VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        let mode = Mode::from_code(u32_at(&bytes, 8)?).ok_or(Error::Corrupt)?;
        let root_end = 16 + u32_at(&bytes, 12)? as usize;
        let root = bytes.get(16..root_end).ok_or(Error::Corrupt)?;
        let root = String::from_utf8(root.to_vec()).map_err(|_| Error::Corrupt)?;
        let next_segment = u64_at(&bytes, root_end)?;

        let count = u32_at(&bytes, root_end + 8)?;
        let mut at = root_end + 12;
        let mut segments = Vec::new();
        for _ in 0..count {
            let id = u64_at(&bytes, at)?;
            let dead = u32_at(&bytes, at + 8)?;
            at += 12;
            let mut dead_files = Vec::new();
            for _ in 0..dead {
                dead_files.push(u32_at(&bytes, at)?);
                at += 4;
            }
            segments.push(SegmentEntry { id, dead_files });
        }

        Ok(Self {
            mode,
            root,
            next_segment,
            segments,
        })
    }

    pub fn write(&self, directory: &Path) -> Result<(), Error> {
        let mut bytes = MANIFEST_MAGIC.to_vec();
        put_u32(&mut bytes, VERSION);
        put_u32(&mut bytes, self.mode.code());
        put_u32(&mut bytes, self.root.len() as u32);
        bytes.extend_from_slice(self.root.as_bytes());
        put_u64(&mut bytes, self.next_segment);
        put_u32(&mut bytes, self.segments.len() as u32);
        for segment in &self.segments {
            put_u64(&mut bytes, segment.id);
            put_u32(&mut bytes, segment.dead_files.len() as u32);
            for &file in &segment.dead_files {
                put_u32(&mut bytes, file);
            }
        }
        write_atomically(&manifest_path(directory), &[&bytes])
    }

    pub fn remove_unused_segments(&self, directory: &Path) -> Result<(), Error> {
        let entries = fs::read_dir(directory).map_err(|source| Error::io(directory, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| Error::io(directory, source))?;
            let name = entry.file_name();
            let Some(suffix) = name
                .to_str()
                .and_then(|name| name.strip_prefix(SEGMENT_PREFIX))
            else {
                continue;
            };
            let used = suffix
                .parse()
                .is_ok_and(|id: u64| self.segments.iter().any(|segment| segment.id == id));
            if !used {
                let path = entry.path();
                fs::remove_file(&path).map_err(|source| Error::io(&path, source))?;
            }
        }
        Ok(())
    }
}
