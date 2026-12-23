// SPDX-License-Identifier: AGPL-3.0-only

use std::ops::Range;

use rustc_hash::FxHashMap;

use super::object::{Dictionary, Object, Parser, is_space};
use crate::extract::MAX_TEXT_BYTES;
use crate::extract::inflate::zlib;

const MAX_REFERENCE_CHAIN: usize = 8;

struct Stored {
    offset: usize,
    object: Object,
    stream: Option<Range<usize>>,
}

pub(super) struct PdfFile<'a> {
    input: &'a [u8],
    objects: FxHashMap<u32, Stored>,
    encrypted: bool,
}

fn find(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    let found = haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)?;
    Some(from + found)
}

fn skip_back(input: &[u8], mut end: usize, wanted: fn(u8) -> bool) -> usize {
    while end > 0 && wanted(input[end - 1]) {
        end -= 1;
    }
    end
}

fn is_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

fn object_number(input: &[u8], keyword: usize) -> Option<u32> {
    let generation_end = skip_back(input, keyword, is_space);
    let generation_start = skip_back(input, generation_end, is_digit);
    let number_end = skip_back(input, generation_start, is_space);
    let number_start = skip_back(input, number_end, is_digit);
    if generation_end == keyword || number_end == generation_start {
        return None;
    }
    std::str::from_utf8(&input[number_start..number_end])
        .ok()?
        .parse()
        .ok()
}

impl<'a> PdfFile<'a> {
    pub fn read(input: &'a [u8]) -> Self {
        let mut file = Self {
            input,
            objects: FxHashMap::default(),
            encrypted: false,
        };
        file.scan();
        file.find_encryption();
        if !file.encrypted {
            file.expand_object_streams();
        }
        file
    }

    pub fn is_encrypted(&self) -> bool {
        self.encrypted
    }

    fn scan(&mut self) {
        let mut at = 0;
        while let Some(keyword) = find(self.input, at, b"obj") {
            at = keyword + 3;
            let Some(number) = object_number(self.input, keyword) else {
                continue;
            };
            let mut parser = Parser::new(self.input, at);
            let Some(object) = parser.object() else {
                continue;
            };
            let stream = self.stream_range(&object, &mut parser);
            at = stream.as_ref().map_or(parser.position, |range| range.end);
            self.objects.insert(
                number,
                Stored {
                    offset: keyword,
                    object,
                    stream,
                },
            );
        }
    }

    fn stream_range(&self, object: &Object, parser: &mut Parser<'_>) -> Option<Range<usize>> {
        let Object::Dictionary(dictionary) = object else {
            return None;
        };
        parser.skip_space();
        if !self.input.get(parser.position..)?.starts_with(b"stream") {
            return None;
        }
        let mut start = parser.position + b"stream".len();
        if self.input.get(start) == Some(&b'\r') {
            start += 1;
        }
        if self.input.get(start) == Some(&b'\n') {
            start += 1;
        }
        let declared = dictionary
            .get(b"Length".as_slice())
            .and_then(Object::number)
            .and_then(|length| start.checked_add(length as usize))
            .filter(|&end| self.ends_stream(end));
        let end = match declared {
            Some(end) => end,
            None => find(self.input, start, b"endstream")?,
        };
        Some(start..end)
    }

    fn ends_stream(&self, end: usize) -> bool {
        let mut parser = Parser::new(self.input, end);
        parser.skip_space();
        self.input
            .get(parser.position..)
            .is_some_and(|rest| rest.starts_with(b"endstream"))
    }

    fn find_encryption(&mut self) {
        let in_streams = self.objects.values().any(|stored| {
            stored.stream.is_some()
                && matches!(&stored.object, Object::Dictionary(dictionary)
                    if dictionary.contains_key(b"Encrypt".as_slice()))
        });
        let mut in_trailers = false;
        let mut at = 0;
        while let Some(keyword) = find(self.input, at, b"trailer") {
            at = keyword + b"trailer".len();
            if let Some(Object::Dictionary(trailer)) = Parser::new(self.input, at).object() {
                in_trailers |= trailer.contains_key(b"Encrypt".as_slice());
            }
        }
        self.encrypted = in_streams || in_trailers;
    }

    fn expand_object_streams(&mut self) {
        let mut containers: Vec<(usize, u32)> = self
            .objects
            .iter()
            .filter(|(_, stored)| is_type(&stored.object, b"ObjStm"))
            .map(|(&number, stored)| (stored.offset, number))
            .collect();
        containers.sort_unstable();

        let mut total = 0;
        for (offset, number) in containers {
            let Some(data) = self.stream(number) else {
                continue;
            };
            total += data.len();
            if total > MAX_TEXT_BYTES {
                return;
            }
            self.expand_object_stream(number, offset, &data);
        }
    }

    fn expand_object_stream(&mut self, container: u32, offset: usize, data: &[u8]) {
        let Some(Object::Dictionary(dictionary)) = self.get(container) else {
            return;
        };
        let value = |key: &[u8]| dictionary.get(key).and_then(Object::number);
        let (Some(count), Some(first)) = (value(b"N"), value(b"First")) else {
            return;
        };
        let mut header = Parser::new(data, 0);
        let mut found = Vec::new();
        for _ in 0..count as usize {
            let (Some(Object::Number(number)), Some(Object::Number(start))) =
                (header.object(), header.object())
            else {
                break;
            };
            let at = (first as usize).saturating_add(start as usize);
            if let Some(object) = Parser::new(data, at).object() {
                found.push((number as u32, object));
            }
        }
        for (number, object) in found {
            let newer = self
                .objects
                .get(&number)
                .is_none_or(|known| known.offset < offset);
            if newer {
                self.objects.insert(
                    number,
                    Stored {
                        offset,
                        object,
                        stream: None,
                    },
                );
            }
        }
    }

    pub fn get(&self, number: u32) -> Option<&Object> {
        self.objects.get(&number).map(|stored| &stored.object)
    }

    pub fn resolve<'b>(&'b self, mut object: &'b Object) -> Option<&'b Object> {
        for _ in 0..MAX_REFERENCE_CHAIN {
            match object {
                Object::Reference(number) => object = self.get(*number)?,
                _ => return Some(object),
            }
        }
        None
    }

    pub fn entry<'b>(&'b self, dictionary: &'b Dictionary, key: &[u8]) -> Option<&'b Object> {
        self.resolve(dictionary.get(key)?)
    }

    pub fn dictionary<'b>(&'b self, object: &'b Object) -> Option<&'b Dictionary> {
        match self.resolve(object)? {
            Object::Dictionary(dictionary) => Some(dictionary),
            _ => None,
        }
    }

    pub fn catalog(&self) -> Option<&Dictionary> {
        let stored = self
            .objects
            .values()
            .filter(|stored| is_type(&stored.object, b"Catalog"))
            .max_by_key(|stored| stored.offset)?;
        self.dictionary(&stored.object)
    }

    pub fn stream(&self, number: u32) -> Option<Vec<u8>> {
        let stored = self.objects.get(&number)?;
        let data = self.input.get(stored.stream.clone()?)?;
        let Object::Dictionary(dictionary) = &stored.object else {
            return None;
        };
        let filter = match self.entry(dictionary, b"Filter") {
            None => return Some(data.to_vec()),
            Some(Object::Array(filters)) if filters.len() == 1 => filters[0].name(),
            Some(Object::Array(filters)) if filters.is_empty() => return Some(data.to_vec()),
            Some(filter) => filter.name(),
        };
        match filter? {
            b"FlateDecode" => zlib(data, MAX_TEXT_BYTES),
            _ => None,
        }
    }
}

fn is_type(object: &Object, wanted: &[u8]) -> bool {
    match object {
        Object::Dictionary(dictionary) => {
            dictionary.get(b"Type".as_slice()).and_then(Object::name) == Some(wanted)
        }
        _ => false,
    }
}
