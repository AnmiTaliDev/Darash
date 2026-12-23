// SPDX-License-Identifier: AGPL-3.0-only

use std::cmp::Ordering;
use std::fs::File;
use std::ops::Range;
use std::path::Path;

use memmap2::Mmap;

use super::format::*;
use crate::Error;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Posting {
    pub document: u32,
    pub frequency: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FileEntry<'a> {
    pub path: &'a str,
    pub size: u64,
    pub modified: u64,
    pub skipped: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DocumentRecord {
    pub file: u32,
    pub line: u32,
    pub offset: u64,
    pub bytes: u32,
    pub tokens: u32,
}

pub(crate) struct Segment {
    map: Mmap,
    documents: u32,
    total_tokens: u64,
    files: Range<usize>,
    document_table: Range<usize>,
    terms: Range<usize>,
    strings: Range<usize>,
    postings: Range<usize>,
}

fn section(start: usize, length: u64) -> Result<Range<usize>, Error> {
    let length = usize::try_from(length).map_err(|_| Error::Corrupt)?;
    Ok(start..start.checked_add(length).ok_or(Error::Corrupt)?)
}

fn slice(bytes: &[u8], offset: u64, length: u64) -> Result<&[u8], Error> {
    let start = usize::try_from(offset).map_err(|_| Error::Corrupt)?;
    bytes.get(section(start, length)?).ok_or(Error::Corrupt)
}

pub(crate) fn take_positions(input: &mut &[u8], count: u32) -> Result<Vec<u32>, Error> {
    let mut positions = Vec::with_capacity((count as usize).min(input.len()));
    let mut position = 0u32;
    for _ in 0..count {
        let delta = take_varint(input).ok_or(Error::Corrupt)?;
        position = position.checked_add(delta).ok_or(Error::Corrupt)?;
        positions.push(position);
    }
    Ok(positions)
}

impl Segment {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let file = File::open(path).map_err(|source| Error::io(path, source))?;
        let map = unsafe { Mmap::map(&file) }.map_err(|source| Error::io(path, source))?;

        if map.len() < HEADER_BYTES || map[..4] != SEGMENT_MAGIC {
            return Err(Error::Corrupt);
        }
        let version = u32_at(&map, 4)?;
        if version != VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        let documents = u32_at(&map, 8)?;
        let file_count = u64::from(u32_at(&map, 12)?);
        let term_count = u64::from(u32_at(&map, 16)?);

        let files = section(HEADER_BYTES, file_count * FILE_RECORD_BYTES as u64)?;
        let document_table = section(files.end, u64::from(documents) * DOC_RECORD_BYTES as u64)?;
        let terms = section(document_table.end, term_count * TERM_RECORD_BYTES as u64)?;
        let strings = section(terms.end, u64_at(&map, 28)?)?;
        let postings = section(strings.end, u64_at(&map, 36)?)?;
        if postings.end != map.len() {
            return Err(Error::Corrupt);
        }

        Ok(Self {
            documents,
            total_tokens: u64_at(&map, 20)?,
            files,
            document_table,
            terms,
            strings,
            postings,
            map,
        })
    }

    pub fn document_count(&self) -> u32 {
        self.documents
    }

    pub fn total_tokens(&self) -> u64 {
        self.total_tokens
    }

    pub fn file_count(&self) -> u32 {
        (self.files.len() / FILE_RECORD_BYTES) as u32
    }

    pub fn file(&self, id: u32) -> Result<FileEntry<'_>, Error> {
        let files = &self.map[self.files.clone()];
        let at = id as usize * FILE_RECORD_BYTES;
        let path = self.string(u64_at(files, at)?, u32_at(files, at + 8)?)?;
        Ok(FileEntry {
            path: std::str::from_utf8(path).map_err(|_| Error::Corrupt)?,
            size: u64_at(files, at + 12)?,
            modified: u64_at(files, at + 20)?,
            skipped: u32_at(files, at + 28)? != 0,
        })
    }

    pub fn document(&self, id: u32) -> Result<DocumentRecord, Error> {
        let table = &self.map[self.document_table.clone()];
        let at = id as usize * DOC_RECORD_BYTES;
        Ok(DocumentRecord {
            file: u32_at(table, at)?,
            line: u32_at(table, at + 4)?,
            offset: u64_at(table, at + 8)?,
            bytes: u32_at(table, at + 16)?,
            tokens: u32_at(table, at + 20)?,
        })
    }

    fn string(&self, offset: u64, length: u32) -> Result<&[u8], Error> {
        slice(&self.map[self.strings.clone()], offset, length.into())
    }

    pub fn term_count(&self) -> usize {
        self.terms.len() / TERM_RECORD_BYTES
    }

    pub fn term(&self, position: usize) -> Result<&[u8], Error> {
        let table = &self.map[self.terms.clone()];
        let at = position * TERM_RECORD_BYTES;
        self.string(u64_at(table, at)?, u32_at(table, at + 8)?)
    }

    fn lower_bound(&self, wanted: &[u8]) -> Result<usize, Error> {
        let mut low = 0;
        let mut high = self.term_count();
        while low < high {
            let middle = low + (high - low) / 2;
            match self.term(middle)?.cmp(wanted) {
                Ordering::Less => low = middle + 1,
                Ordering::Equal | Ordering::Greater => high = middle,
            }
        }
        Ok(low)
    }

    pub fn matching_terms(&self, text: &str, prefix: bool) -> Result<Range<usize>, Error> {
        let wanted = text.as_bytes();
        let start = self.lower_bound(wanted)?;
        let mut end = start;
        while end < self.term_count() {
            let term = self.term(end)?;
            let matches = if prefix {
                term.starts_with(wanted)
            } else {
                term == wanted
            };
            if !matches {
                break;
            }
            end += 1;
        }
        Ok(start..end)
    }

    pub fn postings(&self, term: usize) -> Result<Vec<Posting>, Error> {
        let table = &self.map[self.terms.clone()];
        let at = term * TERM_RECORD_BYTES;
        let count = u32_at(table, at + 12)?;
        let mut bytes = slice(
            &self.map[self.postings.clone()],
            u64_at(table, at + 16)?,
            u64_at(table, at + 24)?,
        )?;

        if count > self.documents {
            return Err(Error::Corrupt);
        }
        let mut list = Vec::with_capacity(count as usize);
        let mut document = 0u32;
        for _ in 0..count {
            let delta = take_varint(&mut bytes).ok_or(Error::Corrupt)?;
            let frequency = take_varint(&mut bytes).ok_or(Error::Corrupt)?;
            document = document.checked_add(delta).ok_or(Error::Corrupt)?;
            if document >= self.documents {
                return Err(Error::Corrupt);
            }
            list.push(Posting {
                document,
                frequency,
            });
        }
        Ok(list)
    }

    pub fn positions(&self, term: usize) -> Result<&[u8], Error> {
        let table = &self.map[self.terms.clone()];
        let at = term * TERM_RECORD_BYTES;
        let start = u64_at(table, at + 16)?
            .checked_add(u64_at(table, at + 24)?)
            .ok_or(Error::Corrupt)?;
        slice(
            &self.map[self.postings.clone()],
            start,
            u64_at(table, at + 32)?,
        )
    }
}
