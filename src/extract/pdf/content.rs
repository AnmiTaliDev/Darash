// SPDX-License-Identifier: AGPL-3.0-only

use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::file::PdfFile;
use super::font::Font;
use super::object::{Dictionary, Object, Parser};
use crate::extract::MAX_TEXT_BYTES;

const MAX_FORM_DEPTH: u32 = 8;
const MAX_CONTENT_BYTES: usize = 4 * MAX_TEXT_BYTES;
const SPACE_GAP: f32 = 0.15;
const LINE_GAP: f32 = 0.5;

#[derive(Clone, Copy)]
struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    x: f32,
    y: f32,
}

impl Matrix {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        x: 0.0,
        y: 0.0,
    };

    fn translated(self, x: f32, y: f32) -> Self {
        Self {
            x: self.x + x * self.a + y * self.c,
            y: self.y + x * self.b + y * self.d,
            ..self
        }
    }
}

struct TextState {
    font: Option<Rc<Font>>,
    size: f32,
    leading: f32,
    line: Matrix,
    position: Matrix,
}

pub(super) struct Interpreter<'a> {
    file: &'a PdfFile<'a>,
    fonts: FxHashMap<u32, Rc<Font>>,
    end: Option<(f32, f32)>,
    consumed: usize,
    pub text: String,
}

fn numbers<const N: usize>(operands: &[Object]) -> Option<[f32; N]> {
    let start = operands.len().checked_sub(N)?;
    let mut values = [0.0; N];
    for (value, operand) in values.iter_mut().zip(&operands[start..]) {
        *value = operand.number()?;
    }
    Some(values)
}

fn skip_inline_image(parser: &mut Parser<'_>) {
    let rest = parser.input.get(parser.position..).unwrap_or_default();
    let end = rest.windows(3).position(|window| {
        matches!(window[0], b'\n' | b'\r' | b' ') && window[1] == b'E' && window[2] == b'I'
    });
    parser.position = end.map_or(parser.input.len(), |end| parser.position + end + 3);
}

impl<'a> Interpreter<'a> {
    pub fn new(file: &'a PdfFile<'a>) -> Self {
        Self {
            file,
            fonts: FxHashMap::default(),
            end: None,
            consumed: 0,
            text: String::new(),
        }
    }

    pub fn page(&mut self, content: &[u8], resources: Option<&'a Dictionary>) {
        self.run(content, resources, 0);
        self.text.push('\n');
        self.end = None;
    }

    fn is_full(&self) -> bool {
        self.text.len() > MAX_TEXT_BYTES || self.consumed > MAX_CONTENT_BYTES
    }

    fn load_fonts(&mut self, resources: Option<&'a Dictionary>) -> FxHashMap<&'a [u8], u32> {
        let mut names = FxHashMap::default();
        let file = self.file;
        let Some(fonts) = resources
            .and_then(|resources| resources.get(b"Font".as_slice()))
            .and_then(|fonts| file.dictionary(fonts))
        else {
            return names;
        };
        for (name, font) in fonts {
            let Object::Reference(number) = font else {
                continue;
            };
            if let Some(dictionary) = file.dictionary(font) {
                self.fonts
                    .entry(*number)
                    .or_insert_with(|| Rc::new(Font::load(file, dictionary)));
                names.insert(name.as_slice(), *number);
            }
        }
        names
    }

    fn run(&mut self, content: &[u8], resources: Option<&'a Dictionary>, depth: u32) {
        self.consumed = self.consumed.saturating_add(content.len());
        let names = self.load_fonts(resources);
        let mut state = TextState {
            font: None,
            size: 1.0,
            leading: 0.0,
            line: Matrix::IDENTITY,
            position: Matrix::IDENTITY,
        };
        let mut parser = Parser::new(content, 0);
        let mut operands: Vec<Object> = Vec::new();

        while !self.is_full() {
            let Some(object) = parser.object() else {
                break;
            };
            let Object::Keyword(operator) = object else {
                operands.push(object);
                continue;
            };
            match operator.as_slice() {
                b"cm" => self.break_run(),
                b"BT" => {
                    state.line = Matrix::IDENTITY;
                    state.position = Matrix::IDENTITY;
                }
                b"Tf" => {
                    if let [.., Object::Name(name), Object::Number(size)] = operands.as_slice() {
                        state.font = names
                            .get(name.as_slice())
                            .and_then(|number| self.fonts.get(number))
                            .cloned();
                        state.size = *size;
                    }
                }
                b"TL" => {
                    if let Some([leading]) = numbers(&operands) {
                        state.leading = leading;
                    }
                }
                b"Td" | b"TD" => {
                    if let Some([x, y]) = numbers(&operands) {
                        if operator == b"TD" {
                            state.leading = -y;
                        }
                        state.line = state.line.translated(x, y);
                        state.position = state.line;
                    }
                }
                b"Tm" => {
                    if let Some([a, b, c, d, x, y]) = numbers(&operands) {
                        state.line = Matrix { a, b, c, d, x, y };
                        state.position = state.line;
                    }
                }
                b"T*" => next_line(&mut state),
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if operator == b"'" || operator == b"\"" {
                        next_line(&mut state);
                    }
                    self.show(&mut state, operands.last());
                }
                b"Do" => {
                    if let Some(name) = operands.last().and_then(Object::name) {
                        self.form(name, resources, depth);
                    }
                }
                b"ID" => skip_inline_image(&mut parser),
                _ => {}
            }
            operands.clear();
        }
    }

    fn break_run(&mut self) {
        if self.end.take().is_some() {
            self.text.push(' ');
        }
    }

    fn show(&mut self, state: &mut TextState, operand: Option<&Object>) {
        let Some(font) = state.font.clone() else {
            return;
        };
        match operand {
            Some(Object::String(string)) => self.show_string(state, &font, string),
            Some(Object::Array(parts)) => {
                for part in parts {
                    match part {
                        Object::String(string) => self.show_string(state, &font, string),
                        Object::Number(shift) => {
                            let x = -shift / 1000.0 * state.size;
                            state.position = state.position.translated(x, 0.0);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn show_string(&mut self, state: &mut TextState, font: &Font, string: &[u8]) {
        self.separate(state);
        let mut advance = 0.0;
        for glyph in font.glyphs(string) {
            match glyph.text {
                Some(text) => self.push(text.chars()),
                None => self.push(glyph.fallback.into_iter()),
            }
            advance += glyph.width / 1000.0 * state.size;
        }
        state.position = state.position.translated(advance, 0.0);
        self.end = Some((state.position.x, state.position.y));
    }

    fn separate(&mut self, state: &TextState) {
        let Some((x, y)) = self.end else {
            return;
        };
        let matrix = state.position;
        let height = (state.size * matrix.a.hypot(matrix.b)).abs();
        if (matrix.y - y).abs() > height * LINE_GAP {
            self.text.push('\n');
        } else if matrix.x - x > height * SPACE_GAP || x - matrix.x > height {
            self.text.push(' ');
        }
    }

    fn push(&mut self, characters: impl Iterator<Item = char>) {
        for character in characters {
            match character {
                '\u{fb00}' => self.text.push_str("ff"),
                '\u{fb01}' => self.text.push_str("fi"),
                '\u{fb02}' => self.text.push_str("fl"),
                '\u{fb03}' => self.text.push_str("ffi"),
                '\u{fb04}' => self.text.push_str("ffl"),
                '\u{ad}' => {}
                other if other.is_control() => self.text.push(' '),
                other => self.text.push(other),
            }
        }
    }

    fn form(&mut self, name: &[u8], resources: Option<&'a Dictionary>, depth: u32) {
        if depth >= MAX_FORM_DEPTH {
            return;
        }
        let file = self.file;
        let Some(&Object::Reference(number)) = resources
            .and_then(|resources| resources.get(b"XObject".as_slice()))
            .and_then(|objects| file.dictionary(objects))
            .and_then(|objects| objects.get(name))
        else {
            return;
        };
        let Some(dictionary) = file.get(number).and_then(|form| file.dictionary(form)) else {
            return;
        };
        if dictionary.get(b"Subtype".as_slice()).and_then(Object::name) != Some(b"Form".as_slice())
        {
            return;
        }
        let own = dictionary
            .get(b"Resources".as_slice())
            .and_then(|own| file.dictionary(own));
        if let Some(content) = file.stream(number) {
            self.run(&content, own.or(resources), depth + 1);
        }
    }
}

fn next_line(state: &mut TextState) {
    state.line = state.line.translated(0.0, -state.leading);
    state.position = state.line;
}
