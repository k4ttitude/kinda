//! File transfer: a browser on the same network sends files (`upload` in
//! `kinda-net`), and this puts them on the card. A file is written aside and
//! gets its name only once all of it is there. Nothing on the card is ever
//! replaced or deleted.

use alloc::{format, string::String, vec::Vec};

pub use kinda_net::upload::Refusal;

use super::{
    Refresh, Screen, Ui,
    net::{Ask, Page},
};
use crate::{
    fonts::FONT_DIR,
    storage::{Storage, StorageError, is_book, is_font},
};

/// Where books go.
const BOOK_DIR: &str = "/Books";
/// The file being received.
const PART: &str = "/.kinda/upload.part";
/// The longest name given to a file, without its extension, in bytes. The FAT
/// driver takes 255 in all, and " (99)" and the extension need some.
const MAX_STEM: usize = 240;
/// FAT's largest file.
const MAX_FILE: u64 = u32::MAX as u64;
/// The most files of one name: "Dune (99).epub" is the last.
const MAX_SAME: u32 = 99;
/// The files the screen lists.
pub const LISTED: usize = 4;

/// A file that arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub name: String,
    pub size: u64,
}

/// What the transfer screen shows.
#[derive(Debug, Default)]
pub struct Transfer {
    /// Where the browser goes, once there is a network.
    url: String,
    /// The last files that arrived, the newest first, at most `LISTED`.
    received: Vec<Received>,
    /// How many arrived.
    count: u32,
    /// A browser got the page.
    visited: bool,
    /// The file arriving: where it goes, and how much of it is there.
    coming: Option<(Received, String, u64)>,
}

impl Transfer {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn received(&self) -> &[Received] {
        &self.received
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn visited(&self) -> bool {
        self.visited
    }

    /// The name of the file arriving.
    pub fn coming(&self) -> Option<&str> {
        self.coming.as_ref().map(|(file, ..)| file.name.as_str())
    }
}

impl<S: Storage> Ui<S> {
    pub(super) fn start_transfer(&mut self) {
        self.net.transfer = Transfer::default();
        self.start_net(Ask::Serve);
    }

    /// The server runs at `url`: shows it. The job goes on.
    pub fn serving(&mut self, url: String) {
        self.net.transfer.url = url;
        if let Some(top) = self.stack.last_mut().filter(|s| matches!(s, Screen::Net(Page::Busy(_)))) {
            *top = Screen::Net(Page::Transfer);
        }
        self.mark(Refresh::Screen);
    }

    /// A browser opened the page.
    pub fn visited(&mut self) {
        if !core::mem::replace(&mut self.net.transfer.visited, true) {
            self.mark(Refresh::Partial);
        }
    }

    /// A file comes. Shows its name: a large one takes a while.
    ///
    /// # Errors
    ///
    /// It isn't a file Kinda reads, or there's no place for it.
    pub fn upload_begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
        let name = clean_name(name).ok_or(Refusal::Kind)?;
        if size > MAX_FILE {
            return Err(Refusal::TooBig);
        }
        let dir = if is_font(&name) { FONT_DIR } else { BOOK_DIR };
        let path = self.free_path(dir, &name).map_err(|_| Refusal::Card)?;
        self.storage.append(PART, 0, &[]).map_err(|_| Refusal::Card)?;
        self.net.transfer.coming = Some((Received { name, size }, path, 0));
        self.mark(Refresh::Partial);
        Ok(())
    }

    /// The next part of it.
    ///
    /// # Errors
    ///
    /// The card didn't take it. The file is given up: call `upload_abort`.
    pub fn upload_piece(&mut self, piece: &[u8]) -> Result<(), Refusal> {
        let (file, _, got) = self.net.transfer.coming.as_mut().ok_or(Refusal::Card)?;
        // The server counts too; a file must never pass what was checked.
        if *got + piece.len() as u64 > file.size {
            return Err(Refusal::Card);
        }
        self.storage.append(PART, *got, piece).map_err(|_| Refusal::Card)?;
        *got += piece.len() as u64;
        Ok(())
    }

    /// All of it is there: gives it its name.
    ///
    /// # Errors
    ///
    /// It's incomplete, or the card gave an error. It's gone then.
    pub fn upload_end(&mut self) -> Result<(), Refusal> {
        let (file, path, got) = self.net.transfer.coming.take().ok_or(Refusal::Card)?;
        self.mark(Refresh::Partial);
        if got != file.size || self.storage.rename(PART, &path).is_err() {
            self.drop_part();
            return Err(Refusal::Card);
        }
        let transfer = &mut self.net.transfer;
        transfer.count = transfer.count.saturating_add(1);
        transfer.received.insert(0, file);
        transfer.received.truncate(LISTED);
        Ok(())
    }

    /// The rest of it won't come.
    pub fn upload_abort(&mut self) {
        if self.net.transfer.coming.take().is_some() {
            self.drop_part();
            self.mark(Refresh::Partial);
        }
    }

    fn drop_part(&mut self) {
        // Left there, the next file replaces it.
        self.storage.remove(PART).unwrap_or(());
    }

    /// The transfer is over, however it ended.
    pub(super) fn transfer_over(&mut self) {
        self.upload_abort();
        if self.net.transfer.count > 0 {
            // The card has new books: the library lists them again, and home
            // when it comes up.
            self.library = None;
        }
    }

    /// A path in `dir` for a file called `name`, with a number if there's one
    /// of that name already.
    fn free_path(&mut self, dir: &str, name: &str) -> Result<String, StorageError> {
        let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
        for n in 1..=MAX_SAME {
            let path = if n == 1 { format!("{dir}/{name}") } else { format!("{dir}/{stem} ({n}).{extension}") };
            match self.storage.size(&path) {
                Err(StorageError::NotFound) => return Ok(path),
                Ok(_) | Err(StorageError::TooBig) => {}
                Err(e) => return Err(e),
            }
        }
        Err(StorageError::Io)
    }
}

/// `name`, from a browser, as one a FAT card takes and Kinda lists. `None` if
/// it isn't a book or a font.
fn clean_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    // The FAT driver has no characters past U+FFFF, such as emoji.
    let allowed = |c: char| if c.is_control() || c > '\u{FFFF}' || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c };
    let mut stem: String = stem.chars().map(allowed).collect();
    stem.truncate(stem.floor_char_boundary(MAX_STEM));
    // A dot in front hides a file, and FAT drops spaces and dots at the end.
    let stem = stem.trim_matches([' ', '.']);
    let name = format!("{}.{}", if stem.is_empty() { "file" } else { stem }, extension.to_ascii_lowercase());
    (is_book(&name) || is_font(&name)).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Action,
            net::{Do, Failed, tests::press},
            tests::*,
        },
        *,
    };
    use crate::{
        Event, Key,
        net::{Access, Change, Done, Failure, Job, Ssid},
        storage::MemStorage,
    };

    type Ui = super::super::Ui<MemStorage>;

    const URL: &str = "http://192.168.1.23/4821";

    fn running(card: MemStorage) -> Ui {
        let mut ui = Ui::new(card);
        ui.change_net(Change::Joined(Access { ssid: Ssid::new(b"home").unwrap(), password: None }));
        ui.act(Action::Open(Screen::Settings));
        press(&mut ui, Action::Net(Do::Transfer));
        rendered(&mut ui);
        let Some(Job::Serve { networks }) = ui.take_net_job() else { panic!("a server") };
        assert_eq!(networks.len(), 1);
        ui.serving(URL.into());
        assert_eq!((rendered(&mut ui), ui.screen()), (Some(Refresh::Screen), Screen::Net(Page::Transfer)));
        ui
    }

    fn send(ui: &mut Ui, name: &str, data: &[u8]) -> Result<(), Refusal> {
        ui.upload_begin(name, data.len() as u64)?;
        for piece in data.chunks(3) {
            ui.upload_piece(piece)?;
        }
        ui.upload_end()
    }

    #[test]
    fn files_land_where_kinda_finds_them() {
        let mut ui = running(MemStorage::default());
        send(&mut ui, "Lục Vân Tiên.txt", b"Truoc den").unwrap();
        send(&mut ui, "Serif.OTF", b"font").unwrap();
        send(&mut ui, "empty.epub", b"").unwrap();
        let files: Vec<&str> = ui.storage.files.keys().map(String::as_str).filter(|p| !p.ends_with(".json")).collect();
        assert_eq!(files, ["/.kinda/fonts/Serif.otf", "/Books/Lục Vân Tiên.txt", "/Books/empty.epub"]);
        assert_eq!(ui.storage.files["/Books/Lục Vân Tiên.txt"], b"Truoc den");
        assert_eq!((ui.net.transfer.count(), ui.net.transfer.received()[0].name.as_str()), (3, "empty.epub"));
        rendered(&mut ui);
        // Stop: the radio goes off, and the library has them.
        press(&mut ui, Action::Net(Do::Cancel));
        assert!(ui.net_stopping());
        ui.net_done(Done::Stopped);
        ui.handle(Event::Key(Key::Home));
        rendered(&mut ui);
        assert!(ui.shelf.row.iter().any(|b| b.path == "/Books/Lục Vân Tiên.txt"), "{:?}", ui.shelf.row);
    }

    #[test]
    fn nothing_on_the_card_is_replaced() {
        let mut ui = running(MemStorage::with(&[("/Books/Dune.epub", b"mine")]));
        for _ in 0..2 {
            send(&mut ui, "Dune.epub", b"theirs").unwrap();
        }
        assert_eq!(ui.storage.files["/Books/Dune.epub"], b"mine");
        assert_eq!(ui.storage.files["/Books/Dune (3).epub"], b"theirs");
        for n in 4..=MAX_SAME {
            send(&mut ui, "Dune.epub", &n.to_le_bytes()).unwrap();
        }
        assert_eq!(send(&mut ui, "Dune.epub", b"one more"), Err(Refusal::Card));
    }

    #[test]
    fn a_file_that_doesnt_arrive_leaves_nothing() {
        let mut ui = running(MemStorage::default());
        let clean = |ui: &Ui| assert!(!ui.storage.files.keys().any(|p| p == PART || p.starts_with("/Books")) && ui.net.transfer.coming().is_none());
        ui.upload_begin("a.epub", 9).unwrap();
        ui.upload_piece(b"half").unwrap();
        assert_eq!(ui.net.transfer.coming(), Some("a.epub"));
        rendered(&mut ui);
        ui.upload_abort();
        clean(&ui);
        // Too short, too long, and a card that's full.
        ui.upload_begin("a.epub", 9).unwrap();
        ui.upload_piece(b"half").unwrap();
        assert_eq!(ui.upload_end(), Err(Refusal::Card));
        clean(&ui);
        ui.upload_begin("a.epub", 2).unwrap();
        assert_eq!(ui.upload_piece(b"half"), Err(Refusal::Card));
        ui.upload_abort();
        clean(&ui);
        ui.upload_begin("a.epub", 9).unwrap();
        ui.storage.fail_writes = true;
        assert_eq!(ui.upload_piece(b"half"), Err(Refusal::Card));
        ui.upload_abort();
        clean(&ui);
        assert_eq!(ui.upload_begin("a.epub", 9), Err(Refusal::Card));
        ui.storage.fail_writes = false;
        // Stopped in the middle.
        ui.upload_begin("a.epub", 9).unwrap();
        ui.upload_piece(b"half").unwrap();
        ui.net_done(Done::Stopped);
        clean(&ui);
        // Out of turn.
        assert_eq!((ui.upload_piece(b"x"), ui.upload_end()), (Err(Refusal::Card), Err(Refusal::Card)));
    }

    #[test]
    fn names_from_a_browser_are_made_safe() {
        for (name, clean) in [
            ("Dune.epub", Some("Dune.epub")),
            ("DUNE.EPUB", Some("DUNE.epub")),
            ("../../.kinda/state.txt", Some("state.txt")),
            ("C:\\books\\a.epub", Some("a.epub")),
            (".hidden.epub", Some("hidden.epub")),
            ("...epub", Some("file.epub")),
            (" a . .epub", Some("a.epub")),
            ("what? a \"b\":*.txt", Some("what_ a _b___.txt")),
            ("a\nb\0.txt", Some("a_b_.txt")),
            ("state.json", None),
            ("epub", None),
            ("", None),
            ("a.epub/", None),
        ] {
            assert_eq!(clean_name(name).as_deref(), clean, "{name:?}");
        }
        let long = clean_name(&format!("{}.epub", "ế".repeat(400))).unwrap();
        assert_eq!(long.len(), MAX_STEM + 5);
        assert_eq!(clean_name("Dune 🚀.epub").as_deref(), Some("Dune _.epub"));
        // The card takes them, also with a number.
        let mut ui = running(MemStorage::default());
        for name in ["字".repeat(200), "ế".repeat(400), "📚 Dune".into()] {
            for _ in 0..2 {
                send(&mut ui, &format!("{name}.epub"), b"book").unwrap();
            }
        }
        assert_eq!(ui.upload_begin("big.epub", MAX_FILE + 1), Err(Refusal::TooBig));
    }

    #[test]
    fn keys_stop_it_and_it_never_sleeps_meanwhile() {
        let mut ui = running(MemStorage::default());
        ui.tick(3 * 3_600_000);
        assert!(!ui.wants_sleep());
        ui.visited();
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        ui.visited();
        assert_eq!(rendered(&mut ui), None);
        ui.handle(Event::Key(Key::Next));
        assert!(!ui.net_stopping());
        ui.handle(Event::Key(Key::Home));
        assert!(ui.net_stopping());
        ui.net_done(Done::Failed(Failure::Idle));
        assert_eq!((ui.screen(), ui.net.failed()), (Screen::Net(Page::Failed), Some(Failed::Job(Failure::Idle))));
        press(&mut ui, Action::Back);
        assert_eq!(ui.screen(), Screen::Settings);
    }
}
