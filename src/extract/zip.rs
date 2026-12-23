// SPDX-License-Identifier: AGPL-3.0-only

use super::MAX_TEXT_BYTES;
use super::inflate::deflate;

const END_SIGNATURE: &[u8] = b"PK\x05\x06";
const ENTRY_SIGNATURE: &[u8] = b"PK\x01\x02";
const END_SEARCH_BYTES: usize = 22 + u16::MAX as usize;

pub(crate) struct Entry<'a> {
    pub name: &'a str,
    method: u16,
    compressed: usize,
    header: usize,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let value = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
    usize::try_from(value).ok()
}

pub(crate) fn entries(archive: &[u8]) -> Option<Vec<Entry<'_>>> {
    let tail = archive.len().saturating_sub(END_SEARCH_BYTES);
    let end = tail
        + archive[tail..]
            .windows(END_SIGNATURE.len())
            .rposition(|window| window == END_SIGNATURE)?;
    let count = u16_at(archive, end + 10)?;
    let mut at = u32_at(archive, end + 16)?;

    let mut entries = Vec::new();
    for _ in 0..count {
        if archive.get(at..at + 4)? != ENTRY_SIGNATURE {
            return None;
        }
        let name_length = usize::from(u16_at(archive, at + 28)?);
        let extra_length = usize::from(u16_at(archive, at + 30)?);
        let comment_length = usize::from(u16_at(archive, at + 32)?);
        let name = archive.get(at + 46..at + 46 + name_length)?;
        entries.push(Entry {
            name: std::str::from_utf8(name).unwrap_or_default(),
            method: u16_at(archive, at + 10)?,
            compressed: u32_at(archive, at + 20)?,
            header: u32_at(archive, at + 42)?,
        });
        at += 46 + name_length + extra_length + comment_length;
    }
    Some(entries)
}

pub(crate) fn read(archive: &[u8], entry: &Entry<'_>) -> Option<Vec<u8>> {
    let name_length = usize::from(u16_at(archive, entry.header.checked_add(26)?)?);
    let extra_length = usize::from(u16_at(archive, entry.header.checked_add(28)?)?);
    let start = entry.header.checked_add(30 + name_length + extra_length)?;
    let data = archive.get(start..start.checked_add(entry.compressed)?)?;
    match entry.method {
        0 => Some(data.to_vec()),
        8 => deflate(data, MAX_TEXT_BYTES),
        _ => None,
    }
}
