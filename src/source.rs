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

pub(crate) fn list_files(root: &Path) -> Result<Listing, Error> {
    let mut listing = Listing {
        files: Vec::new(),
        skipped: 0,
    };
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        match read_entries(&directory) {
            Ok(entries) => add_entries(entries, &mut pending, &mut listing),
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

fn add_entries(entries: Vec<DirEntry>, pending: &mut Vec<PathBuf>, listing: &mut Listing) {
    for entry in entries {
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => pending.push(entry.path()),
            Ok(kind) if kind.is_file() => listing.files.push(entry.path()),
            Ok(_) => {}
            Err(_) => listing.skipped += 1,
        }
    }
}

pub(crate) fn read_text(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    let format = Format::of(path);
    if format == Format::Plain && is_binary(&bytes) {
        return None;
    }
    extract(format, bytes)
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(BINARY_PROBE_BYTES).any(|&byte| byte == 0)
}
