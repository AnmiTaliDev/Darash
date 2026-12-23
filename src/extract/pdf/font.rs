// SPDX-License-Identifier: AGPL-3.0-only

use rustc_hash::FxHashMap;

use super::file::PdfFile;
use super::glyphs::glyph_text;
use super::object::{Dictionary, Object, Parser};

const DEFAULT_WIDTH: f32 = 500.0;
const DEFAULT_CID_WIDTH: f32 = 1000.0;
const MAX_RANGE: u32 = 0x1_0000;

pub(super) struct Font {
    unicode: FxHashMap<u32, String>,
    widths: FxHashMap<u32, f32>,
    default_width: f32,
    code_bytes: usize,
}

pub(super) struct Glyph<'a> {
    pub text: Option<&'a str>,
    pub fallback: Option<char>,
    pub width: f32,
}

fn code_of(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0, |code, &byte| code << 8 | u32::from(byte))
}

fn utf16(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_be_bytes(pair));
    char::decode_utf16(units).filter_map(Result::ok).collect()
}

impl Font {
    pub fn load(file: &PdfFile<'_>, dictionary: &Dictionary) -> Self {
        let composite = dictionary.get(b"Subtype".as_slice()).and_then(Object::name)
            == Some(b"Type0".as_slice());
        let mut font = Self {
            unicode: FxHashMap::default(),
            widths: FxHashMap::default(),
            default_width: DEFAULT_WIDTH,
            code_bytes: if composite { 2 } else { 1 },
        };
        if let Some(Object::Reference(number)) = dictionary.get(b"ToUnicode".as_slice())
            && let Some(data) = file.stream(*number)
        {
            font.read_unicode_map(&data);
        }
        if !composite {
            font.read_differences(file, dictionary);
        }
        if composite {
            font.read_composite_widths(file, dictionary);
        } else {
            font.read_simple_widths(file, dictionary);
        }
        font
    }

    pub fn glyphs<'a>(&'a self, string: &'a [u8]) -> impl Iterator<Item = Glyph<'a>> {
        string.chunks(self.code_bytes).map(|bytes| {
            let code = code_of(bytes);
            let readable =
                self.code_bytes == 1 && (bytes[0].is_ascii_graphic() || bytes[0] >= 0xa0);
            Glyph {
                text: self.unicode.get(&code).map(String::as_str),
                fallback: match bytes[0] {
                    b' ' if self.code_bytes == 1 => Some(' '),
                    byte => readable.then(|| char::from(byte)),
                },
                width: self
                    .widths
                    .get(&code)
                    .copied()
                    .unwrap_or(self.default_width),
            }
        })
    }

    fn read_unicode_map(&mut self, data: &[u8]) {
        let mut parser = Parser::new(data, 0);
        let mut operands = Vec::new();
        while let Some(object) = parser.object() {
            let Object::Keyword(keyword) = object else {
                operands.push(object);
                continue;
            };
            match keyword.as_slice() {
                b"endcodespacerange" => {
                    if let Some(low) = operands.first().and_then(Object::string) {
                        self.code_bytes = low.len().clamp(1, 4);
                    }
                }
                b"endbfchar" => self.add_characters(&operands),
                b"endbfrange" => self.add_ranges(&operands),
                _ => {}
            }
            operands.clear();
        }
    }

    fn add_characters(&mut self, operands: &[Object]) {
        for pair in operands.as_chunks::<2>().0 {
            if let (Some(code), Some(text)) = (pair[0].string(), pair[1].string()) {
                self.unicode.insert(code_of(code), utf16(text));
            }
        }
    }

    fn add_ranges(&mut self, operands: &[Object]) {
        for triple in operands.as_chunks::<3>().0 {
            let (Some(low), Some(high)) = (triple[0].string(), triple[1].string()) else {
                continue;
            };
            let (low, high) = (code_of(low), code_of(high));
            if high < low || high - low >= MAX_RANGE {
                continue;
            }
            for offset in 0..=high - low {
                let text = match &triple[2] {
                    Object::String(first) => shifted(first, offset),
                    Object::Array(texts) => texts
                        .get(offset as usize)
                        .and_then(Object::string)
                        .map(utf16),
                    _ => None,
                };
                if let Some(text) = text {
                    self.unicode.insert(low + offset, text);
                }
            }
        }
    }

    fn read_differences(&mut self, file: &PdfFile<'_>, dictionary: &Dictionary) {
        let Some(differences) = dictionary
            .get(b"Encoding".as_slice())
            .and_then(|encoding| file.dictionary(encoding))
            .and_then(|encoding| file.entry(encoding, b"Differences"))
            .and_then(Object::array)
        else {
            return;
        };
        let mut code = 0u32;
        for item in differences {
            match item {
                Object::Number(start) => code = *start as u32,
                Object::Name(name) => {
                    if let Some(text) = glyph_text(name) {
                        self.unicode.entry(code).or_insert(text);
                    }
                    code = code.saturating_add(1);
                }
                _ => {}
            }
        }
    }

    fn read_simple_widths(&mut self, file: &PdfFile<'_>, dictionary: &Dictionary) {
        let first = file
            .entry(dictionary, b"FirstChar")
            .and_then(Object::number);
        let widths = file.entry(dictionary, b"Widths").and_then(Object::array);
        let (Some(first), Some(widths)) = (first, widths) else {
            return;
        };
        for (offset, width) in widths.iter().enumerate() {
            if let Some(width) = file.resolve(width).and_then(Object::number) {
                self.widths
                    .insert((first as u32).saturating_add(offset as u32), width);
            }
        }
    }

    fn read_composite_widths(&mut self, file: &PdfFile<'_>, dictionary: &Dictionary) {
        self.default_width = DEFAULT_CID_WIDTH;
        let Some(descendant) = file
            .entry(dictionary, b"DescendantFonts")
            .and_then(Object::array)
            .and_then(<[Object]>::first)
            .and_then(|first| file.dictionary(first))
        else {
            return;
        };
        if let Some(width) = file.entry(descendant, b"DW").and_then(Object::number) {
            self.default_width = width;
        }
        let Some(widths) = file.entry(descendant, b"W").and_then(Object::array) else {
            return;
        };
        let mut rest = widths;
        while let [first, second, tail @ ..] = rest {
            let Some(first) = first.number() else {
                return;
            };
            let first = first as u32;
            if let Some(Object::Array(list)) = file.resolve(second) {
                for (offset, width) in list.iter().enumerate() {
                    if let Some(width) = width.number() {
                        self.widths
                            .insert(first.saturating_add(offset as u32), width);
                    }
                }
                rest = tail;
                continue;
            }
            let (Some(last), Some((width, tail))) = (second.number(), tail.split_first()) else {
                return;
            };
            let last = (last as u32).min(first.saturating_add(MAX_RANGE));
            if let Some(width) = width.number() {
                for code in first..=last {
                    self.widths.insert(code, width);
                }
            }
            rest = tail;
        }
    }
}

fn shifted(first: &[u8], offset: u32) -> Option<String> {
    let mut text = utf16(first);
    let last = text.pop()?;
    text.push(char::from_u32(u32::from(last).checked_add(offset)?)?);
    Some(text)
}
