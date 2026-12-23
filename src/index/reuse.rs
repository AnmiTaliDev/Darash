// SPDX-License-Identifier: AGPL-3.0-only

use std::path::Path;

use rustc_hash::FxHashMap;

use super::read::take_positions;
use super::{Index, Mode};
use crate::Error;

pub(super) struct StoredDocument {
    pub line: u32,
    pub offset: u64,
    pub bytes: u32,
    pub tokens: u32,
    pub terms: Vec<(u32, Vec<u32>)>,
}

struct StoredFile {
    size: u64,
    modified: u64,
    documents: Vec<StoredDocument>,
}

pub(super) struct Previous {
    index: Index,
    files: FxHashMap<String, StoredFile>,
}

impl Previous {
    pub fn load(path: &Path, root: &Path, mode: Mode) -> Option<Self> {
        let index = Index::open(path).ok()?;
        if index.mode() != mode || index.root().ok()? != root {
            return None;
        }
        let files = invert(&index).ok()?;
        Some(Self { index, files })
    }

    pub fn take(&mut self, path: &str, size: u64, modified: u64) -> Option<Vec<StoredDocument>> {
        let file = self.files.remove(path)?;
        (file.size == size && file.modified == modified).then_some(file.documents)
    }

    pub fn term(&self, position: u32) -> Result<&str, Error> {
        let bytes = self.index.term(position as usize)?;
        std::str::from_utf8(bytes).map_err(|_| Error::Corrupt)
    }
}

fn invert(index: &Index) -> Result<FxHashMap<String, StoredFile>, Error> {
    let mut documents = Vec::new();
    for id in 0..index.document_count() {
        let document = index.document(id)?;
        documents.push(StoredDocument {
            line: document.line,
            offset: document.offset,
            bytes: document.bytes,
            tokens: document.tokens,
            terms: Vec::new(),
        });
    }

    for term in 0..index.term_count() {
        let mut positions = index.positions(term)?;
        for posting in index.postings(term)? {
            let found = take_positions(&mut positions, posting.frequency)?;
            documents[posting.document as usize]
                .terms
                .push((term as u32, found));
        }
    }

    let mut grouped: Vec<Vec<StoredDocument>> = Vec::new();
    grouped.resize_with(index.file_count() as usize, Vec::new);
    for (id, document) in documents.into_iter().enumerate() {
        let file = index.document_file(id as u32)?;
        grouped
            .get_mut(file as usize)
            .ok_or(Error::Corrupt)?
            .push(document);
    }

    let mut files = FxHashMap::default();
    for (id, documents) in grouped.into_iter().enumerate() {
        let entry = index.file(id as u32)?;
        files.insert(
            entry.path.to_owned(),
            StoredFile {
                size: entry.size,
                modified: entry.modified,
                documents,
            },
        );
    }
    Ok(files)
}
