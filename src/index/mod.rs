// SPDX-License-Identifier: AGPL-3.0-only

mod format;
mod read;
mod reuse;
mod write;

pub use read::{Document, Index};
pub(crate) use read::{Posting, take_positions};
pub use write::{BuildStats, build};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Files,
    Lines,
}

impl Mode {
    fn code(self) -> u32 {
        match self {
            Self::Files => 0,
            Self::Lines => 1,
        }
    }

    fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::Files),
            1 => Some(Self::Lines),
            _ => None,
        }
    }
}
