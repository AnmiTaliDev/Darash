// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::{self, File, Metadata};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::Mode;
use super::format::*;
use super::reuse::{Previous, StoredDocument};
use crate::Error;
use crate::source::{Listing, list_files, read_text};
use crate::tokenize::{normalize, tokens};

const FILES_PER_BATCH: usize = 512;

#[derive(Debug, Clone, Copy)]
pub struct BuildStats {
    pub files: usize,
    pub reused: usize,
    pub documents: usize,
    pub terms: usize,
    pub skipped: usize,
}

struct ParsedDocument {
    line: u32,
    offset: u64,
    bytes: u32,
    tokens: u32,
    terms: Vec<(String, Vec<u32>)>,
}

#[derive(Clone, Copy)]
struct Stamp {
    size: u64,
    modified: u64,
}

#[derive(Default)]
struct PostingList {
    bytes: Vec<u8>,
    positions: Vec<u8>,
    last_document: u32,
    documents: u32,
}

impl PostingList {
    fn add(&mut self, document: u32, positions: &[u32]) {
        put_varint(&mut self.bytes, document - self.last_document);
        put_varint(&mut self.bytes, positions.len() as u32);
        let mut previous = 0;
        for &position in positions {
            put_varint(&mut self.positions, position - previous);
            previous = position;
        }
        self.last_document = document;
        self.documents += 1;
    }
}

#[derive(Default)]
struct Builder {
    files: u32,
    reused: usize,
    file_records: Vec<u8>,
    document_records: Vec<u8>,
    strings: Vec<u8>,
    documents: u32,
    total_tokens: u64,
    postings: FxHashMap<String, PostingList>,
    skipped: usize,
}

struct Candidate<'a> {
    path: &'a Path,
    relative: &'a str,
    stamp: Stamp,
}

pub fn build(root: &Path, output: &Path, mode: Mode, full: bool) -> Result<BuildStats, Error> {
    let root = fs::canonicalize(root).map_err(|source| Error::io(root, source))?;
    let root_text = root.to_str().ok_or(Error::NonUtf8Root)?;
    let Listing { files, skipped } = list_files(&root)?;
    let mut previous = if full {
        None
    } else {
        Previous::load(output, &root, mode)
    };

    let mut builder = Builder {
        skipped,
        ..Builder::default()
    };
    for batch in files.chunks(FILES_PER_BATCH) {
        let mut candidates = Vec::with_capacity(batch.len());
        let mut stored = Vec::with_capacity(batch.len());
        for path in batch {
            let Some(candidate) = inspect(&root, path) else {
                builder.skipped += 1;
                continue;
            };
            let Stamp { size, modified } = candidate.stamp;
            stored.push(
                previous
                    .as_mut()
                    .and_then(|index| index.take(candidate.relative, size, modified)),
            );
            candidates.push(candidate);
        }

        let parsed: Vec<Option<Vec<ParsedDocument>>> = candidates
            .par_iter()
            .zip(&stored)
            .map(|(candidate, stored)| match stored {
                Some(_) => None,
                None => parse_file(candidate.path, mode),
            })
            .collect();

        for ((candidate, stored), parsed) in candidates.iter().zip(stored).zip(parsed) {
            match (stored, parsed, &previous) {
                (Some(documents), _, Some(index)) => {
                    builder.add_stored(candidate, documents, index)?;
                }
                (_, Some(documents), _) => builder.add_parsed(candidate, documents)?,
                _ => builder.skipped += 1,
            }
        }
    }

    let stats = BuildStats {
        files: builder.files as usize,
        reused: builder.reused,
        documents: builder.documents as usize,
        terms: builder.postings.len(),
        skipped: builder.skipped,
    };
    drop(previous);
    builder.save(root_text, mode, output)?;
    Ok(stats)
}

fn inspect<'a>(root: &Path, path: &'a Path) -> Option<Candidate<'a>> {
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    let stamp = stamp(&fs::metadata(path).ok()?);
    Some(Candidate {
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

fn parse_file(path: &Path, mode: Mode) -> Option<Vec<ParsedDocument>> {
    let text = read_text(path)?;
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
    Some(documents)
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

impl Builder {
    fn add_file(&mut self, candidate: &Candidate<'_>) -> Result<u32, Error> {
        let id = self.files;
        self.files = id.checked_add(1).ok_or(Error::TooLarge)?;
        put_u64(&mut self.file_records, self.strings.len() as u64);
        put_u32(&mut self.file_records, candidate.relative.len() as u32);
        put_u64(&mut self.file_records, candidate.stamp.size);
        put_u64(&mut self.file_records, candidate.stamp.modified);
        self.strings
            .extend_from_slice(candidate.relative.as_bytes());
        Ok(id)
    }

    fn add_parsed(
        &mut self,
        candidate: &Candidate<'_>,
        documents: Vec<ParsedDocument>,
    ) -> Result<(), Error> {
        let file = self.add_file(candidate)?;
        for document in documents {
            let id = self.add_document(
                file,
                document.line,
                document.offset,
                document.bytes,
                document.tokens,
            )?;
            for (term, positions) in document.terms {
                self.postings.entry(term).or_default().add(id, &positions);
            }
        }
        Ok(())
    }

    fn add_stored(
        &mut self,
        candidate: &Candidate<'_>,
        documents: Vec<StoredDocument>,
        previous: &Previous,
    ) -> Result<(), Error> {
        let file = self.add_file(candidate)?;
        self.reused += 1;
        for document in documents {
            let id = self.add_document(
                file,
                document.line,
                document.offset,
                document.bytes,
                document.tokens,
            )?;
            for (position, positions) in document.terms {
                let term = previous.term(position)?;
                match self.postings.get_mut(term) {
                    Some(list) => list.add(id, &positions),
                    None => self
                        .postings
                        .entry(term.to_owned())
                        .or_default()
                        .add(id, &positions),
                }
            }
        }
        Ok(())
    }

    fn add_document(
        &mut self,
        file: u32,
        line: u32,
        offset: u64,
        bytes: u32,
        tokens: u32,
    ) -> Result<u32, Error> {
        let id = self.documents;
        self.documents = id.checked_add(1).ok_or(Error::TooLarge)?;
        self.total_tokens += u64::from(tokens);

        put_u32(&mut self.document_records, file);
        put_u32(&mut self.document_records, line);
        put_u64(&mut self.document_records, offset);
        put_u32(&mut self.document_records, bytes);
        put_u32(&mut self.document_records, tokens);
        Ok(id)
    }

    fn save(mut self, root: &str, mode: Mode, output: &Path) -> Result<(), Error> {
        let mut terms: Vec<(String, PostingList)> = self.postings.into_iter().collect();
        terms.sort_unstable_by(|a, b| a.0.cmp(&b.0));

        let mut term_records = Vec::new();
        let mut postings_bytes = 0u64;
        for (term, list) in &terms {
            put_u64(&mut term_records, self.strings.len() as u64);
            put_u32(&mut term_records, term.len() as u32);
            put_u32(&mut term_records, list.documents);
            put_u64(&mut term_records, postings_bytes);
            put_u64(&mut term_records, list.bytes.len() as u64);
            put_u64(&mut term_records, list.positions.len() as u64);
            self.strings.extend_from_slice(term.as_bytes());
            postings_bytes += (list.bytes.len() + list.positions.len()) as u64;
        }

        let mut head = Vec::with_capacity(HEADER_BYTES);
        head.extend_from_slice(&MAGIC);
        put_u32(&mut head, VERSION);
        put_u32(&mut head, self.documents);
        put_u32(&mut head, self.files);
        put_u32(
            &mut head,
            u32::try_from(terms.len()).map_err(|_| Error::TooLarge)?,
        );
        put_u32(&mut head, root.len() as u32);
        put_u64(&mut head, self.total_tokens);
        put_u64(&mut head, self.strings.len() as u64);
        put_u64(&mut head, postings_bytes);
        put_u32(&mut head, mode.code());

        let mut sections: Vec<&[u8]> = vec![
            &head,
            root.as_bytes(),
            &self.file_records,
            &self.document_records,
            &term_records,
            &self.strings,
        ];
        for (_, list) in &terms {
            sections.push(&list.bytes);
            sections.push(&list.positions);
        }
        write_atomically(output, &sections)
    }
}

fn write_atomically(output: &Path, sections: &[&[u8]]) -> Result<(), Error> {
    let mut temporary = output.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);

    let file = File::create_new(&temporary).map_err(|source| Error::io(&temporary, source))?;
    let mut writer = BufWriter::new(file);
    let written = sections
        .iter()
        .try_for_each(|section| writer.write_all(section))
        .and_then(|()| writer.flush())
        .and_then(|()| fs::rename(&temporary, output));
    if let Err(source) = written {
        let _ = fs::remove_file(&temporary);
        return Err(Error::io(output, source));
    }
    Ok(())
}
