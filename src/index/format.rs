// SPDX-License-Identifier: AGPL-3.0-only

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::Error;

pub(crate) const MANIFEST_MAGIC: [u8; 4] = *b"DRSH";
pub(crate) const SEGMENT_MAGIC: [u8; 4] = *b"DSEG";
pub(crate) const VERSION: u32 = 3;
pub(crate) const HEADER_BYTES: usize = 44;
pub(crate) const FILE_RECORD_BYTES: usize = 32;
pub(crate) const DOC_RECORD_BYTES: usize = 24;
pub(crate) const TERM_RECORD_BYTES: usize = 40;

pub(crate) fn put_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn put_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Error> {
    let part = bytes.get(at..at + 4).ok_or(Error::Corrupt)?;
    Ok(u32::from_le_bytes(
        part.try_into().map_err(|_| Error::Corrupt)?,
    ))
}

pub(crate) fn u64_at(bytes: &[u8], at: usize) -> Result<u64, Error> {
    let part = bytes.get(at..at + 8).ok_or(Error::Corrupt)?;
    Ok(u64::from_le_bytes(
        part.try_into().map_err(|_| Error::Corrupt)?,
    ))
}

pub(crate) fn put_varint(output: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        output.push(value as u8 | 0x80);
        value >>= 7;
    }
    output.push(value as u8);
}

pub(crate) fn take_varint(input: &mut &[u8]) -> Option<u32> {
    let mut value = 0u32;
    for shift in (0..32).step_by(7) {
        let (&byte, rest) = input.split_first()?;
        *input = rest;
        value |= u32::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

pub(crate) fn write_atomically(output: &Path, sections: &[&[u8]]) -> Result<(), Error> {
    let mut temporary = output.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);

    let file = File::create(&temporary).map_err(|source| Error::io(&temporary, source))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_round_trip() {
        for value in [0, 1, 127, 128, 16_384, u32::MAX] {
            let mut bytes = Vec::new();
            put_varint(&mut bytes, value);
            assert_eq!(take_varint(&mut bytes.as_slice()), Some(value));
        }
    }

    #[test]
    fn truncated_varint_is_rejected() {
        assert_eq!(take_varint(&mut [0x80].as_slice()), None);
    }
}
