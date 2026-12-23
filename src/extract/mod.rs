// SPDX-License-Identifier: AGPL-3.0-only

mod inflate;
mod markup;
mod office;
mod pdf;
mod zip;

use std::path::Path;

pub(crate) const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Plain,
    Html,
    Docx,
    Odt,
    Epub,
    Pdf,
}

impl Format {
    pub fn of(path: &Path) -> Self {
        let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
            return Self::Plain;
        };
        match extension.to_ascii_lowercase().as_str() {
            "html" | "htm" | "xhtml" => Self::Html,
            "docx" => Self::Docx,
            "odt" => Self::Odt,
            "epub" => Self::Epub,
            "pdf" => Self::Pdf,
            _ => Self::Plain,
        }
    }
}

pub(crate) fn extract(format: Format, bytes: Vec<u8>) -> Option<String> {
    match format {
        Format::Plain => String::from_utf8(bytes).ok(),
        Format::Html => Some(markup::text(&String::from_utf8_lossy(&bytes))),
        Format::Docx => office::docx(&bytes),
        Format::Odt => office::odt(&bytes),
        Format::Epub => office::epub(&bytes),
        Format::Pdf => pdf::text(&bytes),
    }
}
