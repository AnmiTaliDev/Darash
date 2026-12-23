// SPDX-License-Identifier: AGPL-3.0-only

const MAX_CODE_BITS: usize = 15;
const END_OF_BLOCK: u16 = 256;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct Bits<'a> {
    input: &'a [u8],
    position: usize,
    buffer: u32,
    available: u8,
}

impl Bits<'_> {
    fn take(&mut self, count: u8) -> Option<u32> {
        while self.available < count {
            let byte = *self.input.get(self.position)?;
            self.position += 1;
            self.buffer |= u32::from(byte) << self.available;
            self.available += 8;
        }
        let value = self.buffer & ((1 << count) - 1);
        self.buffer >>= count;
        self.available -= count;
        Some(value)
    }

    fn align(&mut self) {
        self.buffer = 0;
        self.available = 0;
    }
}

struct Huffman {
    counts: [u16; MAX_CODE_BITS + 1],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Option<Self> {
        let mut counts = [0u16; MAX_CODE_BITS + 1];
        for &length in lengths {
            *counts.get_mut(usize::from(length))? += 1;
        }
        counts[0] = 0;

        let mut offsets = [0u16; MAX_CODE_BITS + 1];
        for bits in 1..MAX_CODE_BITS {
            offsets[bits + 1] = offsets[bits] + counts[bits];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length > 0 {
                let offset = &mut offsets[usize::from(length)];
                *symbols.get_mut(usize::from(*offset))? = symbol as u16;
                *offset += 1;
            }
        }
        Some(Self { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Option<u16> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for &count in &self.counts[1..] {
            code |= bits.take(1)? as i32;
            let count = i32::from(count);
            if code - first < count {
                return self.symbols.get((index + code - first) as usize).copied();
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

pub(crate) fn zlib(input: &[u8], limit: usize) -> Option<Vec<u8>> {
    let header = u16::from_be_bytes([*input.first()?, *input.get(1)?]);
    if header >> 8 & 0x0f != 8 || header % 31 != 0 || header & 0x20 != 0 {
        return None;
    }
    deflate(input.get(2..)?, limit)
}

pub(crate) fn deflate(input: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut bits = Bits {
        input,
        position: 0,
        buffer: 0,
        available: 0,
    };
    let mut output = Vec::new();
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => stored(&mut bits, &mut output, limit)?,
            1 => {
                let (literals, distances) = fixed_codes()?;
                compressed(&mut bits, &literals, &distances, &mut output, limit)?;
            }
            2 => {
                let (literals, distances) = dynamic_codes(&mut bits)?;
                compressed(&mut bits, &literals, &distances, &mut output, limit)?;
            }
            _ => return None,
        }
        if last {
            return Some(output);
        }
    }
}

fn stored(bits: &mut Bits<'_>, output: &mut Vec<u8>, limit: usize) -> Option<()> {
    bits.align();
    let header = bits.input.get(bits.position..bits.position + 4)?;
    let length = u16::from_le_bytes([header[0], header[1]]);
    if length != !u16::from_le_bytes([header[2], header[3]]) {
        return None;
    }
    let start = bits.position + 4;
    let end = start + usize::from(length);
    output.extend_from_slice(bits.input.get(start..end)?);
    bits.position = end;
    (output.len() <= limit).then_some(())
}

fn fixed_codes() -> Option<(Huffman, Huffman)> {
    let mut lengths = [8u8; 288];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    Some((Huffman::new(&lengths)?, Huffman::new(&[5; 30])?))
}

fn dynamic_codes(bits: &mut Bits<'_>) -> Option<(Huffman, Huffman)> {
    let literal_count = bits.take(5)? as usize + 257;
    let distance_count = bits.take(5)? as usize + 1;
    let length_count = bits.take(4)? as usize + 4;

    let mut code_lengths = [0u8; 19];
    for &position in &CODE_LENGTH_ORDER[..length_count] {
        code_lengths[position] = bits.take(3)? as u8;
    }
    let code = Huffman::new(&code_lengths)?;

    let total = literal_count + distance_count;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let symbol = code.decode(bits)?;
        let (value, repeat) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => (*lengths.last()?, bits.take(2)? + 3),
            17 => (0, bits.take(3)? + 3),
            _ => (0, bits.take(7)? + 11),
        };
        lengths.resize(lengths.len() + repeat as usize, value);
    }
    if lengths.len() != total {
        return None;
    }
    let (literals, distances) = lengths.split_at(literal_count);
    Some((Huffman::new(literals)?, Huffman::new(distances)?))
}

fn compressed(
    bits: &mut Bits<'_>,
    literals: &Huffman,
    distances: &Huffman,
    output: &mut Vec<u8>,
    limit: usize,
) -> Option<()> {
    loop {
        let symbol = literals.decode(bits)?;
        if symbol == END_OF_BLOCK {
            return Some(());
        }
        if symbol < END_OF_BLOCK {
            output.push(symbol as u8);
        } else {
            let code = usize::from(symbol - END_OF_BLOCK - 1);
            let length = usize::from(*LENGTH_BASE.get(code)?)
                + bits.take(*LENGTH_EXTRA.get(code)?)? as usize;
            let code = usize::from(distances.decode(bits)?);
            let distance = usize::from(*DISTANCE_BASE.get(code)?)
                + bits.take(*DISTANCE_EXTRA.get(code)?)? as usize;
            let start = output.len().checked_sub(distance)?;
            for position in start..start + length {
                output.push(output[position]);
            }
        }
        if output.len() > limit {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflates_fixed_block() {
        let data = [
            0x78, 0xda, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x00, 0x91, 0x00, 0x19, 0x91,
            0x04, 0x49,
        ];
        assert_eq!(zlib(&data, 100).unwrap(), b"hello hello");
        assert_eq!(zlib(&data, 4), None);
    }

    #[test]
    fn inflates_stored_block() {
        let data = [0x01, 0x02, 0x00, 0xfd, 0xff, b'o', b'k'];
        assert_eq!(deflate(&data, 10).unwrap(), b"ok");
    }

    #[test]
    fn rejects_truncated_input() {
        assert_eq!(deflate(&[0xcb, 0x48], 100), None);
    }
}
