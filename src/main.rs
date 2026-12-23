// SPDX-License-Identifier: AGPL-3.0-only

mod cli;

use std::io::{self, BufWriter, ErrorKind, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use darash::{Index, Mode, Query, build, search, snippet};

use cli::Command;

const EXIT_NO_MATCHES: u8 = 1;
const EXIT_FAILURE: u8 = 2;

type Failure = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            if is_broken_pipe(error.as_ref()) {
                return ExitCode::SUCCESS;
            }
            eprintln!("darash: {error}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

fn is_broken_pipe(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == ErrorKind::BrokenPipe)
}

fn run() -> Result<ExitCode, Failure> {
    match cli::parse(lexopt::Parser::from_env())? {
        Command::Help => writeln!(io::stdout(), "{}", cli::USAGE)?,
        Command::Version => writeln!(io::stdout(), "darash {}", env!("CARGO_PKG_VERSION"))?,
        Command::Index {
            root,
            output,
            mode,
            full,
        } => run_index(&root, &output, mode, full)?,
        Command::Search {
            query,
            index,
            limit,
        } => return run_search(&query, &index, limit),
    }
    Ok(ExitCode::SUCCESS)
}

fn run_index(root: &Path, output: &Path, mode: Mode, full: bool) -> Result<(), Failure> {
    let started = Instant::now();
    let stats = build(root, output, mode, full)?;
    writeln!(
        io::stdout(),
        "indexed {} files ({} unchanged), {} documents, {} segments, {} skipped in {:.2?}",
        stats.files,
        stats.reused,
        stats.documents,
        stats.segments,
        stats.skipped,
        started.elapsed()
    )?;
    Ok(())
}

fn run_search(query: &str, index: &Path, limit: usize) -> Result<ExitCode, Failure> {
    let query = Query::parse(query)?;
    let started = Instant::now();
    let index = Index::open(index)?;
    let results = search(&index, &query, limit)?;
    let elapsed = started.elapsed();

    let root = index.root();
    let mut out = BufWriter::new(io::stdout().lock());
    for hit in &results.hits {
        let document = index.document(hit.document)?;
        let path = document.path.replace(char::is_control, "?");
        match snippet(root, &document, &query) {
            Some(found) => writeln!(out, "{path}:{}: {}", found.line, found.text)?,
            None => writeln!(out, "{path}: (changed since indexing)")?,
        }
    }
    out.flush()?;
    eprintln!("{} matches in {elapsed:.2?}", results.total);

    if results.total == 0 {
        return Ok(ExitCode::from(EXIT_NO_MATCHES));
    }
    Ok(ExitCode::SUCCESS)
}
