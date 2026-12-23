// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::{self, File, Metadata};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::format::MANIFEST_MAGIC;
use super::manifest::{Manifest, SegmentEntry, lock_path, manifest_path, segment_path};
use super::segment::Segment;
use super::writer::{ParsedDocument, SegmentWriter, Stamp};
use super::{Index, Mode};
use crate::Error;
use crate::source::{Content, list_files, read_text};
use crate::tokenize::{normalize, tokens};

const FILES_PER_BATCH: usize = 512;

#[derive(Debug, Clone, Copy)]
pub struct BuildStats {
    pub files: usize,
    pub reused: usize,
    pub documents: usize,
    pub segments: usize,
    pub skipped: usize,
}

struct Existing {
    segment: Segment,
    entry: SegmentEntry,
    live_weight: u64,
}

#[derive(Clone, Copy)]
struct Location {
    segment: usize,
    file: u32,
    stamp: Stamp,
    skipped: bool,
}

struct Pending<'a> {
    path: &'a Path,
    relative: &'a str,
    stamp: Stamp,
}

enum Parsed {
    Documents(Vec<ParsedDocument>),
    Unsupported,
    Unreadable,
}

struct Changes {
    existing: Vec<Existing>,
    writer: SegmentWriter,
    added: usize,
    reused: usize,
    skipped: usize,
    stale: bool,
}

pub fn build(root: &Path, output: &Path, mode: Mode, full: bool) -> Result<BuildStats, Error> {
    let root = fs::canonicalize(root).map_err(|source| Error::io(root, source))?;
    let root_text = root.to_str().ok_or(Error::NonUtf8Root)?.to_owned();
    let (directory, lock) = prepare_directory(output)?;

    let previous = Manifest::read(&directory).ok();
    let next_segment = previous
        .as_ref()
        .map_or(0, |manifest| manifest.next_segment);
    let existing = previous
        .filter(|manifest| !full && manifest.mode == mode && manifest.root == root_text)
        .and_then(|manifest| open_existing(&directory, manifest.segments).ok())
        .unwrap_or_default();

    let listing = list_files(&root, &directory)?;
    let mut changes = Changes {
        existing,
        writer: SegmentWriter::default(),
        added: 0,
        reused: 0,
        skipped: listing.skipped,
        stale: false,
    };
    changes.apply(&root, &listing.files, mode)?;

    let manifest = Manifest {
        mode,
        root: root_text,
        next_segment,
        segments: Vec::new(),
    };
    let stats = changes.commit(&directory, manifest)?;
    drop(lock);
    Ok(stats)
}

fn prepare_directory(output: &Path) -> Result<(PathBuf, File), Error> {
    let failure = |source| Error::io(output, source);
    if output.is_file() {
        let bytes = fs::read(output).map_err(failure)?;
        if !bytes.starts_with(&MANIFEST_MAGIC) {
            return Err(Error::NotAnIndex);
        }
        fs::remove_file(output).map_err(failure)?;
    }
    fs::create_dir_all(output).map_err(failure)?;
    let directory = fs::canonicalize(output).map_err(failure)?;

    let ours = lock_path(&directory).exists() || manifest_path(&directory).exists();
    if !ours && fs::read_dir(&directory).map_err(failure)?.next().is_some() {
        return Err(Error::NotAnIndex);
    }
    let path = lock_path(&directory);
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|source| Error::io(&path, source))?;
    lock.lock().map_err(|source| Error::io(&path, source))?;
    Ok((directory, lock))
}

fn open_existing(directory: &Path, entries: Vec<SegmentEntry>) -> Result<Vec<Existing>, Error> {
    let mut existing = Vec::with_capacity(entries.len());
    for entry in entries {
        let segment = Segment::open(&segment_path(directory, entry.id))?;
        existing.push(Existing {
            segment,
            entry,
            live_weight: 0,
        });
    }
    Ok(existing)
}

fn live_files(existing: &[Existing]) -> Result<FxHashMap<&str, Location>, Error> {
    let mut files = FxHashMap::default();
    for (number, part) in existing.iter().enumerate() {
        let mut dead = vec![false; part.segment.file_count() as usize];
        for &file in &part.entry.dead_files {
            *dead.get_mut(file as usize).ok_or(Error::Corrupt)? = true;
        }
        for (file, is_dead) in (0..).zip(dead) {
            if is_dead {
                continue;
            }
            let entry = part.segment.file(file)?;
            let location = Location {
                segment: number,
                file,
                stamp: Stamp {
                    size: entry.size,
                    modified: entry.modified,
                },
                skipped: entry.skipped,
            };
            files.insert(entry.path, location);
        }
    }
    Ok(files)
}

impl Changes {
    fn apply(&mut self, root: &Path, files: &[PathBuf], mode: Mode) -> Result<(), Error> {
        let mut known = live_files(&self.existing)?;
        let mut pending = Vec::new();
        let mut dead = Vec::new();

        for path in files {
            let Some(found) = inspect(root, path) else {
                self.skipped += 1;
                continue;
            };
            match known.remove(found.relative) {
                Some(location) if location.stamp == found.stamp => {
                    if location.skipped {
                        self.skipped += 1;
                    } else {
                        self.reused += 1;
                    }
                }
                Some(location) => {
                    dead.push(location);
                    pending.push(found);
                }
                None => pending.push(found),
            }
        }
        dead.extend(known.into_values());

        for batch in pending.chunks(FILES_PER_BATCH) {
            self.add_batch(batch, mode)?;
        }

        self.stale = !dead.is_empty();
        for location in dead {
            self.existing[location.segment]
                .entry
                .dead_files
                .push(location.file);
        }
        Ok(())
    }

    fn add_batch(&mut self, batch: &[Pending<'_>], mode: Mode) -> Result<(), Error> {
        let parsed: Vec<Parsed> = batch
            .par_iter()
            .map(|file| parse_file(file.path, mode))
            .collect();
        for (file, parsed) in batch.iter().zip(parsed) {
            match parsed {
                Parsed::Documents(documents) => {
                    self.writer
                        .add_parsed(file.relative, file.stamp, documents)?;
                    self.added += 1;
                }
                Parsed::Unsupported => {
                    self.writer.add_skipped(file.relative, file.stamp)?;
                    self.skipped += 1;
                }
                Parsed::Unreadable => self.skipped += 1,
            }
        }
        Ok(())
    }

    fn merge_start(&mut self) -> Result<usize, Error> {
        let mut bloated = self.existing.len();
        for (number, part) in self.existing.iter_mut().enumerate() {
            let mut dead = part.entry.dead_files.clone();
            dead.sort_unstable();
            let live = (part.segment.file_count() as usize).saturating_sub(dead.len());
            part.live_weight = live as u64;
            for id in 0..part.segment.document_count() {
                let file = part.segment.document(id)?.file;
                part.live_weight += u64::from(dead.binary_search(&file).is_err());
            }
            if dead.len() > live {
                bloated = bloated.min(number);
            }
        }

        let mut start = self.existing.len();
        let mut merged = self.writer.weight();
        while start > 0 {
            let weight = self.existing[start - 1].live_weight;
            let similar = merged > 0 && weight <= merged.saturating_mul(2);
            if !similar && start <= bloated {
                break;
            }
            start -= 1;
            merged += weight;
        }
        Ok(start)
    }

    fn commit(mut self, directory: &Path, mut manifest: Manifest) -> Result<BuildStats, Error> {
        let changed = self.stale || !self.writer.is_empty() || self.existing.is_empty();
        if changed {
            self.existing
                .retain(|part| part.entry.dead_files.len() < part.segment.file_count() as usize);
            let start = self.merge_start()?;
            for part in self.existing.split_off(start) {
                self.writer.absorb(&part.segment, &part.entry.dead_files)?;
            }
        }

        manifest.segments = self.existing.into_iter().map(|part| part.entry).collect();
        if changed {
            if !self.writer.is_empty() {
                let id = manifest.next_segment;
                manifest.next_segment += 1;
                self.writer.save(&segment_path(directory, id))?;
                manifest.segments.push(SegmentEntry {
                    id,
                    dead_files: Vec::new(),
                });
            }
            manifest.write(directory)?;
            manifest.remove_unused_segments(directory)?;
        }

        let index = Index::open(directory)?;
        Ok(BuildStats {
            files: self.reused + self.added,
            reused: self.reused,
            documents: index.document_count() as usize,
            segments: index.segment_count(),
            skipped: self.skipped,
        })
    }
}

fn inspect<'a>(root: &Path, path: &'a Path) -> Option<Pending<'a>> {
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    let stamp = stamp(&fs::metadata(path).ok()?);
    Some(Pending {
        path,
        relative,
        stamp,
    })
}

fn stamp(metadata: &Metadata) -> Stamp {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_nanos() as u64);
    Stamp {
        size: metadata.len(),
        modified,
    }
}

fn parse_file(path: &Path, mode: Mode) -> Parsed {
    let text = match read_text(path) {
        Content::Text(text) => text,
        Content::Unsupported => return Parsed::Unsupported,
        Content::Unreadable => return Parsed::Unreadable,
    };
    let mut documents = Vec::new();
    match mode {
        Mode::Files => documents.push(parse_document(&text, 0, 0)),
        Mode::Lines => {
            let mut offset = 0;
            for (number, line) in text.split_inclusive('\n').enumerate() {
                let document = parse_document(line, number as u32 + 1, offset);
                if document.tokens > 0 {
                    documents.push(document);
                }
                offset += line.len() as u64;
            }
        }
    }
    Parsed::Documents(documents)
}

fn parse_document(text: &str, line: u32, offset: u64) -> ParsedDocument {
    let mut terms: FxHashMap<String, Vec<u32>> = FxHashMap::default();
    let mut term = String::new();
    let mut total = 0;
    for token in tokens(text) {
        normalize(token, &mut term);
        match terms.get_mut(term.as_str()) {
            Some(positions) => positions.push(total),
            None => {
                terms.insert(term.clone(), vec![total]);
            }
        }
        total += 1;
    }
    ParsedDocument {
        line,
        offset,
        bytes: text.len() as u32,
        tokens: total,
        terms: terms.into_iter().collect(),
    }
}
