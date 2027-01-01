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
    screens::transfer::Code,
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
/// The screen shows what happened once nothing did for this long. A panel
/// update while the radio is on may come out uneven, so there are few.
const QUIET_MS: u64 = 3000;
/// Names Windows keeps for devices: a PC couldn't open or delete such a file.
const RESERVED: [&str; 4] = ["con", "prn", "aux", "nul"];
/// The files the screen lists.
pub const LISTED: usize = 4;

/// A file that arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub name: String,
    pub size: u64,
}

/// What the transfer screen shows. Downloaded fonts go through it too.
#[derive(Debug, Default)]
pub struct Transfer {
    /// Where the browser goes, once there is a network.
    url: String,
    /// That as a QR code.
    code: Option<Code>,
    /// The last files that arrived, the newest first, at most `LISTED`.
    received: Vec<Received>,
    /// How many arrived.
    count: u32,
    /// A browser got the page.
    visited: bool,
    /// The file arriving: where it goes, and how much of it is there.
    coming: Option<(Received, String, u64)>,
    /// The library doesn't know of files that arrived.
    fresh: bool,
    /// When to show what isn't yet.
    show_at: Option<u64>,
    /// An input changed the screen, which doesn't wait for the file's end.
    answering: bool,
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

    pub fn code(&self) -> Option<&Code> {
        self.code.as_ref()
    }

    pub(super) fn show_at(&self) -> Option<u64> {
        self.show_at
    }
}

impl<S: Storage> Ui<S> {
    pub(super) fn start_transfer(&mut self) {
        self.net.transfer = Transfer::default();
        self.drop_part();
        self.start_net(Ask::Serve);
    }

    /// The server runs at `url`: shows it. The job goes on.
    pub fn serving(&mut self, url: String) {
        self.net.transfer.code = Code::new(&url);
        self.net.transfer.url = url;
        self.net.connected = true;
        if let Some(top) = self.stack.last_mut().filter(|s| matches!(s, Screen::Net(Page::Busy(_)))) {
            *top = Screen::Net(Page::Transfer);
        }
        self.mark(Refresh::Screen);
    }

    /// A browser opened the page.
    pub fn visited(&mut self) {
        if !core::mem::replace(&mut self.net.transfer.visited, true) {
            self.show_transfer_soon();
        }
    }

    /// Whether the screen isn't drawn for now, as the radio is on.
    ///
    /// While a font downloads, all of the time but once, for the icon that says
    /// it's connected (`connected`): nothing else on its screen changes, and
    /// the battery is drawn after it. File transfer has
    /// to show its address, so there it's until that's known, and while a file
    /// arrives, when the radio works hardest. An answer to the user's own
    /// input doesn't wait for the file. A change of the battery does, and may
    /// be drawn between two files.
    pub fn holds_draws(&self) -> bool {
        if !self.net.job_runs() {
            return false;
        }
        let transfer = &self.net.transfer;
        if self.is_getting_font() {
            return !transfer.answering;
        }
        transfer.url.is_empty() || transfer.coming.is_some() && !transfer.answering
    }

    /// An input is answered on the transfer screen, if it changed anything.
    pub(super) fn answer_now(&mut self) {
        self.net.transfer.answering = self.dirty.is_some();
    }

    /// The screen was drawn.
    pub(super) fn transfer_drawn(&mut self) {
        self.net.transfer.answering = false;
    }

    fn show_transfer_soon(&mut self) {
        // Its screen says nothing of single files.
        if self.is_getting_font() {
            return;
        }
        self.net.transfer.show_at = Some(self.clock_ms.saturating_add(QUIET_MS));
    }

    /// Shows what arrived, once it's quiet.
    pub(super) fn tick_transfer(&mut self) {
        if self.net.transfer.show_at.is_some_and(|at| self.clock_ms >= at) {
            self.net.transfer.show_at = None;
            self.mark(Refresh::Partial);
        }
    }

    /// A file comes. The browser shows how far it is, not Kinda.
    ///
    /// # Errors
    ///
    /// It isn't a file Kinda reads, or there's no place for it.
    pub fn upload_begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
        let name = clean_name(name).ok_or(Refusal::Kind)?;
        if size > MAX_FILE {
            return Err(Refusal::TooBig);
        }
        let path = match self.font_place(&name) {
            Some(place) => place,
            None => self.free_path(if is_font(&name) { FONT_DIR } else { BOOK_DIR }, &name),
        };
        let path = path.map_err(|_| Refusal::Card)?;
        self.storage.append(PART, 0, &[]).map_err(|_| Refusal::Card)?;
        let transfer = &mut self.net.transfer;
        transfer.coming = Some((Received { name, size }, path, 0));
        // Its end sets a new time.
        transfer.show_at = None;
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
        self.show_transfer_soon();
        if got != file.size || self.storage.rename(PART, &path).is_err() {
            self.drop_part();
            return Err(Refusal::Card);
        }
        let transfer = &mut self.net.transfer;
        transfer.fresh |= is_book(&path);
        transfer.count = transfer.count.saturating_add(1);
        transfer.received.insert(0, file);
        transfer.received.truncate(LISTED);
        Ok(())
    }

    /// The rest of it won't come.
    pub fn upload_abort(&mut self) {
        if self.net.transfer.coming.take().is_some() {
            self.drop_part();
            self.show_transfer_soon();
        }
    }

    fn drop_part(&mut self) {
        // The card's code logs why it couldn't. The next file replaces it.
        self.storage.remove(PART).unwrap_or(());
    }

    /// Deletes what a power cut, or a card pulled out, left of a file. Call it
    /// at the start, unless the battery is too low to write.
    pub fn drop_old_part(&mut self) {
        if self.storage.size(PART).is_ok() {
            self.drop_part();
        }
    }

    /// The transfer is over, however it ended, or there was none.
    pub(super) fn transfer_over(&mut self) {
        self.upload_abort();
        self.net.transfer.show_at = None;
        if core::mem::take(&mut self.net.transfer.fresh) {
            // The card has new books: the library lists them again, and home
            // when it comes up.
            self.library = None;
        }
    }

    /// Whether `dir` has a file of `size` bytes called `name`, or that with a
    /// number, as `free_path` gives it.
    pub(super) fn has_file(&mut self, dir: &str, name: &str, size: u64) -> bool {
        for n in 1..=MAX_SAME {
            match self.storage.size(&numbered(dir, name, n)) {
                Ok(found) if found == size => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// A path in `dir` for a file called `name`, with a number if there's one
    /// of that name already.
    pub(super) fn free_path(&mut self, dir: &str, name: &str) -> Result<String, StorageError> {
        for n in 1..=MAX_SAME {
            let path = numbered(dir, name, n);
            match self.storage.size(&path) {
                Err(StorageError::NotFound) => return Ok(path),
                Ok(_) | Err(StorageError::TooBig) => {}
                Err(e) => return Err(e),
            }
        }
        Err(StorageError::Io)
    }
}

/// "/Books/Dune.epub", or "/Books/Dune (2).epub" for the second of that name.
fn numbered(dir: &str, name: &str, n: u32) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    if n == 1 { format!("{dir}/{name}") } else { format!("{dir}/{stem} ({n}).{extension}") }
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
    // "con.old.txt" is a device too.
    let device = stem.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let numbered = device.strip_prefix("com").or_else(|| device.strip_prefix("lpt")).is_some_and(|n| n.len() == 1 && n.bytes().all(|b| matches!(b, b'1'..=b'9')));
    let mark = if numbered || RESERVED.contains(&device.as_str()) { "_" } else { "" };
    let name = format!("{mark}{}.{}", if stem.is_empty() { "file" } else { stem }, extension.to_ascii_lowercase());
    (is_book(&name) || is_font(&name)).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Action, Overlay,
            net::{Do, Failed, tests::press},
            tests::*,
        },
        *,
    };
    use crate::{
        Event, Key,
        light::Light,
        screens,
        statusbar::Battery,
        view::Frame,
        net::{Access, Change, Done, Failure, Job, Ssid},
        storage::MemStorage,
    };

    use embedded_graphics::{pixelcolor::Gray4, prelude::*};

    type Ui = super::super::Ui<MemStorage>;

    const URL: &str = "http://192.168.1.23/4821";

    fn running(card: MemStorage) -> Ui {
        let mut ui = Ui::new(card);
        ui.change_net(Change::Joined(Access { ssid: Ssid::new(b"home").unwrap(), password: None }));
        ui.act(Action::Open(Screen::Settings));
        press(&mut ui, Action::Net(Do::Transfer));
        rendered(&mut ui);
        assert!(!ui.net_connected(), "not yet");
        let Some(Job::Serve { networks }) = ui.take_net_job() else { panic!("a server") };
        assert_eq!(networks.len(), 1);
        assert!(!ui.net_connected(), "still joining");
        assert!(ui.holds_draws(), "joining: there's no address to show yet");
        ui.serving(URL.into());
        assert!(!ui.holds_draws(), "the address is shown");
        assert_eq!((rendered(&mut ui), ui.screen()), (Some(Refresh::Screen), Screen::Net(Page::Transfer)));
        ui
    }

    /// Design note: the strip's icon says "connected", and there's none for
    /// "off".
    #[test]
    fn the_wifi_icon_shows_only_while_connected() {
        let mut ui = running(MemStorage::default());
        assert!(ui.net_connected());
        ui.show(Overlay::LowBattery(5), None);
        assert!(ui.net_connected(), "under a dialog too");
        ui.net_done(Done::Stopped);
        assert!(!ui.net_connected());
        let ink = |wifi| {
            let mut drawn = Ink(0);
            let mut frame = crate::view::Frame::draw(&mut drawn).with_wifi(wifi);
            frame.strip("12:00");
            frame.finish().unwrap();
            drawn.0
        };
        assert!(ink(true) > ink(false), "an icon more, not another one");
    }

    /// Counts the pixels drawn left of the battery icon, right of the middle.
    struct Ink(u32);
    impl OriginDimensions for Ink {
        fn size(&self) -> Size {
            crate::SCREEN_SIZE
        }
    }
    impl DrawTarget for Ink {
        type Color = Gray4;
        type Error = core::convert::Infallible;
        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            self.0 += pixels.into_iter().filter(|Pixel(at, color)| (400..590).contains(&at.x) && color.luma() < 8).count() as u32;
            Ok(())
        }
    }

    fn send(ui: &mut Ui, name: &str, data: &[u8]) -> Result<(), Refusal> {
        ui.upload_begin(name, data.len() as u64)?;
        for piece in data.chunks(3) {
            ui.upload_piece(piece)?;
        }
        ui.upload_end()
    }

    #[test]
    fn a_card_put_back_keeps_no_half_file() {
        let mut ui = running(MemStorage::default());
        ui.upload_begin("a.epub", 9).unwrap();
        ui.upload_piece(b"half").unwrap();
        ui.storage.out = true;
        assert_eq!(ui.upload_piece(b"more"), Err(Refusal::Card));
        ui.net_done(Done::Stopped);
        ui.card_gone();
        let mut card = core::mem::take(&mut ui.storage);
        card.out = false;
        assert!(card.files.contains_key(PART));
        assert!(ui.card_came(card, super::super::Came::Same));
        assert!(!ui.storage.files.contains_key(PART));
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
        let clean = |ui: &Ui| assert!(!ui.storage.files.keys().any(|p| p == PART || p.starts_with("/Books")) && !ui.holds_draws());
        ui.upload_begin("a.epub", 9).unwrap();
        ui.upload_piece(b"half").unwrap();
        assert!(ui.holds_draws());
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
            ("Con.txt", Some("_Con.txt")),
            ("lpt1.old.epub", Some("_lpt1.old.epub")),
            ("Contact.epub", Some("Contact.epub")),
            ("com10.epub", Some("com10.epub")),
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

    /// Each update is drawn with the radio on, so there are few.
    #[test]
    fn the_screen_waits_until_its_quiet() {
        let mut ui = running(MemStorage::default());
        ui.tick(10_000);
        ui.visited();
        for i in 0..20 {
            ui.tick(10_100 + i * 200);
            send(&mut ui, &format!("{i}.epub"), b"book").unwrap();
            assert_eq!(rendered(&mut ui), None, "{i}");
        }
        ui.upload_begin("large.epub", 9).unwrap();
        ui.tick(60_000);
        assert_eq!((rendered(&mut ui), ui.holds_draws()), (None, true));
        ui.upload_piece(b"all of it").unwrap();
        ui.upload_end().unwrap();
        assert_eq!((rendered(&mut ui), ui.deadline()), (None, Some(60_000 + QUIET_MS)));
        ui.tick(60_000 + QUIET_MS);
        assert_eq!((rendered(&mut ui), ui.net.transfer.count(), ui.deadline()), (Some(Refresh::Partial), 21, None));
        // A second visit is no news.
        ui.visited();
        ui.tick(100_000);
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn the_low_battery_dialog_closes() {
        let low = |ui: &mut Ui| ui.set_battery(Some(Battery { percent: 5, charging: false }));
        let shown = |ui: &Ui| matches!(ui.overlay(), Some(Overlay::LowBattery(_)));
        for close in [Event::Key(Key::Next), Event::Key(Key::Home)] {
            let mut ui = running(MemStorage::default());
            low(&mut ui);
            rendered(&mut ui);
            assert!(shown(&ui));
            ui.handle(close);
            assert!(!shown(&ui) && !ui.net_stopping(), "{close:?}");
            assert!(rendered(&mut ui).is_some());
        }
        // Its OK, also while a file comes: that's drawn at once.
        let mut ui = running(MemStorage::default());
        low(&mut ui);
        rendered(&mut ui);
        ui.upload_begin("a.epub", 9).unwrap();
        let ok = (380..1216).step_by(4).map(|y| Point::new(342, y)).find(|&p| {
            let mut frame = Frame::hit_test(p);
            screens::overlay::build(&mut frame, Overlay::LowBattery(5), Light::default());
            frame.hit() == Some(Action::CloseOverlay)
        });
        ui.handle(Event::Tap(ok.expect("an OK button")));
        assert!(!shown(&ui) && !ui.net_stopping() && !ui.holds_draws());
        assert!(rendered(&mut ui).is_some() && ui.holds_draws());
        // Not drawn yet: inputs go to what the user sees.
        let mut ui = running(MemStorage::default());
        ui.upload_begin("a.epub", 9).unwrap();
        low(&mut ui);
        ui.handle(Event::Key(Key::Home));
        assert!(shown(&ui) && ui.net_stopping());
        // Nor if something else was up at the last draw.
        let mut ui = running(MemStorage::default());
        ui.set_battery(Some(Battery { percent: 50, charging: false }));
        ui.set_battery(Some(Battery { percent: 50, charging: true }));
        rendered(&mut ui);
        assert!(matches!(ui.overlay(), Some(Overlay::Charging(_))));
        ui.upload_begin("a.epub", 9).unwrap();
        ui.tick(600_000);
        low(&mut ui);
        ui.handle(Event::Key(Key::Home));
        assert!(shown(&ui) && ui.net_stopping());
        // Holding POWER sleeps, as over any dialog.
        let mut ui = running(MemStorage::default());
        low(&mut ui);
        rendered(&mut ui);
        ui.handle(Event::KeyHold(Key::Power));
        assert!(ui.wants_sleep() && ui.net_stopping());
    }

    #[test]
    fn what_a_power_cut_left_goes_and_the_library_lists_once() {
        let mut ui = Ui::new(MemStorage::with(&[(PART, b"half a book")]));
        ui.drop_old_part();
        assert!(!ui.storage.files.contains_key(PART));
        ui = running(ui.storage);
        send(&mut ui, "a.epub", b"book").unwrap();
        ui.net_done(Done::Stopped);
        assert!(ui.library.is_none());
        ui.act(Action::Open(Screen::Library { page: 0 }));
        rendered(&mut ui);
        assert!(ui.library.is_some());
        // Another job brings no books.
        ui.transfer_over();
        assert!(ui.library.is_some());
    }

    #[test]
    fn keys_stop_it_and_it_never_sleeps_meanwhile() {
        let mut ui = running(MemStorage::default());
        ui.tick(3 * 3_600_000);
        assert!(!ui.wants_sleep());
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
