// SPDX-License-Identifier: AGPL-3.0-only

pub(crate) const MAGIC: [u8; 4] = *b"DRSH";
pub(crate) const VERSION: u32 = 2;
pub(crate) const HEADER_BYTES: usize = 52;
pub(crate) const FILE_RECORD_BYTES: usize = 28;
pub(crate) const DOC_RECORD_BYTES: usize = 24;
pub(crate) const TERM_RECORD_BYTES: usize = 40;

pub(crate) fn put_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn put_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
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
