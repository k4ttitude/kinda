//! How wide a `progress_bar(..)` item may get: the last part of
//! `progress_bar(thin/track/60%)`. Without it a bar fills the room its
//! slot's other items leave.

use core::{fmt, str::FromStr};

use alloc::format;

use super::ParseError;

#[cfg(test)]
mod tests;

/// The widest a progress bar gets, as a share of its slot's width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaxWidth {
    Percent50,
    Percent60,
    Percent70,
    Percent80,
    Percent90,
    /// No limit but the slot itself. The config leaves it out.
    #[default]
    Full,
}

impl MaxWidth {
    pub const ALL: [Self; 6] = [Self::Percent50, Self::Percent60, Self::Percent70, Self::Percent80, Self::Percent90, Self::Full];

    /// As the config and the settings write it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Percent50 => "50%",
            Self::Percent60 => "60%",
            Self::Percent70 => "70%",
            Self::Percent80 => "80%",
            Self::Percent90 => "90%",
            Self::Full => "100%",
        }
    }

    /// This share of `slot_px`, rounded down.
    #[must_use]
    pub const fn of(self, slot_px: i32) -> i32 {
        let percent = match self {
            Self::Percent50 => 50,
            Self::Percent60 => 60,
            Self::Percent70 => 70,
            Self::Percent80 => 80,
            Self::Percent90 => 90,
            Self::Full => return slot_px,
        };
        // A slot is narrower than the screen's 684 px: far from overflow.
        slot_px.saturating_mul(percent) / 100
    }
}

impl fmt::Display for MaxWidth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for MaxWidth {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL.into_iter().find(|width| width.label() == s).ok_or_else(|| ParseError { message: format!("invalid width {s:?}") })
    }
}
