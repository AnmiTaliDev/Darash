// SPDX-License-Identifier: AGPL-3.0-only

const MAX_TOKEN_BYTES: usize = 128;

fn is_separator(c: char) -> bool {
    !c.is_alphanumeric()
}

fn is_indexable(token: &&str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN_BYTES
}

pub(crate) fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_separator).filter(is_indexable)
}

pub(crate) fn normalize(token: &str, output: &mut String) {
    output.clear();
    output.extend(token.chars().flat_map(char::to_lowercase));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_non_alphanumeric_characters() {
        let found: Vec<&str> = tokens("fn read_file(path: &str) -> Привет42").collect();
        assert_eq!(found, ["fn", "read", "file", "path", "str", "Привет42"]);
    }

    #[test]
    fn lowercases_unicode() {
        let mut output = String::new();
        normalize("ПоИСК", &mut output);
        assert_eq!(output, "поиск");
    }
}
