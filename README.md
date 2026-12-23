# Darash

![License: AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue)

Local full-text search engine for directories of code, notes, logs and documents.

## Dependencies

- Rust 1.88 or newer
- Crates: `memmap2`, `rayon`, `rustc-hash`, `lexopt`

## Build

```sh
cargo build --release
```

The binary is written to `target/release/darash`.

## Name

From the Hebrew root דרש (darash): to seek, to inquire.

## Usage

```sh
darash index ~/notes
darash search borrow checker
darash search 'index*' -n 20
darash search '"disk is full"'
darash index /var/log/myapp --lines -o logs.idx
darash search timeout -i logs.idx
```

`search` prints documents that contain every term, ordered by BM25 score. A term that ends with `*` matches by prefix. Words in double quotes must be adjacent and in order.

Running `index` again reads only files whose size or modification time changed. The index file is still rewritten in full, so this saves time mostly on formats that are slow to extract, such as PDF. `--full` reads every file.

Exit status is 0 when there are matches, 1 when there are none and 2 on error.

## Formats

| Files | Indexed content |
| --- | --- |
| `.html`, `.htm`, `.xhtml` | Text without tags, scripts and styles |
| `.docx` | Body, headers, footers, footnotes and comments |
| `.odt` | Document body |
| `.epub` | XHTML and HTML chapters |
| `.pdf` | Page text |
| Any other | The file as UTF-8 text |

Line numbers for documents refer to the extracted text.

## Limitations

- Hidden files, symbolic links, unsupported binary files, plain text that is not valid UTF-8 and files larger than 64 MiB are not indexed.
- Encrypted PDF files are not indexed. Scanned pages are not recognized. PDF streams must be uncompressed or use FlateDecode. Fonts without a Unicode map or standard glyph names can produce wrong text.
- `.gitignore` is not read.
- A file changed without a change of size and modification time is not read again. Use `--full`.
- Words are sequences of letters and digits. Text without spaces between words, such as Chinese or Japanese, is not segmented.

## Links

- [Contributing](CONTRIBUTING.md)

## License

[GNU Affero General Public License v3.0 only](LICENSE).
