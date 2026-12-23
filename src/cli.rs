// SPDX-License-Identifier: AGPL-3.0-only

use std::path::PathBuf;

use darash::Mode;
use lexopt::prelude::*;

pub const USAGE: &str = "\
Usage:
  darash index <DIR> [-o FILE] [--lines]
  darash search <QUERY>... [-i FILE] [-n COUNT]

Commands:
  index     Build an index of the text files in DIR
  search    Print documents that contain every query term

Options:
  -o, --output FILE   Index file to write (default: .darash.idx)
  -i, --index FILE    Index file to read (default: .darash.idx)
  -l, --lines         Treat every line as a separate document
  -n, --limit COUNT   Maximum number of results (default: 10)
  -h, --help          Print help
  -V, --version       Print version

A term that ends with * matches by prefix.";

const DEFAULT_INDEX: &str = ".darash.idx";
const DEFAULT_LIMIT: usize = 10;

pub enum Command {
    Help,
    Version,
    Index {
        root: PathBuf,
        output: PathBuf,
        mode: Mode,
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
    while let Some(argument) = parser.next()? {
        match argument {
            Short('o') | Long("output") => output = parser.value()?.into(),
            Short('l') | Long("lines") => mode = Mode::Lines,
            Short('h') | Long("help") => return Ok(Command::Help),
            Value(value) if root.is_none() => root = Some(PathBuf::from(value)),
            _ => return Err(argument.unexpected()),
        }
    }
    let root = root.ok_or("missing directory to index")?;
    Ok(Command::Index { root, output, mode })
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
