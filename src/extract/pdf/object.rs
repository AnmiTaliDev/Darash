// SPDX-License-Identifier: AGPL-3.0-only

use rustc_hash::FxHashMap;

const MAX_DEPTH: u32 = 32;

pub(super) type Dictionary = FxHashMap<Vec<u8>, Object>;

#[derive(Debug, Clone)]
pub(super) enum Object {
    Number(f32),
    Name(Vec<u8>),
    String(Vec<u8>),
    Array(Vec<Object>),
    Dictionary(Dictionary),
    Reference(u32),
    Keyword(Vec<u8>),
}

impl Object {
    pub fn number(&self) -> Option<f32> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&[u8]> {
        match self {
            Self::Name(value) => Some(value),
            _ => None,
        }
    }

    pub fn string(&self) -> Option<&[u8]> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn array(&self) -> Option<&[Object]> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }
}

pub(super) fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 12 | b'\r' | b' ')
}

fn is_regular(byte: u8) -> bool {
    !is_space(byte) && !b"()<>[]{}/%".contains(&byte)
}

fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|value| value as u8)
}

pub(super) struct Parser<'a> {
    pub input: &'a [u8],
    pub position: usize,
}

impl<'a> Parser<'a> {
    pub fn new(input: &'a [u8], position: usize) -> Self {
        Self { input, position }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.position).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.position += 1;
        Some(byte)
    }

    pub fn skip_space(&mut self) {
        while let Some(byte) = self.peek() {
            if byte == b'%' {
                while !matches!(self.next(), None | Some(b'\n' | b'\r')) {}
            } else if is_space(byte) {
                self.position += 1;
            } else {
                return;
            }
        }
    }

    pub fn object(&mut self) -> Option<Object> {
        self.value(0)
    }

    fn value(&mut self, depth: u32) -> Option<Object> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_space();
        match self.peek()? {
            b'/' => {
                self.position += 1;
                Some(Object::Name(self.regular().to_vec()))
            }
            b'(' => self.literal_string(),
            b'<' if self.input.get(self.position + 1) == Some(&b'<') => self.dictionary(depth),
            b'<' => self.hex_string(),
            b'[' => self.array(depth),
            byte if is_regular(byte) => Some(self.word()),
            byte => {
                self.position += 1;
                Some(Object::Keyword(vec![byte]))
            }
        }
    }

    fn regular(&mut self) -> &'a [u8] {
        let start = self.position;
        while self.peek().is_some_and(is_regular) {
            self.position += 1;
        }
        &self.input[start..self.position]
    }

    fn word(&mut self) -> Object {
        let word = self.regular();
        let text = std::str::from_utf8(word).unwrap_or_default();
        let Ok(number) = text.parse::<f32>() else {
            return Object::Keyword(word.to_vec());
        };
        match self.reference_tail() {
            Some(()) => Object::Reference(text.parse().unwrap_or_default()),
            None => Object::Number(number),
        }
    }

    fn reference_tail(&mut self) -> Option<()> {
        let start = self.position;
        self.skip_space();
        let generation = self.regular();
        let is_number = !generation.is_empty() && generation.iter().all(u8::is_ascii_digit);
        self.skip_space();
        if is_number && self.regular() == b"R" {
            return Some(());
        }
        self.position = start;
        None
    }

    fn literal_string(&mut self) -> Option<Object> {
        self.position += 1;
        let mut value = Vec::new();
        let mut depth = 0u32;
        loop {
            match self.next()? {
                b'\\' => self.escape(&mut value)?,
                b'(' => {
                    depth += 1;
                    value.push(b'(');
                }
                b')' if depth == 0 => return Some(Object::String(value)),
                b')' => {
                    depth -= 1;
                    value.push(b')');
                }
                byte => value.push(byte),
            }
        }
    }

    fn escape(&mut self, value: &mut Vec<u8>) -> Option<()> {
        match self.next()? {
            b'n' => value.push(b'\n'),
            b'r' => value.push(b'\r'),
            b't' => value.push(b'\t'),
            b'b' => value.push(8),
            b'f' => value.push(12),
            b'\r' => {
                if self.peek() == Some(b'\n') {
                    self.position += 1;
                }
            }
            b'\n' => {}
            digit @ b'0'..=b'7' => {
                let mut code = u32::from(digit - b'0');
                for _ in 0..2 {
                    let Some(next @ b'0'..=b'7') = self.peek() else {
                        break;
                    };
                    code = code * 8 + u32::from(next - b'0');
                    self.position += 1;
                }
                value.push(code as u8);
            }
            other => value.push(other),
        }
        Some(())
    }

    fn hex_string(&mut self) -> Option<Object> {
        self.position += 1;
        let mut digits = Vec::new();
        loop {
            match self.next()? {
                b'>' => break,
                byte => digits.extend(hex_value(byte)),
            }
        }
        let value = digits
            .chunks(2)
            .map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0))
            .collect();
        Some(Object::String(value))
    }

    fn array(&mut self, depth: u32) -> Option<Object> {
        self.position += 1;
        let mut values = Vec::new();
        loop {
            self.skip_space();
            if self.peek()? == b']' {
                self.position += 1;
                return Some(Object::Array(values));
            }
            values.push(self.value(depth + 1)?);
        }
    }

    fn dictionary(&mut self, depth: u32) -> Option<Object> {
        self.position += 2;
        let mut entries = Dictionary::default();
        loop {
            self.skip_space();
            match self.next()? {
                b'>' => {
                    self.position += 1;
                    return Some(Object::Dictionary(entries));
                }
                b'/' => {
                    let key = self.regular().to_vec();
                    let value = self.value(depth + 1)?;
                    entries.insert(key, value);
                }
                _ => return None,
            }
        }
    }
}
