// SPDX-License-Identifier: AGPL-3.0-only

use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use super::format::*;
use super::segment::{Segment, take_positions};
use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub size: u64,
    pub modified: u64,
}

pub(super) struct ParsedDocument {
    pub line: u32,
    pub offset: u64,
    pub bytes: u32,
    pub tokens: u32,
    pub terms: Vec<(String, Vec<u32>)>,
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
pub(super) struct SegmentWriter {
    files: u32,
    file_records: Vec<u8>,
    document_records: Vec<u8>,
    strings: Vec<u8>,
    documents: u32,
    total_tokens: u64,
    postings: FxHashMap<String, PostingList>,
}

impl SegmentWriter {
    pub fn is_empty(&self) -> bool {
        self.files == 0
    }

    pub fn weight(&self) -> u64 {
        u64::from(self.files) + u64::from(self.documents)
    }

    fn add_file(&mut self, path: &str, stamp: Stamp, skipped: bool) -> Result<u32, Error> {
        let id = self.files;
        self.files = id.checked_add(1).ok_or(Error::TooLarge)?;
        put_u64(&mut self.file_records, self.strings.len() as u64);
        put_u32(&mut self.file_records, path.len() as u32);
        put_u64(&mut self.file_records, stamp.size);
        put_u64(&mut self.file_records, stamp.modified);
        put_u32(&mut self.file_records, skipped.into());
        self.strings.extend_from_slice(path.as_bytes());
        Ok(id)
    }

    pub fn add_skipped(&mut self, path: &str, stamp: Stamp) -> Result<(), Error> {
        self.add_file(path, stamp, true)?;
        Ok(())
    }

    pub fn add_parsed(
        &mut self,
        path: &str,
        stamp: Stamp,
        documents: Vec<ParsedDocument>,
    ) -> Result<(), Error> {
        let file = self.add_file(path, stamp, false)?;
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

    pub fn absorb(&mut self, segment: &Segment, dead_files: &[u32]) -> Result<(), Error> {
        let dead: FxHashSet<u32> = dead_files.iter().copied().collect();
        let mut files = Vec::with_capacity(segment.file_count() as usize);
        for id in 0..segment.file_count() {
            if dead.contains(&id) {
                files.push(None);
                continue;
            }
            let entry = segment.file(id)?;
            let stamp = Stamp {
                size: entry.size,
                modified: entry.modified,
            };
            files.push(Some(self.add_file(entry.path, stamp, entry.skipped)?));
        }

        let mut documents = Vec::with_capacity(segment.document_count() as usize);
        for id in 0..segment.document_count() {
            let record = segment.document(id)?;
            let file = *files.get(record.file as usize).ok_or(Error::Corrupt)?;
            documents.push(match file {
                Some(file) => Some(self.add_document(
                    file,
                    record.line,
                    record.offset,
                    record.bytes,
                    record.tokens,
                )?),
                None => None,
            });
        }

        for term in 0..segment.term_count() {
            self.absorb_term(segment, term, &documents)?;
        }
        Ok(())
    }

    fn absorb_term(
        &mut self,
        segment: &Segment,
        term: usize,
        documents: &[Option<u32>],
    ) -> Result<(), Error> {
        let text = std::str::from_utf8(segment.term(term)?).map_err(|_| Error::Corrupt)?;
        let mut positions = segment.positions(term)?;
        let mut list = self.postings.remove_entry(text);
        for posting in segment.postings(term)? {
            let found = take_positions(&mut positions, posting.frequency)?;
            if let Some(document) = documents[posting.document as usize] {
                list.get_or_insert_with(|| (text.to_owned(), PostingList::default()))
                    .1
                    .add(document, &found);
            }
        }
        if let Some((text, list)) = list {
            self.postings.insert(text, list);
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

    pub fn save(mut self, output: &Path) -> Result<(), Error> {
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
        head.extend_from_slice(&SEGMENT_MAGIC);
        put_u32(&mut head, VERSION);
        put_u32(&mut head, self.documents);
        put_u32(&mut head, self.files);
        put_u32(
            &mut head,
            u32::try_from(terms.len()).map_err(|_| Error::TooLarge)?,
        );
        put_u64(&mut head, self.total_tokens);
        put_u64(&mut head, self.strings.len() as u64);
        put_u64(&mut head, postings_bytes);

        let mut sections: Vec<&[u8]> = vec![
            &head,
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
