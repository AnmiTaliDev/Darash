// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::{self, DirEntry, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::Error;
use crate::extract::{Format, extract};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const BINARY_PROBE_BYTES: usize = 8 * 1024;

pub(crate) struct Listing {
    pub files: Vec<PathBuf>,
    pub skipped: usize,
}

pub(crate) enum Content {
    Text(String),
    Unsupported,
    Unreadable,
}

pub(crate) fn list_files(root: &Path, excluded: &Path) -> Result<Listing, Error> {
    let mut listing = Listing {
        files: Vec::new(),
        skipped: 0,
    };
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        match read_entries(&directory) {
            Ok(entries) => add_entries(entries, excluded, &mut pending, &mut listing),
            Err(source) if directory == root => return Err(Error::io(root, source)),
            Err(_) => listing.skipped += 1,
        }
    }
    listing.files.sort_unstable();
    Ok(listing)
}

fn read_entries(directory: &Path) -> io::Result<Vec<DirEntry>> {
    fs::read_dir(directory)?.collect()
}

fn add_entries(
    entries: Vec<DirEntry>,
    excluded: &Path,
    pending: &mut Vec<PathBuf>,
    listing: &mut Listing,
) {
    for entry in entries {
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                if entry.path() != excluded {
                    pending.push(entry.path());
                }
            }
            Ok(kind) if kind.is_file() => listing.files.push(entry.path()),
            Ok(_) => {}
            Err(_) => listing.skipped += 1,
        }
    }
}

pub(crate) fn read_text(path: &Path) -> Content {
    let mut bytes = Vec::new();
    let read =
        File::open(path).and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes));
    if read.is_err() {
        return Content::Unreadable;
    }
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Content::Unsupported;
    }
    let format = Format::of(path);
    if format == Format::Plain && is_binary(&bytes) {
        return Content::Unsupported;
    }
    extract(format, bytes).map_or(Content::Unsupported, Content::Text)
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(BINARY_PROBE_BYTES).any(|&byte| byte == 0)
}
