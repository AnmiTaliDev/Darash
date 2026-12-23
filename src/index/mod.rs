// SPDX-License-Identifier: AGPL-3.0-only

mod format;
mod read;
mod write;

pub use read::{Document, Index};
pub use write::{BuildStats, build};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Files,
    Lines,
}
