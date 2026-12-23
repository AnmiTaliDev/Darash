// SPDX-License-Identifier: AGPL-3.0-only

const HIDDEN_ELEMENTS: [&str; 3] = ["script", "style", "mc:fallback"];

const LINE_ELEMENTS: [&str; 22] = [
    "p",
    "br",
    "div",
    "li",
    "tr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "title",
    "section",
    "article",
    "blockquote",
    "pre",
    "w:p",
    "w:br",
    "text:p",
    "text:h",
    "text:line-break",
    "table:table-row",
];

const SPACE_ELEMENTS: [&str; 7] = [
    "td",
    "th",
    "w:tab",
    "w:rt",
    "w:nobreakhyphen",
    "text:tab",
    "text:s",
];

const WORD_TEXT_TAGS: [&str; 2] = ["<w:t", "<m:t"];

const MAX_ENTITY_BYTES: usize = 10;

pub(crate) fn text(source: &str) -> String {
    let mut output = String::new();
    let mut rest = source;
    while let Some(open) = rest.find('<') {
        push_decoded(&rest[..open], &mut output);
        rest = skip_tag(&rest[open..], &mut output);
    }
    push_decoded(rest, &mut output);
    output
}

pub(crate) fn word_text(source: &str) -> String {
    let mut output = String::new();
    let mut rest = source;
    let mut inside = false;
    while let Some(open) = rest.find('<') {
        if inside {
            push_decoded(&rest[..open], &mut output);
        }
        let tag = &rest[open..];
        inside = opens_word_text(tag);
        rest = skip_tag(tag, &mut output);
    }
    output
}

fn opens_word_text(tag: &str) -> bool {
    let element = &tag[..tag_end(tag)];
    !element.ends_with("/>")
        && WORD_TEXT_TAGS.iter().any(|start| {
            element
                .strip_prefix(start)
                .is_some_and(|rest| rest.starts_with(|c: char| c == '>' || c.is_ascii_whitespace()))
        })
}

fn after<'a>(source: &'a str, marker: &str) -> &'a str {
    source
        .find(marker)
        .map_or("", |found| &source[found + marker.len()..])
}

fn skip_tag<'a>(tag: &'a str, output: &mut String) -> &'a str {
    if tag.starts_with("<!--") {
        return after(tag, "-->");
    }
    if let Some(data) = tag.strip_prefix("<![CDATA[") {
        let end = data.find("]]>").unwrap_or(data.len());
        output.push_str(&data[..end]);
        return after(data, "]]>");
    }
    let body = &tag[1..];
    if !body.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
        output.push('<');
        return body;
    }

    let closing = body.starts_with('/');
    let name: String = body
        .trim_start_matches('/')
        .chars()
        .take_while(|&c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let end = tag_end(tag);
    let rest = &tag[end..];

    if LINE_ELEMENTS.contains(&name.as_str()) {
        output.push('\n');
    } else if SPACE_ELEMENTS.contains(&name.as_str()) {
        output.push(' ');
    }

    let self_closing = tag[..end].ends_with("/>");
    if !closing && !self_closing && HIDDEN_ELEMENTS.contains(&name.as_str()) {
        return skip_element(rest, &name);
    }
    rest
}

fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    for (position, byte) in tag.bytes().enumerate() {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return position + 1,
            None => {}
        }
    }
    tag.len()
}

fn skip_element<'a>(source: &'a str, name: &str) -> &'a str {
    let bytes = source.as_bytes();
    let closing = format!("</{name}");
    let found = bytes
        .windows(closing.len())
        .position(|window| window.eq_ignore_ascii_case(closing.as_bytes()));
    match found {
        Some(start) => {
            let element = &source[start..];
            &element[tag_end(element)..]
        }
        None => "",
    }
}

fn push_decoded(mut raw: &str, output: &mut String) {
    while let Some(start) = raw.find('&') {
        output.push_str(&raw[..start]);
        raw = &raw[start + 1..];
        let end = raw
            .bytes()
            .take(MAX_ENTITY_BYTES)
            .position(|byte| byte == b';');
        match end.and_then(|end| Some((entity(&raw[..end])?, end))) {
            Some((decoded, end)) => {
                output.push(decoded);
                raw = &raw[end + 1..];
            }
            None => output.push('&'),
        }
    }
    output.push_str(raw);
}

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "mdash" => Some('\u{2014}'),
        "ndash" => Some('\u{2013}'),
        "laquo" => Some('\u{ab}'),
        "raquo" => Some('\u{bb}'),
        "copy" => Some('\u{a9}'),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_scripts_and_comments() {
        let source = "<p>Fish &amp; <b>ch</b>ips</p><script>var a = '<p>';</script><!-- x -->done";
        assert_eq!(text(source), "\nFish & chips\ndone");
    }

    #[test]
    fn takes_word_text_only_from_text_elements() {
        let source = concat!(
            "<w:p><wp:posOffset>2286000</wp:posOffset>\n  <w:r><w:t>cons</w:t></w:r>\n  ",
            "<w:r><w:t xml:space=\"preserve\">ectetur </w:t></w:r><w:instrText>PAGE</w:instrText>",
            "<mc:Fallback><w:t>copy</w:t></mc:Fallback><w:delText>gone</w:delText></w:p>",
        );
        assert_eq!(word_text(source), "\nconsectetur \n");
    }

    #[test]
    fn keeps_text_that_only_looks_like_markup() {
        assert_eq!(text("a < b &unknown; &#x41;"), "a < b &unknown; A");
    }
}
