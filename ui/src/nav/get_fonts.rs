//! Getting fonts: the families Kinda can download (`kinda_net::fonts`), which
//! of them the card has, and where a download puts its files. They arrive the
//! way uploads do (`transfer`): written aside first, and named only once
//! they're whole and checked.

use alloc::{format, string::String};

use super::{
    Refresh, Screen, Ui,
    net::{Ask, Failed, Page},
};
use crate::{
    fonts::{self, FONT_DIR, Family},
    net::{Failure, Job, net_fonts::{OFFERS, Offer}, utc_of},
    storage::{Storage, StorageError},
};

/// Whether `family` is one of Kinda's downloads that has no Vietnamese
/// letters. It goes by the name: a file of the user's with the same name
/// counts as it, and other fonts on the card aren't looked at.
pub fn lacks_vietnamese(family: &str) -> bool {
    OFFERS.iter().any(|offer| offer.name == family && !offer.vietnamese)
}

/// Families a page (150 px rows).
pub const GET_ROWS: usize = 5;
/// The styles of a whole family.
const STYLES: usize = 4;

/// Whether `families` has all of `offer`.
pub fn is_installed(offer: &Offer, families: &[Family]) -> bool {
    families.iter().any(|f| f.name == offer.name && f.styles() == STYLES)
}

/// How many pages a tab has. Without a network there's nothing to get.
fn pages(get: bool, online: bool, families: &[Family]) -> u8 {
    let rows = match (get, online) {
        (false, _) => families.len(),
        (true, true) => OFFERS.len(),
        (true, false) => 0,
    };
    // Saturates: nobody has 1,000 font families.
    u8::try_from(rows.div_ceil(GET_ROWS).max(1)).unwrap_or(u8::MAX)
}

/// The folder for `offer`'s files: "/.kinda/fonts/NotoSerif".
fn folder(offer: &Offer) -> String {
    format!("{FONT_DIR}/{}", offer.name.replace(' ', ""))
}

impl<S: Storage> Ui<S> {
    /// Lists the card's fonts, before a screen shows them.
    pub(super) fn list_fonts(&mut self) {
        self.families = fonts::families(&mut self.storage);
    }

    /// Shows page `page` of the installed fonts, or of those to get.
    pub(super) fn show_fonts(&mut self, get: bool, page: u8) {
        let page = page.min(pages(get, !self.net.networks().is_empty(), &self.families) - 1);
        if self.screen() != Screen::Net(Page::Fonts { get, page }) {
            self.replace_net(Page::Fonts { get, page });
            self.mark(Refresh::Screen);
        }
    }

    pub(super) fn get_font(&mut self, at: u8) {
        // Afresh: a card that gave an error once lists nothing, and everything
        // would be downloaded again.
        self.list_fonts();
        if OFFERS.get(usize::from(at)).is_none_or(|offer| is_installed(offer, &self.families)) {
            self.mark(Refresh::Screen);
            return;
        }
        self.net.font_failed = None;
        self.net.transfer = super::transfer::Transfer::default();
        self.start_net(Ask::Font(at));
    }

    /// The job for family `at`: the files the card doesn't have.
    pub(super) fn font_job(&mut self, at: u8) -> Result<Job, Failed> {
        let networks = self.net.networks().to_vec();
        if networks.is_empty() {
            return Err(Failed::NoNetwork);
        }
        let Some(offer) = OFFERS.get(usize::from(at)) else { return Err(Failed::Job(Failure::Radio)) };
        let folder = folder(offer);
        let mut missing = [false; STYLES];
        for (missing, file) in missing.iter_mut().zip(&offer.files) {
            *missing = !self.has_file(&folder, file.name(), file.size.into());
        }
        if missing == [false; STYLES] {
            // All there, and still Kinda can't read them: once more.
            missing = [true; STYLES];
        }
        let utc = self.now().and_then(|now| utc_of(now.0, self.net.zone_min()));
        Ok(Job::Fonts { networks, offer: at, missing, utc })
    }

    /// Where the file called `name` goes, if a font job runs.
    pub(super) fn font_place(&mut self, name: &str) -> Option<Result<String, StorageError>> {
        let Some(Ask::Font(at)) = self.net.last_ask() else { return None };
        let folder = folder(OFFERS.get(usize::from(*at))?);
        Some(self.free_path(&folder, name))
    }

    /// The family being downloaded, for the screen that says so.
    pub(super) fn is_getting_font(&self) -> bool {
        matches!(self.net.last_ask(), Some(Ask::Font(_)))
    }

    /// The battery is nearly empty: the device goes off as soon as what it has
    /// to save is saved. Nothing that can wait holds that up.
    pub fn battery_critical(&mut self) {
        self.net.in_a_hurry = true;
    }

    /// A font job is over: `why` it failed, if it did. What came before that
    /// stays, and another try gets the rest.
    pub(super) fn font_done(&mut self, why: Option<Failure>) {
        if let Some(&Ask::Font(at)) = self.net.last_ask() {
            self.net.font_failed = why.map(|why| (at, why));
        }
        self.net.forget_ask();
        // Not on the way to sleep: it reads from every font file. The next
        // opening lists them.
        if !self.sleep_wanted && !self.net.in_a_hurry {
            self.list_fonts();
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::{
        super::{
            Action,
            net::{Do, Task, tests::press},
            tests::*,
        },
        *,
    };
    use crate::{
        Event, Key,
        input::Swipe,
        net::{Access, Change, Done, Ssid},
        statusbar::Battery,
        storage::MemStorage,
    };

    type Ui = super::super::Ui<MemStorage>;

    fn opened(joined: bool) -> Ui {
        let mut ui = Ui::new(MemStorage::default());
        if joined {
            ui.change_net(Change::Joined(Access { ssid: Ssid::new(b"home").unwrap(), password: None }));
        }
        ui.act(Action::Open(Screen::Settings));
        press(&mut ui, Action::Open(Screen::Net(Page::Fonts { get: false, page: 0 })));
        press(&mut ui, Action::Net(Do::FontTab(true)));
        rendered(&mut ui);
        ui
    }

    fn missing(ui: &mut Ui) -> [bool; 4] {
        rendered(ui);
        let Some(Job::Fonts { networks, offer: 0, missing, .. }) = ui.take_net_job() else { panic!("a font job") };
        assert_eq!(networks.len(), 1);
        missing
    }

    /// A file of the first family arrives: Literata's data under its name.
    fn arrives(ui: &mut Ui, file: usize, data: &[u8]) {
        ui.upload_begin(OFFERS[0].files[file].name(), data.len() as u64).unwrap();
        assert!(ui.holds_draws());
        ui.upload_piece(data).unwrap();
        ui.upload_end().unwrap();
    }

    #[test]
    fn a_family_lands_in_its_folder_and_another_try_gets_the_rest() {
        let mut ui = opened(true);
        press(&mut ui, Action::Net(Do::GetFont(0)));
        assert_eq!(missing(&mut ui), [true; 4]);
        // As long as it should be: that's how a file is known to be there.
        arrives(&mut ui, 0, &alloc::vec![0; OFFERS[0].files[0].size as usize]);
        // No panel update while the radio is on, however long it takes.
        ui.tick(60_000);
        assert!(ui.holds_draws());
        ui.upload_begin(OFFERS[0].files[1].name(), 9).unwrap();
        ui.upload_piece(b"half").unwrap();
        ui.net_done(Done::Failed(Failure::TimedOut));
        assert_eq!((ui.screen(), ui.net.font_failed), (Screen::Net(Page::Fonts { get: true, page: 0 }), Some((0, Failure::TimedOut))));
        let files: Vec<&str> = ui.storage.files.keys().map(String::as_str).filter(|p| !p.ends_with(".json")).collect();
        assert_eq!(files, [format!("{FONT_DIR}/AtkinsonHyperlegible/AtkinsonHyperlegible-Regular.ttf")]);
        press(&mut ui, Action::Net(Do::GetFont(0)));
        assert_eq!((missing(&mut ui), ui.net.font_failed), ([false, true, true, true], None));
        ui.net_done(Done::Stopped);
        assert_eq!((ui.screen(), ui.net.font_failed), (Screen::Net(Page::Fonts { get: true, page: 0 }), None));
    }

    /// A card that gave an error lists no fonts: what's there isn't got again.
    #[test]
    fn the_fonts_are_listed_afresh_before_any_is_got() {
        let mut ui = opened(true);
        let inter: &[u8] = include_bytes!("../../fonts/Inter-Regular.ttf");
        ui.storage.files.insert(format!("{FONT_DIR}/Inter.ttf"), inter.to_vec());
        ui.families.clear();
        press(&mut ui, Action::Net(Do::GetFont(0)));
        assert!(ui.families.iter().any(|f| f.name == "Inter"));
    }

    #[test]
    fn the_way_to_sleep_lists_no_fonts() {
        for critical in [false, true] {
            let mut ui = opened(true);
            press(&mut ui, Action::Net(Do::GetFont(0)));
            missing(&mut ui);
            ui.families.clear();
            if critical { ui.battery_critical() } else { ui.handle(Event::KeyHold(Key::Power)) }
            ui.net_done(Done::Stopped);
            assert!(ui.families.is_empty(), "{critical}");
        }
    }

    /// One update while it runs: the strip's icon, once it's connected. The
    /// screen shows nothing else of it, so all else can wait.
    #[test]
    fn only_the_icon_is_drawn_while_a_font_downloads() {
        let mut ui = opened(true);
        press(&mut ui, Action::Net(Do::GetFont(0)));
        assert!(!ui.holds_draws(), "the screen that says so comes first");
        missing(&mut ui);
        let battery = |ui: &mut Ui, percent, charging| ui.set_battery(Some(Battery { percent, charging }));
        battery(&mut ui, 5, false);
        assert!(ui.holds_draws() && !ui.net_connected(), "joining");
        ui.connected();
        assert!(ui.net_connected() && !ui.holds_draws(), "the icon comes");
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert!(ui.net_connected() && ui.holds_draws(), "and stays");
        assert_eq!(ui.screen(), Screen::Net(Page::Busy(Task::Font(0))));
        arrives(&mut ui, 0, b"a font");
        battery(&mut ui, 5, true);
        ui.handle(Event::Swipe(Swipe::Left));
        assert!(ui.holds_draws(), "between two files");
        ui.handle(Event::Key(Key::Home));
        assert!(ui.net_stopping() && ui.holds_draws());
        ui.net_done(Done::Stopped);
        assert!(!ui.net_connected() && !ui.holds_draws() && rendered(&mut ui).is_some());
    }

    #[test]
    fn a_retry_finds_what_came_under_another_name() {
        let mut ui = opened(true);
        let file = |name: &str| format!("{FONT_DIR}/AtkinsonHyperlegible/{name}");
        ui.storage.files.insert(file("AtkinsonHyperlegible-Regular.ttf"), b"another version".to_vec());
        ui.storage.files.insert(file("AtkinsonHyperlegible-Regular (2).ttf"), alloc::vec![0; OFFERS[0].files[0].size as usize]);
        press(&mut ui, Action::Net(Do::GetFont(0)));
        assert_eq!(missing(&mut ui), [false, true, true, true]);
    }

    #[test]
    fn nothing_of_the_users_is_replaced() {
        let mut ui = opened(true);
        let path = format!("{FONT_DIR}/AtkinsonHyperlegible/AtkinsonHyperlegible-Regular.ttf");
        ui.storage.files.insert(path.clone(), b"mine".to_vec());
        press(&mut ui, Action::Net(Do::GetFont(0)));
        assert_eq!(missing(&mut ui), [true; 4]);
        arrives(&mut ui, 0, b"theirs");
        assert_eq!(ui.storage.files[&path], b"mine");
        // Fonts are no books: the library needn't look.
        let listed = ui.library.is_some();
        ui.net_done(Done::Fonts);
        assert_eq!(ui.library.is_some(), listed);
    }

    #[test]
    fn without_a_network_there_is_no_list() {
        let mut ui = opened(false);
        assert!((0..1216).step_by(20).all(|y| !matches!(ui.action_at(embedded_graphics::prelude::Point::new(620, y)), Some(Action::Net(Do::GetFont(_))))));
        // Nor pages of it.
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Net(Page::Fonts { get: true, page: 0 }));
        press(&mut ui, Action::Open(Screen::Net(Page::Wifi { page: 0 })));
    }

    #[test]
    fn the_tabs_have_pages() {
        let mut ui = opened(true);
        press(&mut ui, Action::NextPage);
        assert_eq!(ui.screen(), Screen::Net(Page::Fonts { get: true, page: 1 }));
        press(&mut ui, Action::Net(Do::FontTab(false)));
        assert_eq!(ui.screen(), Screen::Net(Page::Fonts { get: false, page: 0 }));
        press(&mut ui, Action::Back);
        assert_eq!(ui.screen(), Screen::Settings);
    }

    #[test]
    fn a_family_counts_as_installed_by_its_name_and_styles() {
        let mut family = Family::builtin();
        assert!(!is_installed(&OFFERS[0], core::slice::from_ref(&family)));
        family.name = OFFERS[0].name.into();
        assert!(is_installed(&OFFERS[0], core::slice::from_ref(&family)));
        family.faces[3] = None;
        assert!(!is_installed(&OFFERS[0], &[family]));
    }
}
