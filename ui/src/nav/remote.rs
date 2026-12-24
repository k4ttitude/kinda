//! What only the remote control for tests needs (`fw/src/remote.rs`): a book
//! opened at a given place, and a line that says what a draw time depends on.

use alloc::{format, string::String};

use super::{Drive, Refresh, Screen, Ui};
use crate::{reader::Position, storage::Storage};

impl<S: Storage> Ui<S> {
    /// Opens the book at `path` on the page that holds `at`, from Home.
    ///
    /// # Errors
    ///
    /// The book or the place couldn't be opened; the screen says why.
    pub fn open_at(&mut self, path: &str, at: Position) -> Result<(), &'static str> {
        self.home();
        self.open_book(path);
        self.sync_session();
        if self.screen() != Screen::Reader {
            return Err("the book didn't open");
        }
        let Some(reader) = &mut self.reader else { return Err("no open book") };
        let went = reader.go_to(&mut self.storage, at);
        self.mark(Refresh::Screen);
        went.map_err(|_| "the place couldn't be read")
    }

    /// Opens the USB drive's screen, which starts it.
    pub fn open_drive(&mut self) {
        self.home();
        self.open(Screen::Files);
        self.open(Screen::UsbDrive(Drive::Waiting));
    }

    /// The screen, the open book's place, and every setting that changes how
    /// long a page takes to draw: two runs compare only if `look` is equal.
    pub fn describe(&self) -> String {
        let place = self.reader.as_ref().map_or_else(String::new, |r| {
            let (at, (page, pages)) = (r.position(), r.page_in_chapter());
            format!(" chapter={} offset={} page={}/{pages} book={}", at.chapter, at.offset, page + 1, r.book().path)
        });
        let font = self.engine.as_ref().map_or("none", |e| e.family());
        format!(
            "screen={:?}{place} look=font:{font} {:?} {:?} {:?} {:?} bars:{}",
            self.screen(),
            self.settings,
            self.render,
            self.ruled,
            self.device.display,
            format!("{}", self.status_bar).replace('\n', ";"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[test]
    fn a_book_opens_at_a_place_from_anywhere() {
        let mut ui = reading();
        ui.open(Screen::Settings);
        let at = Position { chapter: 4, offset: 300 };
        assert_eq!(ui.open_at("/b.txt", at), Ok(()));
        rendered(&mut ui);
        let shown = ui.reader().unwrap().position();
        assert!(shown.chapter == 4 && shown.offset <= 300, "{shown:?}");
        let line = ui.describe();
        assert!(line.starts_with("screen=Reader chapter=4 ") && line.contains(" book=/b.txt look=font:"), "{line}");
        assert!(line.contains("refresh_every") && line.contains("turn_table"), "both change what a turn costs: {line}");
        assert!(!line.contains('\n'));
        // Past the end: the last chapter, as from a saved place.
        assert_eq!(ui.open_at("/b.txt", Position { chapter: 9999, offset: u32::MAX }), Ok(()));
        assert!(ui.open_at("/none.txt", at).is_err());
    }

    #[test]
    fn the_drive_opens_from_a_book() {
        let mut ui = reading();
        ui.open_drive();
        assert!(ui.wants_drive());
    }
}
