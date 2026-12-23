// SPDX-License-Identifier: AGPL-3.0-only

use std::fs;
use std::path::PathBuf;

use darash::{BuildStats, Error, Index, Mode, Query, build, search, snippet};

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

    fn rebuild(&self, mode: Mode) -> BuildStats {
        let output = self.directory.join("index");
        build(&self.directory.join("data"), &output, mode, false).unwrap()
    }

    fn index(&self, mode: Mode) -> Index {
        let output = self.directory.join("index");
        build(&self.directory.join("data"), &output, mode, false).unwrap();
        Index::open(&output).unwrap()
    }
}

fn total(index: &Index, query: &str) -> usize {
    search(index, &Query::parse(query).unwrap(), 1)
        .unwrap()
        .total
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
    let found = snippet(index.root(), &document, &query).unwrap();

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
    let segment = output.join("segment-0");

    let bytes = fs::read(&segment).unwrap();
    fs::write(&segment, &bytes[..bytes.len() - 1]).unwrap();
    assert!(matches!(Index::open(&output), Err(Error::Corrupt)));

    fs::write(output.join("manifest"), b"not an index").unwrap();
    assert!(matches!(Index::open(&output), Err(Error::NotAnIndex)));
}

#[test]
fn does_not_overwrite_unrelated_files_or_directories() {
    let fixture = Fixture::new("unrelated", &[("a.txt", b"word")]);
    let data = fixture.directory.join("data");
    let file = fixture.directory.join("notes");
    fs::write(&file, "keep me").unwrap();

    for output in [&file, &data] {
        let result = build(&data, output, Mode::Files, false);
        assert!(matches!(result, Err(Error::NotAnIndex)));
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "keep me");
}

#[test]
fn skips_its_own_directory_inside_the_root() {
    let fixture = Fixture::new("inside", &[("a.txt", b"word")]);
    let data = fixture.directory.join("data");
    let output = data.join("index");
    build(&data, &output, Mode::Files, false).unwrap();

    let stats = build(&data, &output, Mode::Files, false).unwrap();

    assert_eq!((stats.files, stats.reused, stats.skipped), (1, 1, 0));
}

#[test]
fn adds_small_changes_as_segments_and_merges_them() {
    let names: Vec<String> = (0..40).map(|number| format!("{number}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(|name| (name.as_str(), "common base".as_bytes()))
        .collect();
    let fixture = Fixture::new("segments", &files);
    let data = fixture.directory.join("data");
    let output = fixture.directory.join("index");
    assert_eq!(fixture.rebuild(Mode::Files).segments, 1);
    let first = fs::read(output.join("segment-0")).unwrap();

    fs::write(data.join("0.txt"), "common edited text").unwrap();
    let stats = fixture.rebuild(Mode::Files);

    assert_eq!((stats.segments, stats.reused, stats.documents), (2, 39, 40));
    assert_eq!(fs::read(output.join("segment-0")).unwrap(), first);
    let index = Index::open(&output).unwrap();
    assert_eq!(total(&index, "common"), 40);
    assert_eq!(total(&index, "base"), 39);
    assert_eq!(total(&index, "\"common edited\""), 1);

    for number in 1..40 {
        fs::write(data.join(format!("{number}.txt")), "common rewritten file").unwrap();
        assert!(fixture.rebuild(Mode::Files).segments <= 7);
    }
    let index = Index::open(&output).unwrap();
    assert_eq!(total(&index, "common"), 40);
    assert_eq!(total(&index, "base"), 0);
    assert_eq!(total(&index, "\"common rewritten file\""), 39);
}

#[test]
fn remembers_unsupported_files() {
    let fixture = Fixture::new("remembered", &[("a.bin", b"\0"), ("b.txt", b"word")]);
    fixture.rebuild(Mode::Files);
    let manifest = fixture.directory.join("index").join("manifest");
    let written = fs::metadata(&manifest).unwrap().modified().unwrap();

    let stats = fixture.rebuild(Mode::Files);

    assert_eq!((stats.files, stats.reused, stats.skipped), (1, 1, 1));
    assert_eq!(
        fs::metadata(&manifest).unwrap().modified().unwrap(),
        written
    );
}

#[test]
fn matches_phrases_in_order() {
    let fixture = Fixture::new(
        "phrases",
        &[
            ("a.txt", b"the disk\nfull of data, disk is full"),
            ("b.txt", b"full disk"),
        ],
    );
    let index = fixture.index(Mode::Files);

    assert_eq!(paths(&index, "disk full").len(), 2);
    assert_eq!(paths(&index, "\"full disk\""), ["b.txt"]);
    assert_eq!(paths(&index, "\"disk full\""), ["a.txt"]);
    assert_eq!(paths(&index, "\"is fu*\""), ["a.txt"]);
    assert!(paths(&index, "\"data full\"").is_empty());
}

#[test]
fn reuses_unchanged_files() {
    let fixture = Fixture::new(
        "incremental",
        &[("a.txt", b"alpha one"), ("c.txt", b"gamma shared")],
    );
    assert_eq!(fixture.rebuild(Mode::Files).reused, 0);
    assert_eq!(fixture.rebuild(Mode::Files).reused, 2);

    let data = fixture.directory.join("data");
    fs::write(data.join("b.txt"), "beta shared").unwrap();
    fs::write(data.join("a.txt"), "alpha changed text").unwrap();
    assert_eq!(fixture.rebuild(Mode::Files).reused, 1);

    let index = Index::open(&fixture.directory.join("index")).unwrap();
    assert_eq!(paths(&index, "\"alpha changed\""), ["a.txt"]);
    let mut shared = paths(&index, "shared");
    shared.sort();
    assert_eq!(shared, ["b.txt", "c.txt"]);
    assert_eq!(paths(&index, "\"gamma shared\""), ["c.txt"]);
    assert!(paths(&index, "one").is_empty());

    fs::remove_file(data.join("c.txt")).unwrap();
    assert_eq!(fixture.rebuild(Mode::Files).reused, 2);
    let index = Index::open(&fixture.directory.join("index")).unwrap();
    assert!(paths(&index, "gamma").is_empty());
}

#[test]
fn does_not_reuse_an_index_built_in_another_mode() {
    let fixture = Fixture::new("modes", &[("a.txt", b"one\ntwo\n")]);
    fixture.rebuild(Mode::Files);

    let stats = fixture.rebuild(Mode::Lines);

    assert_eq!((stats.reused, stats.documents), (0, 2));
}
