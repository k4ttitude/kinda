//! The network in the UI. Every use of the radio is a job: the user starts
//! it, a screen says so, the firmware takes it (`take_net_job`) once that
//! screen is drawn, and nothing draws until it's done (`net_done`). So the
//! radio doesn't run during a panel update, whose timing is tight. Only file
//! transfer draws while it runs (see `transfer`), as seldom as it can.

use alloc::{boxed::Box, string::String, vec::Vec};

use super::{
    Action, Event, Refresh, Screen, Ui,
    sync::{Field, Sync},
    transfer::Transfer, Overlay,
};
use crate::{
    Key as Button,
    net::{self, Access, Account, Change, DeviceKey, Done, Failure, Job, Lock, Network, Online, Place, Secret, Settings, Ssid, sntp},
    stats::Timestamp,
    storage::Storage,
    strings as s,
};

/// The network screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The networks saved and found (`15-wifi.html`).
    Wifi { page: u8 },
    /// The saved network at this index (`15-wifi-network.html`).
    Saved(u8),
    /// Type the password of the network being joined
    /// (`15-wifi-password.html`).
    Password,
    /// A job runs.
    Busy(Task),
    /// A network was joined, and works.
    Online,
    /// A job failed: why, and another try.
    Failed,
    /// Reading sync: signing in, or "Sync now".
    Sync,
    /// Type one of the sign-in's fields.
    Type(Field),
    /// Another device has another place: pick one.
    Choose,
    /// A sync went well.
    Agreed,
    /// File transfer, running: the address for a browser
    /// (`17-transfer.html`).
    Transfer,
    /// The installed fonts, or those to `get` (`14-fonts*.html`).
    Fonts { get: bool, page: u8 },
}

/// A running job, for its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Look,
    Join,
    /// Updating the clock.
    Time,
    SignIn,
    Register,
    Sync,
    Serve,
    /// Getting this family.
    Font(u8),
}

/// What a tap on a network screen does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Look for networks.
    Look,
    /// Join the found network at this index.
    Pick(u8),
    /// Show the saved network at this index.
    OpenSaved(u8),
    Connect(u8),
    Forget(u8),
    /// Update the clock from a time server ("Date and time").
    Time,
    /// A key of the keyboard.
    Key(Key),
    /// Show or hide the password.
    Eye,
    /// Stop the job.
    Cancel,
    /// Start the failed job again.
    Again,
    /// Reading sync: type this field.
    Edit(Field),
    SignIn,
    Register,
    SignOut,
    /// Sync the open book's place.
    Sync,
    /// Go to the other device's place.
    TakeTheirs,
    /// Keep this one's, and send it.
    SendOurs,
    /// Start file transfer.
    Transfer,
    /// Show the installed fonts, or those to get.
    FontTab(bool),
    /// Get this family.
    GetFont(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Layer(Layer),
    Done,
}

/// What the keyboard's keys type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    Lower,
    /// One capital letter, then back to `Lower`.
    Upper,
    Symbols,
    More,
}

/// Why the failure screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    Job(Failure),
    /// The clock stays as it was.
    Clock(ClockError),
    Unsupported,
    /// No saved network to do it over.
    NoNetwork,
    /// Without a book open.
    NoBook,
    /// The open book is a text file.
    NotEpub,
    /// Its markup is nested beyond what `Walk` follows.
    Markup,
    /// The book couldn't be read.
    Book,
}

/// What the user asked for. The job for a sync is made from it only once its
/// screen is up, and made anew for another try.
#[derive(Clone, Debug)]
pub(super) enum Ask {
    Job(Job),
    /// Update the clock.
    Time,
    /// Sign in to `account`, or make it if it's `new`.
    Account { account: Account, new: bool },
    /// Sync the open book's place, `over` the one the user saw there and
    /// gave up.
    Sync { over: Option<Place> },
    /// Take files from a browser.
    Serve,
    /// Get this family.
    Font(u8),
}

/// Why the network's time didn't go into the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockError {
    /// The clock was never set, so the time zone isn't known.
    NotSet,
    /// The clock is too far off to tell its time zone.
    Odd,
    /// No time server answered.
    NoAnswer,
    /// The clock chip didn't take the time.
    Chip,
}

/// The most unsaved changes kept: one for each network joined or forgotten
/// while there's no card. The oldest go first.
const MAX_UNSAVED: usize = 2 * net::MAX_SAVED;

/// Rows of networks a page.
pub const WIFI_ROWS: usize = 6;

/// Where the job stands.
#[derive(Debug, Default)]
enum Work {
    #[default]
    None,
    /// For the firmware to take.
    Wanted(Box<Ask>),
    Running,
    /// Running, and the user wants it stopped.
    Stopping,
}

/// What the network screens show and the jobs need.
#[derive(Debug, Default)]
pub struct Net {
    /// Seals the private settings. `None`: the chip can't give one.
    key: Option<DeviceKey>,
    settings: Settings,
    /// `settings` came from the card (or it has none): saving can't put
    /// empty ones over what a failed read missed.
    loaded: bool,
    /// Changes the card doesn't have yet, oldest first.
    unsaved: Vec<Change>,
    /// The networks found by the last look around.
    found: Option<Vec<Network>>,
    /// The network being joined, with the password once it's typed.
    joining: Option<Access>,
    typed: Secret,
    typed_shown: bool,
    layer: Layer,
    message: Option<&'static str>,
    work: Work,
    /// The running job is on a network.
    pub(super) connected: bool,
    /// What was started last, for another try.
    last: Option<Ask>,
    /// Tells this device from others on a sync server.
    device_id: String,
    pub(super) sync: Sync,
    pub(super) transfer: Transfer,
    /// The family that didn't come the last time, and why.
    pub(super) font_failed: Option<(u8, Failure)>,
    /// See `Ui::battery_critical`.
    pub(super) in_a_hurry: bool,
    online: Option<Online>,
    failed: Option<Failed>,
    /// The time on its way to the clock chip is the network's.
    sets_clock: bool,
}

impl Net {
    pub fn networks(&self) -> &[Access] {
        &self.settings.private.networks
    }

    pub fn found(&self) -> Option<&[Network]> {
        self.found.as_deref()
    }

    /// The networks found that aren't saved, with their index in `found`.
    pub fn nearby(&self) -> Vec<(u8, &Network)> {
        let saved = |n: &Network| self.networks().iter().any(|a| a.ssid == n.ssid);
        (0u8..).zip(self.found.iter().flatten()).filter(|(_, n)| !saved(n)).collect()
    }

    pub fn wifi_pages(&self) -> u8 {
        let rows = self.networks().len() + self.nearby().len();
        // Fits: at most 38 networks.
        rows.div_ceil(WIFI_ROWS).clamp(1, usize::from(u8::MAX)) as u8
    }

    /// Whether a password can be kept on the card.
    pub fn can_seal(&self) -> bool {
        self.key.is_some()
    }

    /// Whether the card has `ssid`'s password. Else it's only in memory.
    pub fn is_saved(&self, ssid: &Ssid) -> bool {
        self.can_seal() && !self.unsaved.iter().any(|c| matches!(c, Change::Joined(access) if access.ssid == *ssid))
    }

    /// The sync account, if signed in.
    pub fn account(&self) -> Option<&Account> {
        self.settings.private.account.as_ref()
    }

    pub fn sync(&self) -> &Sync {
        &self.sync
    }

    /// Whether the firmware has a job in hand.
    pub(super) fn job_runs(&self) -> bool {
        matches!(self.work, Work::Running | Work::Stopping)
    }

    pub fn font_failed(&self) -> Option<(u8, Failure)> {
        self.font_failed
    }

    pub fn transfer(&self) -> &Transfer {
        &self.transfer
    }

    pub(super) fn device_id(&self) -> &str {
        &self.device_id
    }

    pub(super) fn zone_min(&self) -> Option<i16> {
        self.settings.zone_min
    }

    pub(super) fn last_ask(&self) -> Option<&Ask> {
        self.last.as_ref()
    }

    pub(super) fn forget_ask(&mut self) {
        self.last = None;
    }

    /// Starts typing from `text`.
    pub(super) fn type_over(&mut self, text: &str) {
        self.clear_typed();
        self.typed = Secret::from(text);
    }

    pub fn joining_name(&self) -> String {
        self.joining.as_ref().map(|a| a.ssid.name()).unwrap_or_default()
    }

    pub fn typed(&self) -> &str {
        self.typed.reveal()
    }

    pub fn typed_shown(&self) -> bool {
        self.typed_shown
    }

    pub fn layer(&self) -> Layer {
        self.layer
    }

    /// What's wrong with what was typed.
    pub fn message(&self) -> Option<&'static str> {
        self.message
    }

    pub fn online(&self) -> Option<Online> {
        self.online
    }

    pub fn failed(&self) -> Option<Failed> {
        self.failed
    }

    /// Whether a job waits or runs.
    pub fn radio_on(&self) -> bool {
        !matches!(self.work, Work::None)
    }

    /// For the `Ui` after a card change: the device's key, and what was
    /// changed and has no card yet. The rest belongs to the old card.
    pub(super) fn for_new_card(&mut self) -> Self {
        Self { key: self.key.take(), device_id: core::mem::take(&mut self.device_id), unsaved: core::mem::take(&mut self.unsaved), ..Self::default() }
    }

    /// The card coming in isn't the one these changes were for.
    pub(super) fn forget_unsaved(&mut self) {
        self.unsaved.clear();
    }

    /// Makes `change`, for now in memory only.
    fn change(&mut self, change: Change) {
        self.settings.apply(&change);
        self.unsaved.retain(|older| !change.replaces(older));
        if self.unsaved.len() == MAX_UNSAVED {
            self.unsaved.remove(0);
        }
        self.unsaved.push(change);
    }

    /// Typed text goes as soon as it isn't needed.
    fn clear_typed(&mut self) {
        self.typed = Secret::default();
        (self.typed_shown, self.layer, self.message) = (false, Layer::default(), None);
    }
}

impl<S: Storage> Ui<S> {
    /// What this device seals passwords with on the card. Call it once after
    /// `new`. Without it they're only kept in memory.
    pub fn set_device_key(&mut self, key: Option<DeviceKey>) {
        self.net.key = key;
        self.net.loaded = false;
    }

    /// What this device is called on a sync server, beside its name. Call it
    /// once after `new`.
    /// From `DeviceKey::device_id`, or `kosync::device_id` for a chip without
    /// a key.
    pub fn set_device_id(&mut self, id: String) {
        self.net.device_id = id;
    }

    /// The job the user started, once. The firmware does it with the radio,
    /// then calls `net_done`, and meanwhile draws only what `holds_draws` lets
    /// through. Call it after drawing, so the screen that says what runs is up.
    #[must_use]
    pub fn take_net_job(&mut self) -> Option<Job> {
        if self.dirty.is_some() || !matches!(self.net.work, Work::Wanted(_)) {
            return None;
        }
        let Work::Wanted(ask) = core::mem::replace(&mut self.net.work, Work::Running) else { return None };
        match self.sync_job(&ask) {
            Ok(job) => Some(job),
            Err(why) => {
                self.net_done(Done::Stopped);
                self.net_failed(why);
                None
            }
        }
    }

    /// Whether Kinda is on a network, for the strip's icon.
    pub(super) fn net_connected(&self) -> bool {
        self.net.connected && self.net.job_runs()
    }

    /// The job that runs is on a network now: its screen gets the icon, in the
    /// one update while it runs. File transfer calls `serving` instead.
    pub fn connected(&mut self) {
        self.net.connected = true;
        self.mark(Refresh::Partial);
        self.answer_now();
    }

    /// Whether a job waits for `take_net_job`. Before that, drop the touches
    /// that aimed at the screen it was started from (`Seen::drops`).
    #[must_use]
    pub fn net_waits(&self) -> bool {
        matches!(self.net.work, Work::Wanted(_))
    }

    /// Whether the running job should stop: the user tapped Cancel, or Kinda
    /// goes to sleep. `net_done` then takes `Done::Stopped`.
    pub fn net_stopping(&self) -> bool {
        matches!(self.net.work, Work::Stopping) || self.sleep_wanted
    }

    /// Whether what's typed now is secret: the log then mustn't say where
    /// the taps go.
    pub fn types_secret(&self) -> bool {
        matches!(self.screen(), Screen::Net(Page::Password | Page::Type(_)))
    }

    /// Whether a job waits or runs: then only Cancel and sleep do something.
    pub(super) fn net_busy(&self) -> bool {
        self.net.radio_on()
    }

    /// What came of the job. Call it once the radio is off.
    pub fn net_done(&mut self, done: Done) {
        self.net.work = Work::None;
        self.net.connected = false;
        // The sleep time counts from here: the user has yet to read it.
        self.input_ms = self.clock_ms;
        if matches!(self.screen(), Screen::Net(Page::Busy(_) | Page::Transfer)) {
            self.stack.pop();
        }
        self.mark(Refresh::Screen);
        self.transfer_over();
        if self.is_getting_font() {
            self.font_done(if let Done::Failed(why) = done { Some(why) } else { None });
            return;
        }
        match done {
            // Fonts are done above.
            Done::Stopped | Done::Fonts => {}
            Done::Found(mut networks) => {
                sort_found(&mut networks);
                self.net.found = Some(networks);
                self.replace_net(Page::Wifi { page: 0 });
            }
            Done::Joined(online) => self.joined(online),
            Done::Time(utc) => {
                if let Err(why) = utc.ok_or(ClockError::NoAnswer).and_then(|utc| self.take_network_time(utc)) {
                    self.net_failed(Failed::Clock(why));
                }
            }
            Done::Synced { synced, utc } => self.synced(synced, utc),
            Done::Failed(Failure::Password) if matches!(self.net.last, Some(Ask::Job(Job::Join(_)))) => {
                // Type it again, also where a saved one is out of date.
                self.net.clear_typed();
                self.net.message = Some(s::WRONG_PASSWORD);
                if self.screen() != Screen::Net(Page::Password) {
                    self.push(Screen::Net(Page::Password));
                }
            }
            Done::Failed(why) => self.net_failed(Failed::Job(why)),
        }
    }

    /// An event while a job waits or runs.
    pub(super) fn handle_net_busy(&mut self, event: Event) {
        // It may have come up with the address or the icon. Not
        // drawn yet, it doesn't count: the user sees what's under it.
        if let (Some(Overlay::LowBattery(_)), Some(Overlay::LowBattery(_))) = (self.overlay_drawn, self.overlay) {
            self.handle_event(event);
            return self.answer_now();
        }
        match event {
            Event::Tap(point) => {
                if let Some(Action::Net(Do::Cancel)) = self.action_at(point) {
                    self.stop_net();
                }
            }
            Event::Key(Button::Home) => self.stop_net(),
            Event::KeyHold(Button::Power) => {
                self.sleep_wanted = true;
                self.stop_net();
            }
            Event::Key(_) | Event::KeyHold(_) | Event::LongPress(_) | Event::LongPressEnd | Event::Swipe(_) | Event::PullDown | Event::PullUp => {}
        }
    }

    fn stop_net(&mut self) {
        match self.net.work {
            // Not taken yet: nothing to wait for.
            Work::Wanted(_) => self.net_done(Done::Stopped),
            Work::Running => self.net.work = Work::Stopping,
            Work::None | Work::Stopping => {}
        }
    }

    /// Opening a network screen: reads the settings the first time. A failed
    /// read tries again at the next opening.
    pub(super) fn open_net(&mut self) {
        self.load_net();
        if self.types_secret() || self.screen() == Screen::Net(Page::Sync) {
            self.net.clear_typed();
        }
    }

    pub(super) fn load_net(&mut self) {
        if self.net.loaded || self.card_lent {
            return;
        }
        if let Ok(mut settings) = Settings::load(&mut self.storage, self.net.key.as_ref()) {
            for change in &self.net.unsaved {
                settings.apply(change);
            }
            self.net.settings = settings;
            self.net.loaded = true;
        }
    }

    /// The card was out, and a PC may have changed it: the next use reads
    /// the settings again.
    pub(super) fn reread_net(&mut self) {
        self.net.loaded = false;
    }

    /// Makes `change`, in memory and on the card.
    pub(super) fn change_net(&mut self, change: Change) {
        self.load_net();
        self.net.change(change);
        self.save_net();
    }

    /// Writes what the card doesn't have yet. What can't be written waits for
    /// the next change, or for `flush`.
    pub(super) fn save_net(&mut self) {
        if self.net.unsaved.is_empty() {
            return;
        }
        self.load_net();
        if self.net.loaded && !self.card_lent && self.net.settings.save(&mut self.storage, self.net.key.as_ref()).is_ok() {
            self.net.unsaved.clear();
        }
    }

    pub(super) fn act_net(&mut self, action: Do) {
        match action {
            Do::Look => self.start_net(Ask::Job(Job::Look)),
            Do::Pick(i) => self.pick_network(i),
            Do::OpenSaved(i) => self.open(Screen::Net(Page::Saved(i))),
            Do::Connect(i) => {
                if let Some(access) = self.net.networks().get(usize::from(i)).cloned() {
                    self.net.joining = Some(access.clone());
                    self.start_net(Ask::Job(Job::Join(access)));
                }
            }
            Do::Forget(i) => {
                if let Some(ssid) = self.net.networks().get(usize::from(i)).map(|a| a.ssid.clone()) {
                    self.change_net(Change::Forgot(ssid));
                }
                self.act(Action::Back);
                // It may have been the last one on its page.
                if let Screen::Net(Page::Wifi { page }) = self.screen() {
                    self.replace_net(Page::Wifi { page: page.min(self.net.wifi_pages() - 1) });
                }
            }
            Do::Time => {
                // From Display: no network screen read them yet.
                self.load_net();
                self.start_net(Ask::Time);
            }
            Do::Key(key) => self.type_key(key),
            Do::Eye => {
                self.net.typed_shown = !self.net.typed_shown;
                self.mark(Refresh::Partial);
            }
            // Only `handle_net_busy` has something to stop.
            Do::Cancel => {}
            Do::Again => {
                if let Some(ask) = self.net.last.clone() {
                    self.act(Action::Back);
                    match ask {
                        // From the start: nobody opened the new address yet.
                        Ask::Serve => self.start_transfer(),
                        Ask::Job(_) | Ask::Time | Ask::Account { .. } | Ask::Sync { .. } | Ask::Font(_) => self.start_net(ask),
                    }
                }
            }
            Do::Edit(_) | Do::SignIn | Do::Register | Do::SignOut | Do::Sync | Do::TakeTheirs | Do::SendOurs => self.act_sync(action),
            Do::Transfer => self.start_transfer(),
            Do::FontTab(get) => self.show_fonts(get, 0),
            Do::GetFont(at) => self.get_font(at),
        }
    }

    fn pick_network(&mut self, i: u8) {
        let Some(Network { ssid, lock, .. }) = self.net.found.as_ref().and_then(|f| f.get(usize::from(i))).cloned() else { return };
        match lock {
            Lock::Unsupported => self.net_failed(Failed::Unsupported),
            Lock::Open => {
                let access = Access { ssid, password: None };
                self.net.joining = Some(access.clone());
                self.start_net(Ask::Job(Job::Join(access)));
            }
            Lock::Password => {
                self.net.joining = Some(Access { ssid, password: None });
                self.open(Screen::Net(Page::Password));
            }
        }
    }

    fn type_key(&mut self, key: Key) {
        match key {
            Key::Char(c) => {
                let max = self.field_typed().map_or(*net::PASSWORD_CHARS.end(), Field::max_chars);
                if self.net.typed.reveal().chars().count() < max {
                    self.net.typed.push(c);
                }
                if self.net.layer == Layer::Upper {
                    self.net.layer = Layer::Lower;
                }
            }
            Key::Backspace => self.net.typed.pop(),
            Key::Layer(layer) => self.net.layer = layer,
            Key::Done => {
                return match self.field_typed() {
                    Some(field) => self.take_field(field),
                    None => self.submit_typed(),
                };
            }
        }
        self.net.message = None;
        self.mark(Refresh::Partial);
    }

    /// The field of the sync sign-in being typed, if it's that and not a
    /// Wi-Fi password.
    fn field_typed(&self) -> Option<Field> {
        if let Screen::Net(Page::Type(field)) = self.screen() { Some(field) } else { None }
    }

    fn submit_typed(&mut self) {
        if !net::PASSWORD_CHARS.contains(&self.net.typed.reveal().chars().count()) {
            return self.net_message(s::PASSWORD_LENGTH);
        }
        let Some(Access { ssid, .. }) = self.net.joining.take() else { return };
        let access = Access { ssid, password: Some(self.net.typed.clone()) };
        self.net.joining = Some(access.clone());
        self.start_net(Ask::Job(Job::Join(access)));
    }

    /// Says what's wrong with what was typed.
    pub(super) fn net_message(&mut self, message: &'static str) {
        self.net.message = Some(message);
        self.mark(Refresh::Partial);
    }

    /// Shows that `ask` runs, for the firmware to take its job after that.
    pub(super) fn start_net(&mut self, ask: Ask) {
        let task = match &ask {
            Ask::Job(Job::Look) => Task::Look,
            Ask::Job(Job::Join(_)) => Task::Join,
            Ask::Time | Ask::Job(Job::Time { .. }) => Task::Time,
            Ask::Account { new: false, .. } => Task::SignIn,
            Ask::Account { new: true, .. } => Task::Register,
            Ask::Sync { .. } | Ask::Job(Job::Sync { .. }) => Task::Sync,
            Ask::Serve | Ask::Job(Job::Serve { .. }) => Task::Serve,
            Ask::Font(at) => Task::Font(*at),
            Ask::Job(Job::Fonts { offer, .. }) => Task::Font(*offer),
        };
        self.net.message = None;
        self.net.last = Some(ask.clone());
        self.net.work = Work::Wanted(Box::new(ask));
        self.push(Screen::Net(Page::Busy(task)));
        self.mark(Refresh::Screen);
    }

    fn joined(&mut self, online: Online) {
        // Only now it's known to be right, and only now it's saved.
        if let Some(access) = self.net.joining.clone() {
            self.change_net(Change::Joined(access));
            // It's the first one now, also for its page under this one.
            for screen in &mut self.stack {
                if matches!(screen, Screen::Net(Page::Saved(_))) {
                    *screen = Screen::Net(Page::Saved(0));
                }
            }
        }
        self.net.clear_typed();
        self.net.last = None;
        self.net.online = Some(online);
        // Back from there leads to the list, not to the password.
        if self.screen() == Screen::Net(Page::Password) {
            self.stack.pop();
        }
        self.push(Screen::Net(Page::Online));
    }

    fn net_failed(&mut self, failed: Failed) {
        self.net.failed = Some(failed);
        self.push(Screen::Net(Page::Failed));
        self.mark(Refresh::Screen);
    }

    /// Shows `page` in place of the network screen on top.
    pub(super) fn replace_net(&mut self, page: Page) {
        if let Some(top) = self.stack.last_mut().filter(|s| matches!(s, Screen::Net(_))) {
            *top = Screen::Net(page);
        }
    }

    /// Turns the pages of the network list.
    pub(super) fn turn_net(&mut self, page: u8, delta: i8) {
        let last = self.net.wifi_pages().saturating_sub(1);
        let to = page.saturating_add_signed(delta).min(last);
        if to != page {
            self.replace_net(Page::Wifi { page: to });
            self.mark(Refresh::Screen);
        }
    }

    // ------------------------------------------------------------ the clock

    /// Sets the clock by the network's time, as the user asked. Kinda has no time zone setting:
    /// the clock holds local time, and the user sets it by hand once. What
    /// that time is ahead of UTC is the zone, which stays until the user sets
    /// the clock by hand again (summer time, a journey).
    ///
    /// A time far behind a clock whose zone is known isn't believed: that
    /// clock was right once, and the answer may be fake.
    pub(super) fn take_network_time(&mut self, utc: u64) -> Result<(), ClockError> {
        let own = self.net.settings.zone_min.and_then(|zone| net::utc_of(self.now()?.0, Some(zone)));
        if !sntp::is_likely(utc, own) {
            return Err(ClockError::Odd);
        }
        let zone = match (self.net.settings.zone_min, self.now()) {
            (Some(zone), _) => zone,
            (None, None) => return Err(ClockError::NotSet),
            (None, Some(now)) => match net::zone_of(now.0, utc) {
                Some(zone) => zone,
                None => return Err(ClockError::Odd),
            },
        };
        let Some(local) = net::local(utc, zone) else { return Err(ClockError::Odd) };
        if self.net.settings.zone_min != Some(zone) {
            self.change_net(Change::Zone(Some(zone)));
        }
        self.net.sets_clock = true;
        self.clock_request = super::set_clock::Request::Wanted(Timestamp(local));
        Ok(())
    }

    /// The clock chip's answer to a time from the network. False if the time
    /// was the user's own.
    pub(super) fn network_time_written(&mut self, written: bool) -> bool {
        if !core::mem::take(&mut self.net.sets_clock) {
            return false;
        }
        if !written {
            self.net_failed(Failed::Clock(ClockError::Chip));
        }
        true
    }

    /// The user set the clock by hand: it may now show another time zone.
    pub(super) fn forget_zone(&mut self) {
        self.change_net(Change::Zone(None));
    }
}

/// The strongest first, each name once (a house has many boxes with one
/// name), at most `MAX_FOUND`.
fn sort_found(networks: &mut Vec<Network>) {
    networks.sort_by_key(|n| core::cmp::Reverse(n.dbm));
    let mut seen: Vec<Ssid> = Vec::new();
    networks.retain(|n| {
        let new = !seen.contains(&n.ssid);
        if new {
            seen.push(n.ssid.clone());
        }
        new
    });
    networks.truncate(net::MAX_FOUND);
}

#[cfg(test)]
pub(super) mod tests {
    use embedded_graphics::prelude::Point;

    use super::{super::tests::*, *};
    use crate::{SCREEN_SIZE, clock::DateTime, power::Battery, storage::MemStorage};

    type Ui = super::super::Ui<MemStorage>;

    const PATH: &str = "/.kinda/network.json";
    /// 2027-01-01 12:00 UTC, and the same at UTC+7 on Kinda's clock.
    const UTC: u64 = 1_798_804_800;

    fn hanoi() -> Timestamp {
        DateTime::new(2027, 1, 1, 19, 0, 0).expect("real").timestamp()
    }

    pub(in super::super) fn key() -> DeviceKey {
        DeviceKey::from_chip([7; 15].into_iter().chain([1]).collect::<Vec<u8>>().try_into().expect("16"), [1; 6]).expect("an id")
    }

    /// Taps where the screen has `action`, as the user sees it.
    pub(in super::super) fn press(ui: &mut Ui, action: Action) {
        let points = (4..SCREEN_SIZE.height as i32).step_by(20).flat_map(|y| (4..SCREEN_SIZE.width as i32).step_by(20).map(move |x| Point::new(x, y)));
        let at = points.into_iter().find(|&p| ui.action_at(p) == Some(action)).unwrap_or_else(|| panic!("{action:?} isn't on {:?}", ui.screen()));
        tap(ui, at.x, at.y);
    }

    fn type_text(ui: &mut Ui, text: &str) {
        for c in text.chars() {
            if Some(Action::Net(Do::Key(Key::Char(c)))) != probe(ui, c) {
                let layer = match c {
                    'A'..='Z' => Layer::Upper,
                    'a'..='z' => Layer::Lower,
                    _ => Layer::Symbols,
                };
                ui.act(Action::Net(Do::Key(Key::Layer(layer))));
            }
            press(ui, Action::Net(Do::Key(Key::Char(c))));
        }
    }

    /// Whether `c` has a key on the layer shown.
    fn probe(ui: &Ui, c: char) -> Option<Action> {
        let on = match ui.net.layer {
            Layer::Lower => c.is_ascii_lowercase(),
            Layer::Upper => c.is_ascii_uppercase(),
            Layer::Symbols => c.is_ascii_digit() || c == '-',
            Layer::More => false,
        };
        on.then_some(Action::Net(Do::Key(Key::Char(c))))
    }

    fn network(name: &str, dbm: i8, lock: Lock) -> Network {
        Network { ssid: Ssid::new(name.as_bytes()).expect("a name"), lock, dbm }
    }

    fn online() -> Done {
        Done::Joined(Online { address: [192, 168, 1, 23] })
    }

    /// Settings, Wi-Fi, with a card.
    fn opened(storage: MemStorage) -> Ui {
        let mut ui = Ui::new(storage);
        ui.set_device_key(Some(key()));
        ui.act(Action::Open(Screen::Settings));
        press(&mut ui, Action::Open(Screen::Net(Page::Wifi { page: 0 })));
        rendered(&mut ui);
        ui
    }

    /// Every job that joins a network shows the icon, in its one update.
    #[test]
    fn each_job_shows_the_icon_once_connected_and_holds_all_else() {
        let join = |ui: &mut Ui| {
            ui.act(Action::Open(Screen::Net(Page::Saved(0))));
            press(ui, Action::Net(Do::Connect(0)));
        };
        let clock = |ui: &mut Ui| {
            ui.act(Action::Open(Screen::DateTime));
            press(ui, Action::Net(Do::Time));
        };
        for start in [join as fn(&mut Ui), clock] {
            let mut ui = joined("home", "password1");
            start(&mut ui);
            taken(&mut ui);
            assert!(ui.holds_draws() && !ui.net_connected(), "joining");
            ui.connected();
            assert!(!ui.holds_draws() && ui.net_connected());
            assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
            assert!(ui.holds_draws() && ui.net_connected());
            ui.net_done(Done::Stopped);
            assert!(!ui.holds_draws() && !ui.net_connected());
        }
    }

    /// Looking for networks joins none: nothing is drawn. Nor does the address
    /// of an earlier file transfer let a later job draw.
    #[test]
    fn a_job_that_isnt_connected_draws_nothing() {
        let mut ui = joined("home", "password1");
        ui.act(Action::Open(Screen::Net(Page::Wifi { page: 0 })));
        press(&mut ui, Action::Net(Do::Look));
        taken(&mut ui);
        assert!(ui.holds_draws() && !ui.net_connected());
        ui.net_done(Done::Stopped);
        ui.act(Action::Open(Screen::Settings));
        press(&mut ui, Action::Net(Do::Transfer));
        taken(&mut ui);
        ui.serving("http://192.168.1.23/4821".into());
        rendered(&mut ui);
        assert!(!ui.holds_draws() && ui.net_connected());
        ui.net_done(Done::Stopped);
        ui.act(Action::Open(Screen::DateTime));
        press(&mut ui, Action::Net(Do::Time));
        taken(&mut ui);
        assert!(ui.holds_draws() && !ui.net_connected(), "the address is an old one");
    }

    /// The low battery dialog that came up with the icon can be closed.
    #[test]
    fn a_dialog_over_a_running_job_closes() {
        let mut ui = joined("home", "password1");
        ui.act(Action::Open(Screen::DateTime));
        press(&mut ui, Action::Net(Do::Time));
        taken(&mut ui);
        ui.show(Overlay::LowBattery(5), None);
        assert!(ui.holds_draws(), "not by itself");
        ui.connected();
        rendered(&mut ui);
        assert!(ui.holds_draws());
        ui.handle(Event::Key(Button::Home));
        assert!(ui.overlay().is_none() && !ui.net_stopping(), "HOME closed the dialog only");
        assert!(!ui.holds_draws() && rendered(&mut ui).is_some() && ui.holds_draws());
    }

    /// The rows where a tap in the middle of the screen does `action`.
    fn rows_of(ui: &Ui, action: Action) -> core::ops::Range<i32> {
        let middle = SCREEN_SIZE.width as i32 / 2;
        let rows: Vec<i32> = (0..SCREEN_SIZE.height as i32).filter(|&y| ui.action_at(Point::new(middle, y)) == Some(action)).collect();
        let (&top, &bottom) = (rows.first().expect("no such button"), rows.last().expect("no such button"));
        assert_eq!(rows.len() as i32, bottom - top + 1, "one button");
        top..bottom + 1
    }

    #[test]
    fn an_empty_screens_button_is_under_its_text_and_80_px_tall_to_tap() {
        let look = Action::Net(Do::Look);
        let mut ui = opened(MemStorage::default());
        let mut buttons = alloc::vec![rows_of(&ui, look)];
        press(&mut ui, look);
        rendered(&mut ui);
        buttons.push(rows_of(&ui, Action::Net(Do::Cancel)));
        assert_eq!(ui.take_net_job(), Some(Job::Look));
        ui.net_done(Done::Failed(Failure::Radio));
        rendered(&mut ui);
        buttons.push(rows_of(&ui, Action::Net(Do::Again)));
        ui.act(Action::Open(Screen::Net(Page::Fonts { get: true, page: 0 })));
        rendered(&mut ui);
        buttons.push(rows_of(&ui, Action::Open(Screen::Net(Page::Wifi { page: 0 }))));
        for rows in buttons {
            assert!((80..=100).contains(&rows.len()), "{rows:?}");
            // The screen's middle is in the text, and a foot button starts
            // at 1122.
            assert!(rows.start > SCREEN_SIZE.height as i32 / 2 && rows.end < 1000, "{rows:?}");
        }
        // As wide as its label: a foot button would take a tap out here.
        let fonts = rows_of(&ui, Action::Open(Screen::Net(Page::Wifi { page: 0 })));
        assert_eq!(ui.action_at(Point::new(100, fonts.start + 40)), None);
    }

    #[test]
    fn a_double_tap_on_a_network_joins_it() {
        let mut ui = joined("Nh\u{E0} Lan", "hoa-sen-2024");
        ui.handle(Event::Key(Button::Home));
        ui.act(Action::Open(Screen::Settings));
        ui.act(Action::Open(Screen::Net(Page::Wifi { page: 0 })));
        rendered(&mut ui);
        let nearby: Vec<Network> = (0..6).map(|n| network(&alloc::format!("open-{n}"), -50 - n, Lock::Open)).collect();
        found(&mut ui, &nearby);
        // A row that joins at once, where the next screen has Cancel.
        let cancel = {
            let mut busy = opened(MemStorage::default());
            press(&mut busy, Action::Net(Do::Look));
            rendered(&mut busy);
            rows_of(&busy, Action::Net(Do::Cancel))
        };
        let middle = SCREEN_SIZE.width as i32 / 2;
        let tap = cancel.map(|y| Point::new(middle, y)).find(|&at| matches!(ui.action_at(at), Some(Action::Net(Do::Pick(_))))).expect("no row there");
        let aimed = ui.seen();
        ui.handle(Event::Tap(tap));
        rendered(&mut ui);
        assert!(ui.net_waits());
        assert_eq!(ui.screen(), Screen::Net(Page::Busy(Task::Join)));
        assert!(aimed.drops(&ui.seen(), Event::Tap(tap)).is_some(), "it aimed at the row");
        // HOME aims at nothing, so it counts: the job is called off.
        let home = Event::Key(Button::Home);
        assert_eq!(aimed.drops(&ui.seen(), home), None);
        ui.handle(home);
        assert!(!ui.net_waits());
        assert_eq!(ui.take_net_job(), None);
    }

    /// The firmware's part: takes the job once its screen is drawn.
    fn taken(ui: &mut Ui) -> Job {
        assert_eq!(ui.take_net_job(), None, "not before the screen says so");
        rendered(ui);
        let job = ui.take_net_job().expect("a job");
        assert_eq!(ui.take_net_job(), None, "once");
        job
    }

    fn found(ui: &mut Ui, networks: &[Network]) {
        press(ui, Action::Net(Do::Look));
        assert_eq!(taken(ui), Job::Look);
        ui.net_done(Done::Found(networks.to_vec()));
        assert_eq!(rendered(ui), Some(Refresh::Screen));
        assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page: 0 }));
    }

    fn joined(name: &str, password: &str) -> Ui {
        let mut ui = opened(MemStorage::default());
        ui.set_time(Some(Timestamp(hanoi().0 + 90)));
        found(&mut ui, &[network(name, -50, Lock::Password)]);
        press(&mut ui, Action::Net(Do::Pick(0)));
        type_text(&mut ui, password);
        press(&mut ui, Action::Net(Do::Key(Key::Done)));
        let Job::Join(access) = taken(&mut ui) else { panic!("a join") };
        assert_eq!((access.ssid.name().as_str(), access.password.as_ref().map(Secret::reveal)), (name, Some(password)));
        ui.net_done(online());
        ui
    }

    #[test]
    fn nothing_starts_by_itself() {
        let mut ui = opened(MemStorage::default());
        assert_eq!(ui.take_net_job(), None);
        assert!(!ui.net.radio_on());
    }

    #[test]
    fn a_network_is_found_joined_and_kept() {
        let mut ui = joined("Nhà Lan", "hoa-sen-2024");
        assert_eq!(ui.screen(), Screen::Net(Page::Online));
        press(&mut ui, Action::Back);
        assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page: 0 }), "not the password");
        // After a restart it joins without asking.
        let card = core::mem::take(ui.storage_mut());
        assert!(!card.files[PATH].windows(7).any(|w| w == b"hoa-sen"));
        let mut ui = opened(card);
        press(&mut ui, Action::Net(Do::OpenSaved(0)));
        press(&mut ui, Action::Net(Do::Connect(0)));
        let Job::Join(access) = taken(&mut ui) else { panic!("a join") };
        assert_eq!(access.password.as_ref().map(Secret::reveal), Some("hoa-sen-2024"));
    }

    #[test]
    fn a_wrong_password_is_asked_again_and_never_kept() {
        let mut ui = opened(MemStorage::default());
        found(&mut ui, &[network("home", -50, Lock::Password)]);
        press(&mut ui, Action::Net(Do::Pick(0)));
        type_text(&mut ui, "wrong123");
        press(&mut ui, Action::Net(Do::Key(Key::Done)));
        let Job::Join(_) = taken(&mut ui) else { panic!("a join") };
        ui.net_done(Done::Failed(Failure::Password));
        assert_eq!((ui.screen(), ui.net.message(), ui.net.typed()), (Screen::Net(Page::Password), Some(s::WRONG_PASSWORD), ""));
        assert!(ui.net.networks().is_empty() && !ui.storage_mut().files.contains_key(PATH));
        // A short one isn't even tried.
        type_text(&mut ui, "short");
        press(&mut ui, Action::Net(Do::Key(Key::Done)));
        assert_eq!((ui.take_net_job(), ui.net.message()), (None, Some(s::PASSWORD_LENGTH)));
        // Leaving and coming back starts over.
        press(&mut ui, Action::Back);
        press(&mut ui, Action::Net(Do::Pick(0)));
        assert_eq!((ui.net.typed(), ui.net.message()), ("", None));
    }

    #[test]
    fn a_saved_password_that_stopped_working_is_asked_again() {
        let mut ui = joined("home", "password1");
        press(&mut ui, Action::Back);
        press(&mut ui, Action::Net(Do::OpenSaved(0)));
        press(&mut ui, Action::Net(Do::Connect(0)));
        taken(&mut ui);
        ui.net_done(Done::Failed(Failure::Password));
        assert_eq!(ui.screen(), Screen::Net(Page::Password));
        type_text(&mut ui, "password2");
        press(&mut ui, Action::Net(Do::Key(Key::Done)));
        taken(&mut ui);
        ui.net_done(online());
        assert_eq!(ui.net.networks().len(), 1);
        assert_eq!(ui.net.networks()[0].password.as_ref().map(Secret::reveal), Some("password2"));
    }

    #[test]
    fn while_a_job_runs_only_cancel_home_and_sleep_do_something() {
        let start = || {
            let mut ui = opened(MemStorage::default());
            press(&mut ui, Action::Net(Do::Look));
            taken(&mut ui);
            ui
        };
        let mut ui = start();
        for event in [Event::Key(Button::Next), Event::PullDown, Event::Tap(Point::new(40, 90)), Event::LongPress(Point::new(300, 300)), Event::KeyHold(Button::Home), Event::Key(Button::Boot)] {
            ui.handle(event);
            assert!(!ui.net_stopping() && ui.dirty.is_none(), "{event:?}");
        }
        ui.tick(3 * 3_600_000);
        assert!(!ui.wants_sleep(), "the job ends by itself");
        press(&mut ui, Action::Net(Do::Cancel));
        assert!(ui.net_stopping());
        ui.net_done(Done::Stopped);
        assert_eq!((ui.screen(), ui.net_stopping(), ui.net.radio_on()), (Screen::Net(Page::Wifi { page: 0 }), false, false));

        let mut ui = start();
        ui.handle(Event::Key(Button::Home));
        assert!(ui.net_stopping() && !ui.wants_sleep());
        let mut ui = start();
        ui.handle(Event::KeyHold(Button::Power));
        assert!(ui.net_stopping() && ui.wants_sleep());
        ui.net_done(Done::Stopped);
        assert!(ui.wants_sleep());

        // Cancelled before the firmware took it: it never runs.
        let mut ui = opened(MemStorage::default());
        press(&mut ui, Action::Net(Do::Look));
        press(&mut ui, Action::Net(Do::Cancel));
        rendered(&mut ui);
        assert_eq!((ui.take_net_job(), ui.screen()), (None, Screen::Net(Page::Wifi { page: 0 })));
    }

    #[test]
    fn a_low_battery_warning_waits_for_the_job() {
        let mut ui = opened(MemStorage::default());
        press(&mut ui, Action::Net(Do::Look));
        taken(&mut ui);
        ui.set_battery(Some(Battery { percent: 5, charging: false }));
        press(&mut ui, Action::Net(Do::Cancel));
        assert!(ui.net_stopping(), "Cancel works under it");
        ui.net_done(Done::Stopped);
        assert!(matches!(ui.overlay(), Some(super::super::Overlay::LowBattery(5))));
    }

    #[test]
    fn a_failed_job_says_why_and_tries_again() {
        let mut ui = joined("home", "password1");
        press(&mut ui, Action::Back);
        press(&mut ui, Action::Net(Do::OpenSaved(0)));
        press(&mut ui, Action::Net(Do::Connect(0)));
        let first = taken(&mut ui);
        ui.net_done(Done::Failed(Failure::OutOfReach));
        assert_eq!((ui.screen(), ui.net.failed()), (Screen::Net(Page::Failed), Some(Failed::Job(Failure::OutOfReach))));
        press(&mut ui, Action::Net(Do::Again));
        assert_eq!(taken(&mut ui), first);
        ui.net_done(Done::Failed(Failure::TimedOut));
        press(&mut ui, Action::Back);
        assert_eq!(ui.screen(), Screen::Net(Page::Saved(0)));
    }

    #[test]
    fn networks_show_once_by_strength_and_unsupported_ones_say_so() {
        let mut ui = opened(MemStorage::default());
        let many: Vec<Network> = (0..40).map(|i| network(&alloc::format!("net {i}"), -90 + i, Lock::Password)).chain([network("net 1", -30, Lock::Password), network("old", -20, Lock::Unsupported)]).collect();
        found(&mut ui, &many);
        let names: Vec<String> = ui.net.found().unwrap().iter().map(|n| n.ssid.name()).collect();
        assert_eq!((names.len(), names[0].as_str(), names[1].as_str(), names[2].as_str()), (net::MAX_FOUND, "old", "net 1", "net 39"));
        assert_eq!(names.iter().filter(|n| *n == "net 1").count(), 1);
        // The pages: 30 networks, 6 a page.
        for page in 1..5 {
            ui.handle(Event::Key(Button::Next));
            assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page }));
        }
        ui.handle(Event::Key(Button::Next));
        press(&mut ui, Action::PrevPage);
        assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page: 3 }));
        for _ in 0..3 {
            ui.handle(Event::Key(Button::Prev));
        }
        press(&mut ui, Action::Net(Do::Pick(0)));
        assert_eq!((ui.net.failed(), ui.take_net_job()), (Some(Failed::Unsupported), None));
    }

    #[test]
    fn an_open_network_joins_without_a_password() {
        let mut ui = opened(MemStorage::default());
        found(&mut ui, &[network("cafe", -50, Lock::Open)]);
        press(&mut ui, Action::Net(Do::Pick(0)));
        assert_eq!(taken(&mut ui), Job::Join(Access { ssid: Ssid::new(b"cafe").unwrap(), password: None }));
    }

    #[test]
    fn forgetting_takes_the_password_off_the_card() {
        let mut ui = joined("home", "password1");
        press(&mut ui, Action::Back);
        press(&mut ui, Action::Net(Do::OpenSaved(0)));
        press(&mut ui, Action::Net(Do::Forget(0)));
        assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page: 0 }));
        let card = core::mem::take(ui.storage_mut());
        assert!(opened(card).net.networks().is_empty());
    }

    #[test]
    fn the_network_corrects_the_clock_only_when_asked_and_learns_the_zone_from_it() {
        let mut ui = joined("home", "password1");
        assert_eq!(ui.take_clock_request(), None, "joining leaves the clock alone");
        update_clock(&mut ui, Some(UTC));
        // The clock was 90 s fast, in Hanoi.
        assert_eq!((ui.screen(), ui.take_clock_request()), (Screen::DateTime, Some(hanoi())));
        ui.clock_written(true);
        assert_eq!((ui.now(), ui.screen()), (Some(hanoi()), Screen::Display), "as after Set");
        // From then on the zone is known, however far the clock drifts.
        let card = core::mem::take(ui.storage_mut());
        let mut ui = opened(card);
        ui.set_time(None);
        assert_eq!(ui.take_network_time(UTC), Ok(()));
        assert_eq!(ui.take_clock_request(), Some(hanoi()));
        ui.clock_written(false);
        assert_eq!((ui.now(), ui.screen(), ui.net.failed()), (None, Screen::Net(Page::Failed), Some(Failed::Clock(ClockError::Chip))));
    }

    /// Settings, Display, Date and time, "Update over Wi-Fi": the job, and
    /// what the time server said.
    fn update_clock(ui: &mut Ui, utc: Option<u64>) {
        ui.handle(Event::Key(Button::Home));
        ui.act(Action::Open(Screen::Display));
        ui.act(Action::Open(Screen::DateTime));
        press(ui, Action::Net(Do::Time));
        let job = taken(ui);
        assert!(matches!(&job, Job::Time { networks } if networks.len() == 1), "{job:?}");
        ui.net_done(Done::Time(utc));
    }

    #[test]
    fn a_clock_that_cant_be_updated_says_why_and_stays() {
        let mut ui = joined("home", "password1");
        let before = ui.now();
        update_clock(&mut ui, None);
        assert_eq!((ui.now(), ui.take_clock_request()), (before, None));
        assert_eq!(ui.net.failed(), Some(Failed::Clock(ClockError::NoAnswer)));
        rendered(&mut ui);
        press(&mut ui, Action::Net(Do::Again));
        assert!(matches!(taken(&mut ui), Job::Time { .. }));
        ui.net_done(Done::Failed(Failure::OutOfReach));
        assert_eq!(ui.net.failed(), Some(Failed::Job(Failure::OutOfReach)));
        // Never set: it says so at once, not after connecting.
        ui.set_time(None);
        ui.handle(Event::Key(Button::Home));
        ui.act(Action::Open(Screen::DateTime));
        press(&mut ui, Action::Net(Do::Time));
        rendered(&mut ui);
        assert_eq!((ui.take_net_job(), ui.net.failed()), (None, Some(Failed::Clock(ClockError::NotSet))));
        ui.act(Action::Back);
        assert_eq!(ui.screen(), Screen::DateTime, "to set it by hand");
        // Without a saved network there's nothing to ask over.
        let mut ui = Ui::new(MemStorage::default());
        ui.set_time(before);
        ui.act(Action::Open(Screen::DateTime));
        press(&mut ui, Action::Net(Do::Time));
        rendered(&mut ui);
        assert_eq!((ui.take_net_job(), ui.net.failed()), (None, Some(Failed::NoNetwork)));
    }

    #[test]
    fn a_clock_set_by_hand_wins_over_the_zone_learned_before() {
        let mut ui = joined("home", "password1");
        update_clock(&mut ui, Some(UTC));
        assert!(ui.take_clock_request().is_some());
        ui.clock_written(true);
        // Summer time: the user moves the clock on by an hour.
        ui.act(Action::Open(Screen::DateTime));
        ui.act(Action::StepClock(crate::clock::Field::Hour, 1));
        ui.act(Action::SetClock);
        let by_hand = ui.take_clock_request().expect("a time");
        ui.clock_written(true);
        assert_eq!(by_hand.0, hanoi().0 + 3600);
        assert_eq!(ui.take_network_time(UTC), Ok(()));
        assert_eq!(ui.take_clock_request(), Some(by_hand), "the network keeps to it");
    }

    #[test]
    fn a_clock_that_was_never_set_or_is_far_off_is_left_alone() {
        let mut ui = opened(MemStorage::default());
        assert_eq!(ui.take_network_time(UTC), Err(ClockError::NotSet));
        ui.set_time(Some(Timestamp(hanoi().0 + 3 * 86_400)));
        assert_eq!(ui.take_network_time(UTC), Err(ClockError::Odd));
        assert_eq!(ui.take_clock_request(), None);
        // Nor is one whose zone is known, by years: that's no answer of a
        // real time server.
        ui.set_time(Some(hanoi()));
        assert_eq!(ui.take_network_time(UTC), Ok(()));
        assert!(ui.take_clock_request().is_some());
        ui.set_time(Some(Timestamp(hanoi().0 + 700 * 86_400)));
        assert_eq!((ui.take_network_time(UTC), ui.take_clock_request()), (Err(ClockError::Odd), None));
        ui.set_time(None);
    }

    /// A card error while reading must not end in empty settings on the card.
    #[test]
    fn a_failed_read_never_overwrites_the_settings() {
        let mut ui = joined("home", "password1");
        let mut card = core::mem::take(ui.storage_mut());
        card.out = true;
        let mut ui = Ui::new(card);
        ui.set_device_key(Some(key()));
        ui.open(Screen::Net(Page::Wifi { page: 0 }));
        ui.net.joining = Some(Access { ssid: Ssid::new(b"cafe").unwrap(), password: None });
        ui.net_done(online());
        assert_eq!(ui.net.networks().len(), 1, "kept in memory");
        ui.storage_mut().out = false;
        ui.net_done(online());
        let card = core::mem::take(ui.storage_mut());
        assert_eq!(opened(card).net.networks().len(), 2, "both");
    }

    #[test]
    fn another_card_has_settings_of_its_own() {
        let mut ui = joined("home", "password1");
        ui.storage_mut().out = true;
        ui.change_net(Change::Forgot(Ssid::new(b"theirs").unwrap()));
        let mut theirs = Ui::new(MemStorage::default());
        theirs.set_device_key(Some(key()));
        theirs.change_net(Change::Joined(Access { ssid: Ssid::new(b"theirs").unwrap(), password: None }));
        assert!(ui.card_came(core::mem::take(ui_storage(&mut theirs)), super::super::Came::Other));
        assert!(ui.net.can_seal(), "the device is the same");
        ui.open(Screen::Net(Page::Wifi { page: 0 }));
        assert_eq!(names(&ui), ["theirs"]);
    }

    /// Not only with the next change: a power cut may come before that.
    #[test]
    fn what_waited_is_saved_once_the_card_is_back() {
        let mut ui = joined("home", "password1");
        ui.storage_mut().out = true;
        ui.change_net(Change::Joined(Access { ssid: Ssid::new(b"cafe").unwrap(), password: None }));
        let mut card = core::mem::take(ui_storage(&mut ui));
        card.out = false;
        assert!(ui.card_came(card, super::super::Came::Same));
        let card = core::mem::take(ui_storage(&mut ui));
        assert_eq!(names(&opened(card)).len(), 2);
    }

    fn ui_storage(ui: &mut Ui) -> &mut MemStorage {
        ui.storage_mut()
    }

    fn names(ui: &Ui) -> Vec<String> {
        ui.net.networks().iter().map(|n| n.ssid.name()).collect()
    }

    /// What a start from `ui`'s card knows.
    fn restarted(ui: &mut Ui) -> Ui {
        ui.flush();
        opened(core::mem::take(ui.storage_mut()))
    }

    #[test]
    fn what_was_joined_without_a_card_goes_on_the_first_one() {
        let mut ui = Ui::new(MemStorage::no_card());
        ui.set_device_key(Some(key()));
        ui.change_net(Change::Joined(Access { ssid: Ssid::new(b"home").unwrap(), password: Some(Secret::from("password1")) }));
        assert!(!ui.net.is_saved(&Ssid::new(b"home").unwrap()));
        assert!(ui.card_came(MemStorage::default(), super::super::Came::First));
        ui.save_net();
        assert!(ui.net.is_saved(&Ssid::new(b"home").unwrap()));
        assert_eq!(names(&restarted(&mut ui)), ["home"]);
    }

    /// Forgotten means gone, whatever the card does meanwhile.
    #[test]
    fn a_forgotten_network_never_comes_back() {
        let start = || {
            let mut ui = joined("home", "password1");
            press(&mut ui, Action::Back);
            press(&mut ui, Action::Net(Do::OpenSaved(0)));
            ui
        };
        // The card was out and is back.
        let mut ui = start();
        ui.reread_net();
        press(&mut ui, Action::Net(Do::Forget(0)));
        assert!(names(&ui).is_empty() && names(&restarted(&mut ui)).is_empty());
        // It's out now, and comes back later.
        let mut ui = start();
        ui.storage_mut().out = true;
        press(&mut ui, Action::Net(Do::Forget(0)));
        ui.storage_mut().out = false;
        ui.reread_net();
        ui.open(Screen::Net(Page::Wifi { page: 0 }));
        assert!(names(&ui).is_empty() && names(&restarted(&mut ui)).is_empty());
        // The write fails, and works before Kinda goes off.
        let mut ui = start();
        ui.storage_mut().fail_writes = true;
        press(&mut ui, Action::Net(Do::Forget(0)));
        ui.storage_mut().fail_writes = false;
        assert!(names(&restarted(&mut ui)).is_empty());
    }

    #[test]
    fn a_password_that_isnt_on_the_card_says_so() {
        let mut ui = opened(MemStorage { fail_writes: true, ..MemStorage::default() });
        let home = Ssid::new(b"home").unwrap();
        ui.change_net(Change::Joined(Access { ssid: home.clone(), password: Some(Secret::from("password1")) }));
        assert!(!ui.net.is_saved(&home));
        ui.storage_mut().fail_writes = false;
        ui.flush();
        assert!(ui.net.is_saved(&home));
    }

    /// The clock was moved by hand while the card with the old zone was out.
    #[test]
    fn a_zone_forgotten_without_the_card_stays_forgotten() {
        let mut ui = joined("home", "password1");
        update_clock(&mut ui, Some(UTC));
        assert!(ui.take_clock_request().is_some());
        ui.clock_written(true);
        ui.storage_mut().out = true;
        let summer = Timestamp(hanoi().0 + 3600);
        ui.set_time(Some(summer));
        ui.forget_zone();
        ui.storage_mut().out = false;
        ui.reread_net();
        assert_eq!(ui.take_network_time(UTC), Ok(()));
        assert_eq!(ui.take_clock_request(), Some(summer));
    }

    #[test]
    fn back_from_a_join_leads_to_the_network_that_was_joined() {
        let mut ui = opened(MemStorage::default());
        for name in ["one", "two"] {
            ui.change_net(Change::Joined(Access { ssid: Ssid::new(name.as_bytes()).unwrap(), password: None }));
        }
        press(&mut ui, Action::Net(Do::OpenSaved(1)));
        press(&mut ui, Action::Net(Do::Connect(1)));
        taken(&mut ui);
        ui.net_done(online());
        press(&mut ui, Action::Back);
        let Screen::Net(Page::Saved(i)) = ui.screen() else { panic!("{:?}", ui.screen()) };
        assert_eq!(names(&ui)[usize::from(i)], "one");
    }

    #[test]
    fn forgetting_the_last_network_of_a_page_shows_the_page_before() {
        let mut ui = opened(MemStorage::default());
        for i in 0..=WIFI_ROWS {
            ui.change_net(Change::Joined(Access { ssid: Ssid::new(&[b'a' + i as u8]).unwrap(), password: None }));
        }
        ui.handle(Event::Key(Button::Next));
        assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page: 1 }));
        press(&mut ui, Action::Net(Do::OpenSaved(WIFI_ROWS as u8)));
        press(&mut ui, Action::Net(Do::Forget(WIFI_ROWS as u8)));
        assert_eq!(ui.screen(), Screen::Net(Page::Wifi { page: 0 }));
    }
}
