// SPDX-License-Identifier: AGPL-3.0-only

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum Error {
    Io { path: PathBuf, source: io::Error },
    NotAnIndex,
    UnsupportedVersion(u32),
    Corrupt,
    TooLarge,
    NonUtf8Root,
    EmptyQuery,
}

impl Error {
    pub(crate) fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::NotAnIndex => f.write_str("file is not a darash index"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported index version {version}, rebuild the index")
            }
            Self::Corrupt => f.write_str("index is corrupt, rebuild it"),
            Self::TooLarge => f.write_str("too many files, documents or terms for one index"),
            Self::NonUtf8Root => f.write_str("root directory path is not valid UTF-8"),
            Self::EmptyQuery => f.write_str("query has no searchable terms"),
        }
    }
}

impl std::error::Error for Error {}
