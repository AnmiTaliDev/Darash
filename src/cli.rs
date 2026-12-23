// SPDX-License-Identifier: AGPL-3.0-only

use std::path::PathBuf;

use darash::Mode;
use lexopt::prelude::*;

pub const USAGE: &str = "\
Usage:
  darash index <DIR> [-o DIR] [--lines] [--full]
  darash search <QUERY>... [-i DIR] [-n COUNT]

Commands:
  index     Build an index of the text files in DIR
  search    Print documents that contain every query term and phrase

Options:
  -o, --output DIR    Index directory to write (default: .darash.idx)
  -i, --index DIR     Index directory to read (default: .darash.idx)
  -l, --lines         Treat every line as a separate document
  -f, --full          Ignore the existing index and read every file
  -n, --limit COUNT   Maximum number of results (default: 10)
  -h, --help          Print help
  -V, --version       Print version

A term that ends with * matches by prefix. Words in double quotes must be
adjacent and in order.";

const DEFAULT_INDEX: &str = ".darash.idx";
const DEFAULT_LIMIT: usize = 10;

pub enum Command {
    Help,
    Version,
    Index {
        root: PathBuf,
        output: PathBuf,
        mode: Mode,
        full: bool,
    },
    Search {
        query: String,
        index: PathBuf,
        limit: usize,
    },
}

pub fn parse(mut parser: lexopt::Parser) -> Result<Command, lexopt::Error> {
    match parser.next()? {
        Some(Value(name)) if name == "index" => parse_index(parser),
        Some(Value(name)) if name == "search" => parse_search(parser),
        Some(Short('h') | Long("help")) | None => Ok(Command::Help),
        Some(Short('V') | Long("version")) => Ok(Command::Version),
        Some(argument) => Err(argument.unexpected()),
    }
}

fn parse_index(mut parser: lexopt::Parser) -> Result<Command, lexopt::Error> {
    let mut root = None;
    let mut output = PathBuf::from(DEFAULT_INDEX);
    let mut mode = Mode::Files;
    let mut full = false;
    while let Some(argument) = parser.next()? {
        match argument {
            Short('o') | Long("output") => output = parser.value()?.into(),
            Short('l') | Long("lines") => mode = Mode::Lines,
            Short('f') | Long("full") => full = true,
            Short('h') | Long("help") => return Ok(Command::Help),
            Value(value) if root.is_none() => root = Some(PathBuf::from(value)),
            _ => return Err(argument.unexpected()),
        }
    }
    let root = root.ok_or("missing directory to index")?;
    Ok(Command::Index {
        root,
        output,
        mode,
        full,
    })
}

fn parse_search(mut parser: lexopt::Parser) -> Result<Command, lexopt::Error> {
    let mut words = Vec::new();
    let mut index = PathBuf::from(DEFAULT_INDEX);
    let mut limit = DEFAULT_LIMIT;
    while let Some(argument) = parser.next()? {
        match argument {
            Short('i') | Long("index") => index = parser.value()?.into(),
            Short('n') | Long("limit") => limit = parser.value()?.parse()?,
            Short('h') | Long("help") => return Ok(Command::Help),
            Value(value) => words.push(value.string()?),
            _ => return Err(argument.unexpected()),
        }
    }
    Ok(Command::Search {
        query: words.join(" "),
        index,
        limit,
    })
}
