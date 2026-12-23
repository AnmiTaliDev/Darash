// SPDX-License-Identifier: AGPL-3.0-only

mod content;
mod file;
mod font;
mod glyphs;
mod object;

use rustc_hash::FxHashSet;

use content::Interpreter;
use file::PdfFile;
use object::{Dictionary, Object};

const HEADER: &[u8] = b"%PDF-";

pub(crate) fn text(input: &[u8]) -> Option<String> {
    if !input.starts_with(HEADER) {
        return None;
    }
    let file = PdfFile::read(input);
    if file.is_encrypted() {
        return None;
    }
    let root = file.catalog()?.get(b"Pages".as_slice())?;
    let mut interpreter = Interpreter::new(&file);
    let mut visited = FxHashSet::default();
    let mut pending: Vec<(&Object, Option<&Dictionary>)> = vec![(root, None)];

    while let Some((node, inherited)) = pending.pop() {
        if let Object::Reference(number) = node
            && !visited.insert(*number)
        {
            continue;
        }
        let Some(dictionary) = file.dictionary(node) else {
            continue;
        };
        let resources = dictionary
            .get(b"Resources".as_slice())
            .and_then(|own| file.dictionary(own))
            .or(inherited);
        match file.entry(dictionary, b"Kids").and_then(Object::array) {
            Some(kids) => pending.extend(kids.iter().rev().map(|kid| (kid, resources))),
            None => interpreter.page(&page_content(&file, dictionary), resources),
        }
    }
    Some(interpreter.text)
}

fn page_content(file: &PdfFile<'_>, page: &Dictionary) -> Vec<u8> {
    let parts = match page.get(b"Contents".as_slice()) {
        Some(single @ Object::Reference(_)) => match file.resolve(single) {
            Some(Object::Array(parts)) => parts.as_slice(),
            _ => std::slice::from_ref(single),
        },
        Some(Object::Array(parts)) => parts.as_slice(),
        _ => &[],
    };
    let mut content = Vec::new();
    for part in parts {
        if let Object::Reference(number) = part
            && let Some(data) = file.stream(*number)
        {
            content.extend_from_slice(&data);
            content.push(b'\n');
        }
    }
    content
}
