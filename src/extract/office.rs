// SPDX-License-Identifier: AGPL-3.0-only

use super::zip::{Entry, entries, read};
use super::{MAX_TEXT_BYTES, markup};

fn is_docx_part(name: &str) -> bool {
    let Some(part) = name
        .strip_prefix("word/")
        .and_then(|part| part.strip_suffix(".xml"))
    else {
        return false;
    };
    ["document", "footnotes", "endnotes", "comments"].contains(&part)
        || part.starts_with("header")
        || part.starts_with("footer")
}

fn is_odt_part(name: &str) -> bool {
    name == "content.xml"
}

fn is_epub_part(name: &str) -> bool {
    [".xhtml", ".html", ".htm"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

pub(crate) fn docx(archive: &[u8]) -> Option<String> {
    parts_text(archive, is_docx_part, markup::word_text)
}

pub(crate) fn odt(archive: &[u8]) -> Option<String> {
    parts_text(archive, is_odt_part, markup::text)
}

pub(crate) fn epub(archive: &[u8]) -> Option<String> {
    parts_text(archive, is_epub_part, markup::text)
}

fn parts_text(
    archive: &[u8],
    wanted: fn(&str) -> bool,
    to_text: fn(&str) -> String,
) -> Option<String> {
    let mut parts: Vec<Entry<'_>> = entries(archive)?;
    parts.retain(|entry| wanted(entry.name));
    if parts.is_empty() {
        return None;
    }
    parts.sort_unstable_by(|a, b| a.name.cmp(b.name));

    let mut text = String::new();
    for part in &parts {
        let bytes = read(archive, part)?;
        text.push_str(&to_text(&String::from_utf8_lossy(&bytes)));
        text.push('\n');
        if text.len() > MAX_TEXT_BYTES {
            return None;
        }
    }
    Some(text)
}
