// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::Mode;
use super::format::*;
use crate::Error;
use crate::source::{Listing, list_files, read_text};
use crate::tokenize::{normalize, tokens};

const FILES_PER_BATCH: usize = 512;

#[derive(Debug, Clone, Copy)]
pub struct BuildStats {
    pub files: usize,
    pub documents: usize,
    pub terms: usize,
    pub skipped: usize,
}

struct ParsedDocument {
    line: u32,
    offset: u64,
    bytes: u32,
    tokens: u32,
    counts: Vec<(String, u32)>,
}

#[derive(Default)]
struct PostingList {
    bytes: Vec<u8>,
    last_document: u32,
    documents: u32,
}

#[derive(Default)]
struct Builder {
    paths: Vec<String>,
    document_records: Vec<u8>,
    documents: u32,
    total_tokens: u64,
    postings: FxHashMap<String, PostingList>,
    skipped: usize,
}

pub fn build(root: &Path, output: &Path, mode: Mode) -> Result<BuildStats, Error> {
    let root = fs::canonicalize(root).map_err(|source| Error::io(root, source))?;
    let root_text = root.to_str().ok_or(Error::NonUtf8Root)?;
    let Listing { files, skipped } = list_files(&root)?;

    let mut builder = Builder {
        skipped,
        ..Builder::default()
    };
    for batch in files.chunks(FILES_PER_BATCH) {
        let parsed: Vec<Option<Vec<ParsedDocument>>> = batch
            .par_iter()
            .map(|path| parse_file(path, mode))
            .collect();
        for (path, documents) in batch.iter().zip(parsed) {
            builder.add_file(&root, path, documents)?;
        }
    }

    let stats = BuildStats {
        files: builder.paths.len(),
        documents: builder.documents as usize,
        terms: builder.postings.len(),
        skipped: builder.skipped,
    };
    builder.save(root_text, output)?;
    Ok(stats)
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
    let mut counts: FxHashMap<String, u32> = FxHashMap::default();
    let mut term = String::new();
    let mut total = 0;
    for token in tokens(text) {
        normalize(token, &mut term);
        total += 1;
        match counts.get_mut(term.as_str()) {
            Some(count) => *count += 1,
            None => {
                counts.insert(term.clone(), 1);
            }
        }
    }
    ParsedDocument {
        line,
        offset,
        bytes: text.len() as u32,
        tokens: total,
        counts: counts.into_iter().collect(),
    }
}

impl Builder {
    fn add_file(
        &mut self,
        root: &Path,
        path: &Path,
        documents: Option<Vec<ParsedDocument>>,
    ) -> Result<(), Error> {
        let relative = path.strip_prefix(root).ok().and_then(Path::to_str);
        let (Some(relative), Some(documents)) = (relative, documents) else {
            self.skipped += 1;
            return Ok(());
        };
        let file = u32::try_from(self.paths.len()).map_err(|_| Error::TooLarge)?;
        self.paths.push(relative.to_owned());
        for document in documents {
            self.add_document(file, document)?;
        }
        Ok(())
    }

    fn add_document(&mut self, file: u32, document: ParsedDocument) -> Result<(), Error> {
        let id = self.documents;
        self.documents = id.checked_add(1).ok_or(Error::TooLarge)?;
        self.total_tokens += u64::from(document.tokens);

        put_u32(&mut self.document_records, file);
        put_u32(&mut self.document_records, document.line);
        put_u64(&mut self.document_records, document.offset);
        put_u32(&mut self.document_records, document.bytes);
        put_u32(&mut self.document_records, document.tokens);

        for (term, count) in document.counts {
            let list = self.postings.entry(term).or_default();
            put_varint(&mut list.bytes, id - list.last_document);
            put_varint(&mut list.bytes, count);
            list.last_document = id;
            list.documents += 1;
        }
        Ok(())
    }

    fn save(self, root: &str, output: &Path) -> Result<(), Error> {
        let mut terms: Vec<(String, PostingList)> = self.postings.into_iter().collect();
        terms.sort_unstable_by(|a, b| a.0.cmp(&b.0));

        let mut strings = Vec::new();
        let mut file_records = Vec::new();
        for path in &self.paths {
            put_u64(&mut file_records, strings.len() as u64);
            put_u32(&mut file_records, path.len() as u32);
            strings.extend_from_slice(path.as_bytes());
        }

        let mut term_records = Vec::new();
        let mut postings_bytes = 0u64;
        for (term, list) in &terms {
            put_u64(&mut term_records, strings.len() as u64);
            put_u32(&mut term_records, term.len() as u32);
            put_u32(&mut term_records, list.documents);
            put_u64(&mut term_records, postings_bytes);
            put_u64(&mut term_records, list.bytes.len() as u64);
            strings.extend_from_slice(term.as_bytes());
            postings_bytes += list.bytes.len() as u64;
        }

        let mut head = Vec::with_capacity(HEADER_BYTES);
        head.extend_from_slice(&MAGIC);
        put_u32(&mut head, VERSION);
        put_u32(&mut head, self.documents);
        put_u32(&mut head, self.paths.len() as u32);
        put_u32(
            &mut head,
            u32::try_from(terms.len()).map_err(|_| Error::TooLarge)?,
        );
        put_u32(&mut head, root.len() as u32);
        put_u64(&mut head, self.total_tokens);
        put_u64(&mut head, strings.len() as u64);
        put_u64(&mut head, postings_bytes);

        let mut sections: Vec<&[u8]> = vec![
            &head,
            root.as_bytes(),
            &file_records,
            &self.document_records,
            &term_records,
            &strings,
        ];
        for (_, list) in &terms {
            sections.push(&list.bytes);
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
