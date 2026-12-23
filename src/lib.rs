// SPDX-License-Identifier: AGPL-3.0-only

mod error;
mod extract;
mod index;
mod search;
mod snippet;
mod source;
mod tokenize;

pub use error::Error;
pub use index::{BuildStats, Document, Index, Mode, build};
pub use search::{Hit, Query, Results, search};
pub use snippet::{Snippet, snippet};
