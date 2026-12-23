// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::search::Term;
use crate::source::read_text;
use crate::tokenize::{normalize, tokens};
use crate::{Document, Query};

const CONTEXT_CHARS: usize = 40;
const SNIPPET_CHARS: usize = 160;

#[derive(Debug, Clone)]
pub struct Snippet {
    pub line: u32,
    pub text: String,
}

pub fn snippet(root: &Path, document: &Document<'_>, query: &Query) -> Option<Snippet> {
    let path = root.join(document.path);
    if document.line > 0 {
        let line = read_range(&path, document.offset, document.bytes)?;
        let at = first_match(&line, &query.terms)?;
        return Some(Snippet {
            line: document.line,
            text: excerpt(&line, at),
        });
    }
    let text = read_text(&path)?;
    for (number, line) in text.lines().enumerate() {
        if let Some(at) = first_match(line, &query.terms) {
            return Some(Snippet {
                line: number as u32 + 1,
                text: excerpt(line, at),
            });
        }
    }
    None
}

fn read_range(path: &Path, offset: u64, length: u32) -> Option<String> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(length.into()).read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

fn first_match(line: &str, terms: &[Term]) -> Option<usize> {
    let mut normalized = String::new();
    for token in tokens(line) {
        normalize(token, &mut normalized);
        for term in terms {
            let matches = if term.prefix {
                normalized.starts_with(&term.text)
            } else {
                normalized == term.text
            };
            if matches {
                return Some(token.as_ptr() as usize - line.as_ptr() as usize);
            }
        }
    }
    None
}

fn excerpt(line: &str, at: usize) -> String {
    let before = line[..at].chars().count();
    let text: String = line
        .chars()
        .skip(before.saturating_sub(CONTEXT_CHARS))
        .take(SNIPPET_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    text.trim().to_owned()
}
