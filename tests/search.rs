// SPDX-License-Identifier: AGPL-3.0-only

use std::fs;
use std::path::PathBuf;

use darash::{Error, Index, Mode, Query, build, search, snippet};

struct Fixture {
    directory: PathBuf,
}

impl Fixture {
    fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
        let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&directory);
        for (path, contents) in files {
            let path = directory.join("data").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        Self { directory }
    }

    fn index(&self, mode: Mode) -> Index {
        let output = self.directory.join("index");
        build(&self.directory.join("data"), &output, mode).unwrap();
        Index::open(&output).unwrap()
    }
}

fn paths(index: &Index, query: &str) -> Vec<String> {
    let query = Query::parse(query).unwrap();
    let results = search(index, &query, 10).unwrap();
    results
        .hits
        .iter()
        .map(|hit| index.document(hit.document).unwrap().path.to_owned())
        .collect()
}

#[test]
fn requires_every_term_and_ranks_by_frequency() {
    let fixture = Fixture::new(
        "ranking",
        &[
            ("a.txt", b"rust search engine"),
            ("b.txt", b"rust rust rust search"),
            ("nested/c.txt", b"search only"),
        ],
    );
    let index = fixture.index(Mode::Files);

    assert_eq!(paths(&index, "RUST search"), ["b.txt", "a.txt"]);
    assert_eq!(paths(&index, "engine"), ["a.txt"]);
    assert!(paths(&index, "rust missing").is_empty());
}

#[test]
fn matches_prefixes_across_terms() {
    let fixture = Fixture::new(
        "prefix",
        &[("a.txt", b"indexing"), ("b.txt", "индекс index".as_bytes())],
    );
    let index = fixture.index(Mode::Files);

    assert_eq!(paths(&index, "index*").len(), 2);
    assert_eq!(paths(&index, "index"), ["b.txt"]);
    assert_eq!(paths(&index, "инд*"), ["b.txt"]);
}

#[test]
fn skips_binary_and_hidden_files() {
    let fixture = Fixture::new(
        "skipped",
        &[
            ("text.txt", b"needle"),
            ("binary.bin", b"needle\0"),
            (".hidden", b"needle"),
        ],
    );
    let index = fixture.index(Mode::Files);

    assert_eq!(paths(&index, "needle"), ["text.txt"]);
}

#[test]
fn returns_single_lines_in_lines_mode() {
    let fixture = Fixture::new(
        "lines",
        &[("log", b"ok start\n\nerror: disk full\nok end\n")],
    );
    let index = fixture.index(Mode::Lines);
    let query = Query::parse("disk").unwrap();

    let results = search(&index, &query, 10).unwrap();
    let document = index.document(results.hits[0].document).unwrap();
    let found = snippet(index.root().unwrap(), &document, &query).unwrap();

    assert_eq!(index.document_count(), 3);
    assert_eq!(found.line, 3);
    assert_eq!(found.text, "error: disk full");
}

#[test]
fn limits_hits_and_keeps_the_total() {
    let fixture = Fixture::new("limit", &[("log", b"x\nx\nx\n")]);
    let index = fixture.index(Mode::Lines);

    let results = search(&index, &Query::parse("x").unwrap(), 2).unwrap();

    assert_eq!((results.hits.len(), results.total), (2, 3));
}

#[test]
fn rejects_foreign_and_truncated_files() {
    let fixture = Fixture::new("invalid", &[("a.txt", b"word")]);
    fixture.index(Mode::Files);
    let output = fixture.directory.join("index");

    let bytes = fs::read(&output).unwrap();
    fs::write(&output, &bytes[..bytes.len() - 1]).unwrap();
    assert!(matches!(Index::open(&output), Err(Error::Corrupt)));

    fs::write(&output, b"not an index").unwrap();
    assert!(matches!(Index::open(&output), Err(Error::NotAnIndex)));
}
