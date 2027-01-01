//! Passwords and keys in memory.

use alloc::string::String;
use core::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// Text that never shows in a log: `Debug` hides it, and there's no
/// `Display`. It's wiped from memory when dropped.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The text itself, for the one place that sends it.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, c: char) {
        // Grown by hand: `String::push` would leave the old copy behind.
        if self.0.len() + c.len_utf8() > self.0.capacity() {
            let mut grown = String::with_capacity((self.0.capacity() * 2).max(64));
            grown.push_str(&self.0);
            self.0.zeroize();
            self.0 = grown;
        }
        self.0.push(c);
    }

    pub fn pop(&mut self) {
        self.0.pop();
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(String::from(text))
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(secret)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_the_text_and_its_length() {
        #[derive(Debug)]
        #[expect(dead_code, reason = "read through `Debug`")]
        struct Login {
            password: Secret,
        }
        let shown = format!("{:?}", Login { password: Secret::from("hoa-sen") });
        assert_eq!(shown, "Login { password: (secret) }");
    }

    #[test]
    fn typing_grows_past_the_first_buffer() {
        let mut s = Secret::default();
        for _ in 0..200 {
            s.push('ế');
        }
        s.pop();
        assert_eq!(s.reveal().chars().count(), 199);
    }
}
