// SPDX-License-Identifier: AGPL-3.0-only

const NAMED: [(&str, &str); 58] = [
    ("space", " "),
    ("exclam", "!"),
    ("quotedbl", "\""),
    ("numbersign", "#"),
    ("dollar", "$"),
    ("percent", "%"),
    ("ampersand", "&"),
    ("quotesingle", "'"),
    ("quoteright", "'"),
    ("quoteleft", "'"),
    ("parenleft", "("),
    ("parenright", ")"),
    ("asterisk", "*"),
    ("plus", "+"),
    ("comma", ","),
    ("hyphen", "-"),
    ("period", "."),
    ("slash", "/"),
    ("zero", "0"),
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("colon", ":"),
    ("semicolon", ";"),
    ("less", "<"),
    ("equal", "="),
    ("greater", ">"),
    ("question", "?"),
    ("at", "@"),
    ("bracketleft", "["),
    ("backslash", "\\"),
    ("bracketright", "]"),
    ("asciicircum", "^"),
    ("underscore", "_"),
    ("grave", "`"),
    ("braceleft", "{"),
    ("bar", "|"),
    ("braceright", "}"),
    ("asciitilde", "~"),
    ("endash", "\u{2013}"),
    ("emdash", "\u{2014}"),
    ("quotedblleft", "\""),
    ("quotedblright", "\""),
    ("bullet", "\u{2022}"),
    ("minus", "-"),
    ("ff", "ff"),
    ("fi", "fi"),
    ("fl", "fl"),
    ("ffi", "ffi"),
    ("ffl", "ffl"),
    ("germandbls", "\u{df}"),
    ("dotlessi", "i"),
];

pub(super) fn glyph_text(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok()?;
    if name.len() == 1 {
        return Some(name.to_owned());
    }
    if let Some(&(_, text)) = NAMED.iter().find(|(known, _)| *known == name) {
        return Some(text.to_owned());
    }
    let code = u32::from_str_radix(name.strip_prefix("uni")?, 16).ok()?;
    char::from_u32(code).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_glyph_names() {
        assert_eq!(glyph_text(b"T").as_deref(), Some("T"));
        assert_eq!(glyph_text(b"parenleft").as_deref(), Some("("));
        assert_eq!(glyph_text(b"uni0416").as_deref(), Some("Ж"));
        assert_eq!(glyph_text(b"g123"), None);
    }
}
