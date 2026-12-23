# Darash

![License: AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue)

Local full-text search engine for directories of code, notes, logs and other text files.

## Dependencies

- Rust 1.85 or newer
- Crates: `memmap2`, `rayon`, `rustc-hash`, `lexopt`

## Build

```sh
cargo build --release
```

The binary is written to `target/release/darash`.

## Usage

```sh
darash index ~/notes
darash search borrow checker
darash search 'index*' -n 20
darash index /var/log/myapp --lines -o logs.idx
darash search timeout -i logs.idx
```

`search` prints documents that contain every term, ordered by BM25 score. A term that ends with `*` matches by prefix.

Exit status is 0 when there are matches, 1 when there are none and 2 on error.

## Limitations

- Hidden files, symbolic links, binary files, files that are not valid UTF-8 and files larger than 64 MiB are not indexed.
- `.gitignore` is not read.
- The index is rebuilt in full on every run of `index`.
- Words are sequences of letters and digits. Text without spaces between words, such as Chinese or Japanese, is not segmented.

## Links

- [Contributing](CONTRIBUTING.md)

## License

[GNU Affero General Public License v3.0 only](LICENSE).
