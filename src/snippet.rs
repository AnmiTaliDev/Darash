// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::extract::Format;
use crate::source::{Content, read_text};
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
        let line = read_line(&path, document)?;
        let at = find_phrase(&line, query).or_else(|| find_term(&line, query))?;
        return Some(Snippet {
            line: document.line,
            text: excerpt(&line, at),
        });
    }
    let text = text_of(&path)?;
    first_line(&text, query, find_phrase).or_else(|| first_line(&text, query, find_term))
}

fn first_line(
    text: &str,
    query: &Query,
    find: fn(&str, &Query) -> Option<usize>,
) -> Option<Snippet> {
    for (number, line) in text.lines().enumerate() {
        if let Some(at) = find(line, query) {
            return Some(Snippet {
                line: number as u32 + 1,
                text: excerpt(line, at),
            });
        }
    }
    None
}

fn text_of(path: &Path) -> Option<String> {
    match read_text(path) {
        Content::Text(text) => Some(text),
        Content::Unsupported | Content::Unreadable => None,
    }
}

fn read_line(path: &Path, document: &Document<'_>) -> Option<String> {
    if Format::of(path) != Format::Plain {
        let text = text_of(path)?;
        let start = usize::try_from(document.offset).ok()?;
        let end = start.checked_add(document.bytes as usize)?;
        return text.get(start..end).map(str::to_owned);
    }
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(document.offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(document.bytes.into())
        .read_to_end(&mut bytes)
        .ok()?;
    String::from_utf8(bytes).ok()
}

fn offset_in(line: &str, token: &str) -> usize {
    token.as_ptr() as usize - line.as_ptr() as usize
}

fn find_term(line: &str, query: &Query) -> Option<usize> {
    let mut normalized = String::new();
    for token in tokens(line) {
        normalize(token, &mut normalized);
        if query.terms.iter().any(|term| term.matches(&normalized)) {
            return Some(offset_in(line, token));
        }
    }
    None
}

fn find_phrase(line: &str, query: &Query) -> Option<usize> {
    if query.phrases.is_empty() {
        return None;
    }
    let found: Vec<(usize, String)> = tokens(line)
        .map(|token| {
            let mut normalized = String::new();
            normalize(token, &mut normalized);
            (offset_in(line, token), normalized)
        })
        .collect();
    for phrase in &query.phrases {
        let start = found.windows(phrase.len()).find(|window| {
            window
                .iter()
                .zip(phrase)
                .all(|((_, word), &term)| query.terms[term].matches(word))
        });
        if let Some(window) = start {
            return Some(window[0].0);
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
