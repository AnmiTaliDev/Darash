// SPDX-License-Identifier: AGPL-3.0-only

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use super::format::MANIFEST_MAGIC;
use super::manifest::{Manifest, SegmentEntry, segment_path};
use super::segment::Segment;
use crate::Error;

const OPEN_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, Copy)]
pub struct Document<'a> {
    pub path: &'a str,
    pub line: u32,
    pub offset: u64,
    pub bytes: u32,
    pub tokens: u32,
}

pub(crate) struct Part {
    pub segment: Segment,
    pub base: u32,
    dead: Vec<bool>,
    live_documents: u32,
    live_tokens: u64,
}

impl Part {
    pub fn is_live(&self, document: u32) -> bool {
        !self.dead.get(document as usize).copied().unwrap_or(false)
    }

    fn open(directory: &Path, entry: &SegmentEntry, base: u32) -> Result<Self, Error> {
        let segment = Segment::open(&segment_path(directory, entry.id))?;
        let mut dead = Vec::new();
        let mut live_documents = segment.document_count();
        let mut live_tokens = segment.total_tokens();
        if !entry.dead_files.is_empty() {
            let mut dead_files = vec![false; segment.file_count() as usize];
            for &file in &entry.dead_files {
                *dead_files.get_mut(file as usize).ok_or(Error::Corrupt)? = true;
            }
            dead = vec![false; segment.document_count() as usize];
            for (id, flag) in (0..).zip(dead.iter_mut()) {
                let record = segment.document(id)?;
                *flag = *dead_files.get(record.file as usize).ok_or(Error::Corrupt)?;
                if *flag {
                    live_documents -= 1;
                    live_tokens = live_tokens.saturating_sub(record.tokens.into());
                }
            }
        }
        Ok(Self {
            segment,
            base,
            dead,
            live_documents,
            live_tokens,
        })
    }
}

pub struct Index {
    root: PathBuf,
    parts: Vec<Part>,
}

fn open_parts(directory: &Path, manifest: &Manifest) -> Result<Vec<Part>, Error> {
    let mut parts = Vec::with_capacity(manifest.segments.len());
    let mut base = 0u32;
    for entry in &manifest.segments {
        let part = Part::open(directory, entry, base)?;
        base = base
            .checked_add(part.segment.document_count())
            .ok_or(Error::Corrupt)?;
        parts.push(part);
    }
    Ok(parts)
}

fn is_missing_file(error: &Error) -> bool {
    matches!(error, Error::Io { source, .. } if source.kind() == ErrorKind::NotFound)
}

fn reject_file(path: &Path) -> Error {
    let mut head = [0; 8];
    let read = fs::File::open(path).and_then(|mut file| file.read_exact(&mut head));
    if read.is_err() || head[..4] != MANIFEST_MAGIC {
        return Error::NotAnIndex;
    }
    let version = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    Error::UnsupportedVersion(version)
}

impl Index {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let metadata = fs::metadata(path).map_err(|source| Error::io(path, source))?;
        if !metadata.is_dir() {
            return Err(reject_file(path));
        }
        let mut attempt = 1;
        loop {
            let manifest = Manifest::read(path)?;
            match open_parts(path, &manifest) {
                Ok(parts) => {
                    return Ok(Self {
                        root: PathBuf::from(manifest.root),
                        parts,
                    });
                }
                Err(error) if is_missing_file(&error) && attempt < OPEN_ATTEMPTS => attempt += 1,
                Err(error) => return Err(error),
            }
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn segment_count(&self) -> usize {
        self.parts.len()
    }

    pub fn document_count(&self) -> u32 {
        self.parts.iter().map(|part| part.live_documents).sum()
    }

    pub(crate) fn average_tokens(&self) -> f32 {
        let tokens: u64 = self.parts.iter().map(|part| part.live_tokens).sum();
        tokens as f32 / self.document_count().max(1) as f32
    }

    pub(crate) fn parts(&self) -> &[Part] {
        &self.parts
    }

    pub fn document(&self, id: u32) -> Result<Document<'_>, Error> {
        let after = self.parts.partition_point(|part| part.base <= id);
        let part = after
            .checked_sub(1)
            .and_then(|position| self.parts.get(position))
            .ok_or(Error::Corrupt)?;
        let record = part.segment.document(id - part.base)?;
        Ok(Document {
            path: part.segment.file(record.file)?.path,
            line: record.line,
            offset: record.offset,
            bytes: record.bytes,
            tokens: record.tokens,
        })
    }
}
