//! Reading sync: the place in the open book goes to a KOReader sync server,
//! and the user's other devices' places come from there. Only when the user
//! asks, and the reading place here never moves unless they pick the other
//! one (`Page::Choose`).

use alloc::{boxed::Box, format, string::String};

use super::{
    Action, Refresh, Screen, Ui,
    net::{Ask, ClockError, Do, Failed, Page},
};
use crate::{
    net::{self, Account, BadAddress, Change, ConnectError, Failure, Job, Place, Remote, Secret, Server, SyncError, SyncTask, Synced, docid, kosync},
    reader::{Position, Reader},
    storage::Storage,
    strings as s,
};

/// What the user types to sign in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Server,
    User,
    Password,
}

/// The longest user name and password typed. The servers set none.
const MAX_TYPED: usize = 100;

impl Field {
    pub(super) const fn max_chars(self) -> usize {
        match self {
            Field::Server => kinda_net::server::MAX_ADDRESS,
            Field::User | Field::Password => MAX_TYPED,
        }
    }
}

/// How a sync went well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreed {
    /// The server took this device's place.
    Sent,
    /// It had the same one.
    Same,
}

/// A place in the book, for the user to tell from another.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// Empty if the contents don't say.
    pub chapter: String,
    /// 0 to 1.
    pub progress: f32,
}

/// Another device's place, waiting for the user to choose.
#[derive(Clone, Debug, PartialEq)]
pub struct Theirs {
    pub device: String,
    pub spot: Spot,
    /// When the server got it, local time in `Timestamp` seconds, if Kinda
    /// knows its zone.
    pub sent_at: Option<u64>,
    /// Where it is in the book here. `None`: it couldn't be found, so going
    /// there goes by the percentage.
    pub at: Option<Position>,
    /// It as the server has it.
    place: Place,
}

/// What the sync screens show.
#[derive(Debug)]
pub struct Sync {
    /// Typed to sign in, until that worked.
    server: String,
    user: String,
    password: Secret,
    theirs: Option<Theirs>,
    ours: Option<Spot>,
    agreed: Agreed,
}

impl Default for Sync {
    fn default() -> Self {
        Self { server: String::from(kosync::DEFAULT_SERVER), user: String::new(), password: Secret::default(), theirs: None, ours: None, agreed: Agreed::Sent }
    }
}

impl Sync {
    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn has_password(&self) -> bool {
        !self.password.is_empty()
    }

    /// Whether the typed address asks for a connection anyone can read.
    pub fn is_plain(&self) -> bool {
        Server::parse(&self.server).is_ok_and(|server| !server.secure)
    }

    pub fn theirs(&self) -> Option<&Theirs> {
        self.theirs.as_ref()
    }

    pub fn ours(&self) -> Option<&Spot> {
        self.ours.as_ref()
    }

    pub fn agreed(&self) -> Agreed {
        self.agreed
    }
}

impl<S: Storage> Ui<S> {
    /// Starts typing `field` from what it holds.
    pub(super) fn edit_field(&mut self, field: Field) {
        self.open(Screen::Net(Page::Type(field)));
        let text = match field {
            Field::Server => self.net.sync.server.clone(),
            Field::User => self.net.sync.user.clone(),
            // Not shown again once it's typed.
            Field::Password => String::new(),
        };
        self.net.type_over(&text);
    }

    /// The keyboard's OK.
    pub(super) fn take_field(&mut self, field: Field) {
        let typed = self.net.typed();
        match field {
            Field::Server => match Server::parse(typed) {
                // As it will be used, so the user sees what it came to.
                Ok(server) => self.net.sync.server = format!("{server}"),
                Err(why) => return self.net_message(address_error(why)),
            },
            Field::User => self.net.sync.user = String::from(typed.trim()),
            Field::Password => self.net.sync.password = Secret::from(typed),
        }
        self.act(Action::Back);
    }

    /// Signs in with what was typed, or makes the account.
    pub(super) fn sign_in(&mut self, new: bool) {
        let account = {
            let sync = &self.net.sync;
            Server::parse(&sync.server).ok().and_then(|server| Account::new(server, &sync.user, &sync.password))
        };
        let Some(account) = account else { return self.net_message(s::SYNC_FILL_IN) };
        self.start_net(Ask::Account { account, new });
    }

    pub(super) fn sign_out(&mut self) {
        // What was typed for it stays, but the password.
        if let Some(account) = self.net.account() {
            let (server, user) = (format!("{}", account.server), account.user.clone());
            self.net.sync = Sync { server, user, ..Sync::default() };
        }
        self.change_net(Change::Account(None));
        self.mark(Refresh::Screen);
    }

    /// The job behind `ask`, worked out once the screen says what runs: it
    /// reads the book, which may take a moment.
    pub(super) fn sync_job(&mut self, ask: &Ask) -> Result<Job, Failed> {
        let networks = self.net.networks().to_vec();
        let (account, task) = match ask {
            Ask::Job(job) => return Ok(job.clone()),
            // No use connecting first: see `take_network_time`.
            Ask::Time if self.now().is_none() && self.net.zone_min().is_none() => return Err(Failed::Clock(ClockError::NotSet)),
            Ask::Serve | Ask::Time if networks.is_empty() => return Err(Failed::NoNetwork),
            Ask::Time => return Ok(Job::Time { networks }),
            Ask::Serve => return Ok(Job::Serve { networks }),
            Ask::Font(at) => return self.font_job(*at),
            Ask::Account { account, new } => (account.clone(), if *new { SyncTask::Register } else { SyncTask::SignIn }),
            Ask::Sync { over } => {
                let account = self.net.account().cloned().ok_or(Failed::Job(Failure::Sync(SyncError::SignIn)))?;
                let (document, place) = self.sync_place()?;
                let device_id = String::from(self.net.device_id());
                let task = match over {
                    Some(seen) => SyncTask::Send { document, place, device_id, seen: Box::new(seen.clone()) },
                    None => SyncTask::Sync { document, place, device_id },
                };
                (account, task)
            }
        };
        if networks.is_empty() {
            return Err(Failed::NoNetwork);
        }
        let utc = self.now().and_then(|now| net::utc_of(now.0, self.net.zone_min()));
        Ok(Job::Sync { networks, account, task, utc })
    }

    /// The open book's id, and the place in it as KOReader has it.
    fn sync_place(&mut self) -> Result<(String, Place), Failed> {
        let Self { reader, storage, .. } = self;
        let reader = reader.as_ref().ok_or(Failed::NoBook)?;
        let book = reader.book();
        if !book.is_epub() {
            return Err(Failed::NotEpub);
        }
        let pointer = book.pointer(storage, reader.position()).map_err(|_| Failed::Book)?.ok_or(Failed::Markup)?;
        let document = docid::of_file(|offset, buf| storage.read_at(&book.path, offset, buf)).map_err(|_| Failed::Book)?;
        Ok((document, Place { progress: pointer, percentage: f64::from(reader.progress()) }))
    }

    /// What the server made of a sync job.
    pub(super) fn synced(&mut self, synced: Synced, utc: Option<u64>) {
        let account = match self.net.last_ask() {
            Some(Ask::Account { account, .. }) => Some(account.clone()),
            Some(Ask::Job(_) | Ask::Time | Ask::Sync { .. } | Ask::Serve | Ask::Font(_)) | None => None,
        };
        self.net.forget_ask();
        if account.is_some() {
            self.net.sync = Sync::default();
            self.change_net(Change::Account(account));
            return;
        }
        self.net.sync.ours = self.reader.as_ref().map(|r| Spot { chapter: String::from(r.chapter_title().unwrap_or("")), progress: r.progress() });
        self.net.sync.agreed = match synced {
            Synced::Sent => Agreed::Sent,
            Synced::Same => Agreed::Same,
            Synced::Other(remote) => match self.theirs(remote, utc) {
                Some(theirs) => {
                    self.net.sync.theirs = Some(theirs);
                    self.push(Screen::Net(Page::Choose));
                    return;
                }
                None => Agreed::Same,
            },
        };
        self.push(Screen::Net(Page::Agreed));
    }

    /// Where `remote` is in the open book. `None` if that's the page shown.
    fn theirs(&mut self, remote: Remote, utc: Option<u64>) -> Option<Theirs> {
        // Without a known zone, this clock against the server's time tells it,
        // for this line only: only "Update over Wi-Fi" keeps one.
        let zone = self.net.zone_min().or_else(|| net::zone_of(self.now()?.0, utc?));
        let Self { reader, storage, .. } = self;
        let reader = reader.as_ref()?;
        // A card error too: the percentage is all there is then.
        let at = reader.book().find_pointer(storage, &remote.place.progress).unwrap_or(None);
        if at.is_some_and(|at| reader.shows(at)) {
            return None;
        }
        // Fits: it's between 0 and 1.
        let progress = remote.place.percentage as f32;
        Some(Theirs {
            device: if remote.device.trim().is_empty() { String::from(s::SYNC_OTHER_DEVICE) } else { remote.device },
            spot: Spot { chapter: chapter_at(reader, at, progress), progress },
            sent_at: remote.timestamp.zip(zone).and_then(|(utc, zone)| net::local(utc, zone)),
            at,
            place: remote.place,
        })
    }

    /// Goes to the other device's place, in the book.
    pub(super) fn take_theirs(&mut self) {
        let Some(theirs) = self.net.sync.theirs.take() else { return };
        let Some(reader) = &mut self.reader else { return };
        let gone = match theirs.at {
            Some(at) => reader.go_to(&mut self.storage, at),
            None => reader.go_to_progress(&mut self.storage, theirs.spot.progress),
        };
        // The book on its own, as from home: back from it leads there.
        self.stack.truncate(1);
        self.push(Screen::Reader);
        self.mark(Refresh::Screen);
        if let Err(e) = gone {
            self.book_error(e);
        }
    }

    /// Keeps this device's place, and has the server take it.
    pub(super) fn send_ours(&mut self) {
        let Some(theirs) = self.net.sync.theirs.take() else { return };
        // Back from what comes of it leads to the sync screen.
        self.act(Action::Back);
        self.start_net(Ask::Sync { over: Some(theirs.place) });
    }
}

/// The chapter at a place, by the contents.
fn chapter_at(reader: &Reader, at: Option<Position>, progress: f32) -> String {
    let toc = reader.book().toc();
    let entry = match at {
        Some(at) => toc.iter().rposition(|e| e.chapter <= at.chapter),
        None => reader.toc_at_progress(progress),
    };
    entry.and_then(|i| toc.get(i)).map(|e| e.title.clone()).unwrap_or_default()
}

fn address_error(why: BadAddress) -> &'static str {
    match why {
        BadAddress::Empty => s::ADDRESS_EMPTY,
        BadAddress::TooLong | BadAddress::Host | BadAddress::Path => s::ADDRESS_BAD,
        BadAddress::Scheme => s::ADDRESS_SCHEME,
        BadAddress::Port => s::ADDRESS_PORT,
    }
}

/// What a sync that failed says, and what to do about it.
pub fn error_text(e: SyncError) -> (&'static str, &'static str) {
    match e {
        SyncError::Connect(ConnectError::Name) => (s::SYNC_NO_SERVER, s::SYNC_NO_SERVER_BODY),
        SyncError::Connect(ConnectError::Refused) | SyncError::Http(kinda_net::http::HttpError::Lost) => (s::SYNC_NO_ANSWER, s::SYNC_NO_ANSWER_BODY),
        SyncError::Connect(ConnectError::Certificate) => (s::SYNC_CERTIFICATE, s::SYNC_CERTIFICATE_BODY),
        SyncError::Connect(ConnectError::Date) => (s::SYNC_DATE, s::SYNC_DATE_BODY),
        SyncError::Connect(ConnectError::Secure) => (s::SYNC_SECURE, s::SYNC_SECURE_BODY),
        SyncError::Connect(ConnectError::NoClock) => (s::SYNC_NO_CLOCK, s::SYNC_NO_CLOCK_BODY),
        SyncError::SignIn => (s::SYNC_SIGN_IN, s::SYNC_SIGN_IN_BODY),
        SyncError::Taken => (s::SYNC_TAKEN, s::SYNC_TAKEN_BODY),
        SyncError::Closed => (s::SYNC_CLOSED, s::SYNC_CLOSED_BODY),
        SyncError::Status(301 | 302 | 303 | 307 | 308) => (s::SYNC_MOVED, s::SYNC_MOVED_BODY),
        SyncError::Status(500..) => (s::SYNC_BROKEN, s::SYNC_BROKEN_BODY),
        SyncError::Http(_) | SyncError::Status(_) | SyncError::Garbled => (s::SYNC_NOT_A_SERVER, s::SYNC_NOT_A_SERVER_BODY),
    }
}

/// The action of a tap that belongs to sync.
impl<S: Storage> Ui<S> {
    pub(super) fn act_sync(&mut self, action: Do) {
        match action {
            Do::Edit(field) => self.edit_field(field),
            Do::SignIn => self.sign_in(false),
            Do::Register => self.sign_in(true),
            Do::SignOut => self.sign_out(),
            Do::Sync => self.start_net(Ask::Sync { over: None }),
            Do::TakeTheirs => self.take_theirs(),
            Do::SendOurs => self.send_ours(),
            Do::Look | Do::Time | Do::Pick(_) | Do::OpenSaved(_) | Do::Connect(_) | Do::Forget(_) | Do::Key(_) | Do::Eye | Do::Cancel | Do::Again | Do::Transfer | Do::FontTab(_) | Do::GetFont(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::{
        super::{
            net::{Key, tests::{key, press}},
            tests::*,
        },
        *,
    };
    use crate::{net::{Access, Done, Ssid}, stats::Timestamp, storage::MemStorage};

    type Ui = super::super::Ui<MemStorage>;

    const BOOK: &str = "/cover.epub";
    const UTC: u64 = 1_798_804_800;

    fn act(ui: &mut Ui, what: Do) {
        press(ui, Action::Net(what));
    }

    /// Types `text` into `field`, by the keys' actions.
    fn typed(ui: &mut Ui, field: Field, text: &str) {
        act(ui, Do::Edit(field));
        while !ui.net.typed().is_empty() {
            ui.act(Action::Net(Do::Key(Key::Backspace)));
        }
        for c in text.chars() {
            ui.act(Action::Net(Do::Key(Key::Char(c))));
        }
        act(ui, Do::Key(Key::Done));
    }

    /// A book open in the middle, a network saved, and the sync screen up.
    fn opened(book: &str, bytes: &[u8]) -> Ui {
        let mut ui = Ui::new(MemStorage::with(&[(book, bytes)]));
        ui.set_device_key(Some(key()));
        ui.set_device_id("KINDA-1".into());
        ui.set_time(Some(Timestamp(UTC - 946_684_800 + 7 * 3600)));
        ui.change_net(Change::Joined(Access { ssid: Ssid::new(b"home").unwrap(), password: None }));
        ui.open_book(book);
        rendered(&mut ui);
        ui.act(Action::Open(Screen::ReaderDefaults));
        press(&mut ui, Action::Open(Screen::Net(Page::Sync)));
        rendered(&mut ui);
        ui
    }

    fn epub() -> Ui {
        opened(BOOK, include_bytes!("../reader/testdata/cover.epub"))
    }

    fn taken(ui: &mut Ui) -> Job {
        rendered(ui);
        ui.take_net_job().expect("a job")
    }

    fn signed_in() -> Ui {
        let mut ui = epub();
        typed(&mut ui, Field::User, "minh");
        typed(&mut ui, Field::Password, "sen-hong");
        act(&mut ui, Do::SignIn);
        taken(&mut ui);
        ui.net_done(Done::Synced { synced: Synced::Sent, utc: None });
        rendered(&mut ui);
        ui
    }

    fn synced(ui: &mut Ui, synced: Synced) {
        act(ui, Do::Sync);
        let Job::Sync { task: SyncTask::Sync { .. }, .. } = taken(ui) else { panic!("a sync") };
        ui.net_done(Done::Synced { synced, utc: Some(UTC) });
        rendered(ui);
    }

    fn remote(progress: &str, percentage: f64) -> Synced {
        Synced::Other(Remote { place: Place { progress: progress.into(), percentage }, device: "Kobo".into(), device_id: Some("K".into()), timestamp: Some(UTC) })
    }

    #[test]
    fn signing_in_keeps_the_account_but_not_the_password() {
        let mut ui = epub();
        act(&mut ui, Do::SignIn);
        assert_eq!((ui.net.message(), ui.take_net_job()), (Some(s::SYNC_FILL_IN), None));
        typed(&mut ui, Field::User, "minh");
        typed(&mut ui, Field::Password, "sen-hong");
        act(&mut ui, Do::SignIn);
        let Job::Sync { networks, account, task: SyncTask::SignIn, utc } = taken(&mut ui) else { panic!("signing in") };
        assert_eq!((networks.len(), account.user.as_str(), account.server.secure, utc), (1, "minh", true, Some(UTC + 7 * 3600)));
        assert!(ui.net.account().is_none(), "not before the server said yes");
        ui.net_done(Done::Synced { synced: Synced::Sent, utc: None });
        assert_eq!((ui.screen(), ui.net.account()), (Screen::Net(Page::Sync), Some(&account)));
        assert!(ui.take_clock_request().is_none(), "the clock is left alone");
        // Signed in after a restart, with only the MD5.
        ui.flush();
        let card = core::mem::take(ui.storage_mut());
        let mut again = Ui::new(card);
        again.set_device_key(Some(key()));
        again.open(Screen::Net(Page::Sync));
        assert_eq!(again.net.account().map(|a| a.key.reveal()), Some(docid::md5_hex("sen-hong").as_str()));
        act(&mut again, Do::SignOut);
        assert!(again.net.account().is_none());
        assert_eq!((again.net.sync().user(), again.net.sync().has_password()), ("minh", false));
    }

    #[test]
    fn addresses_are_checked_as_they_are_typed() {
        let mut ui = epub();
        act(&mut ui, Do::Edit(Field::Server));
        assert_eq!(ui.net.typed(), kosync::DEFAULT_SERVER);
        ui.net.type_over("ftp://x");
        act(&mut ui, Do::Key(Key::Done));
        assert_eq!((ui.screen(), ui.net.message()), (Screen::Net(Page::Type(Field::Server)), Some(s::ADDRESS_SCHEME)));
        press(&mut ui, Action::Back);
        assert_eq!(ui.net.sync().server(), kosync::DEFAULT_SERVER, "unchanged");
        assert!(!ui.net.sync().is_plain());
        typed(&mut ui, Field::Server, "http://192.168.1.5:17200/");
        assert_eq!((ui.net.sync().server(), ui.net.sync().is_plain()), ("http://192.168.1.5:17200", true));
        assert!(ui.types_secret() != (ui.screen() == Screen::Net(Page::Sync)));
    }

    #[test]
    fn a_sync_sends_this_page_as_koreader_has_it() {
        let mut ui = signed_in();
        act(&mut ui, Do::Sync);
        let Job::Sync { task: SyncTask::Sync { document, place, device_id }, .. } = taken(&mut ui) else { panic!("a sync") };
        assert_eq!((document.len(), device_id.as_str()), (32, "KINDA-1"));
        assert!(place.progress.starts_with("/body/DocFragment["), "{place:?}");
        assert!((0.0..=1.0).contains(&place.percentage));
        // The pointer leads back to this very page.
        let (Some(reader), storage) = (ui.reader.as_ref(), &mut ui.storage) else { panic!("a book") };
        let at = reader.book().find_pointer(storage, &place.progress).unwrap().expect("found");
        assert!(reader.shows(at));
        let position = reader.position();
        ui.net_done(Done::Synced { synced: Synced::Sent, utc: None });
        assert_eq!((ui.screen(), ui.net.sync().agreed()), (Screen::Net(Page::Agreed), Agreed::Sent));
        assert_eq!(ui.reader().unwrap().position(), position);
    }

    /// The last chapter, as KOReader and as Kinda have it.
    fn far(ui: &mut Ui) -> (Position, String) {
        let reader = ui.reader.as_ref().unwrap();
        let at = Position { chapter: reader.book().chapter_count() as u32 - 1, offset: 0 };
        let pointer = reader.book().pointer(&mut ui.storage, at).unwrap().unwrap();
        (at, pointer)
    }

    #[test]
    fn another_place_moves_nothing_until_the_user_picks_it() {
        let mut ui = signed_in();
        let here = ui.reader().unwrap().position();
        let (there, pointer) = far(&mut ui);
        assert_ne!(here, there);
        synced(&mut ui, remote(&pointer, 0.9));
        assert_eq!(ui.screen(), Screen::Net(Page::Choose));
        let theirs = ui.net.sync().theirs().unwrap();
        assert_eq!((theirs.device.as_str(), theirs.at, theirs.spot.progress), ("Kobo", Some(there), 0.9));
        assert_eq!(ui.reader().unwrap().position(), here);
        // Back: nothing happened.
        press(&mut ui, Action::Back);
        assert_eq!((ui.screen(), ui.reader().unwrap().position()), (Screen::Net(Page::Sync), here));
        // Theirs: the book opens there.
        synced(&mut ui, remote(&pointer, 0.9));
        act(&mut ui, Do::TakeTheirs);
        assert_eq!((ui.screen(), ui.reader().unwrap().position()), (Screen::Reader, there));
        // And it's saved as any place is.
        ui.flush();
        let mut again = Ui::new(core::mem::take(ui.storage_mut()));
        again.open_book(BOOK);
        assert_eq!(again.reader().unwrap().position(), there);
    }

    #[test]
    fn staying_sends_this_place_over_theirs() {
        let mut ui = signed_in();
        let here = ui.reader().unwrap().position();
        let (_, pointer) = far(&mut ui);
        synced(&mut ui, remote(&pointer, 0.9));
        act(&mut ui, Do::SendOurs);
        // With what the user saw, also in another try.
        let Job::Sync { task: SyncTask::Send { seen, .. }, .. } = taken(&mut ui) else { panic!("sending") };
        assert_eq!(*seen, Place { progress: pointer.clone(), percentage: 0.9 });
        ui.net_done(Done::Failed(Failure::TimedOut));
        act(&mut ui, Do::Again);
        let Job::Sync { task: SyncTask::Send { seen, .. }, .. } = taken(&mut ui) else { panic!("sending") };
        assert_eq!(seen.progress, pointer);
        ui.net_done(Done::Synced { synced: Synced::Sent, utc: None });
        press(&mut ui, Action::Back);
        assert_eq!((ui.screen(), ui.reader().unwrap().position()), (Screen::Net(Page::Sync), here));
    }

    #[test]
    fn a_place_that_isnt_found_goes_by_the_percentage_and_says_so() {
        let mut ui = signed_in();
        synced(&mut ui, remote("/body/DocFragment[99]/body/p[1]/text().0", 0.95));
        assert_eq!(ui.net.sync().theirs().unwrap().at, None);
        let before = ui.reader().unwrap().position();
        act(&mut ui, Do::TakeTheirs);
        assert_ne!(ui.reader().unwrap().position(), before);
        assert_eq!(ui.screen(), Screen::Reader);
    }

    #[test]
    fn a_place_on_this_very_page_is_no_other_place() {
        let mut ui = signed_in();
        let here = ui.reader().unwrap().position();
        let pointer = ui.reader.as_ref().unwrap().book().pointer(&mut ui.storage, here).unwrap().unwrap();
        // Older KOReaders leave out `[1]`, so the text differs.
        synced(&mut ui, remote(&pointer.replace("[1]", ""), 0.02));
        assert_eq!((ui.screen(), ui.net.sync().agreed()), (Screen::Net(Page::Agreed), Agreed::Same));
    }

    #[test]
    fn a_sync_that_cant_start_says_what_is_missing() {
        let failed = |ui: &mut Ui| {
            act(ui, Do::Sync);
            rendered(ui);
            assert_eq!(ui.take_net_job(), None);
            assert_eq!((ui.screen(), ui.net.radio_on()), (Screen::Net(Page::Failed), false));
            rendered(ui);
            ui.net.failed()
        };
        let mut ui = signed_in();
        ui.reader = None;
        assert_eq!(failed(&mut ui), Some(Failed::NoBook));
        let mut ui = signed_in();
        ui.change_net(Change::Forgot(Ssid::new(b"home").unwrap()));
        assert_eq!(failed(&mut ui), Some(Failed::NoNetwork));
        press(&mut ui, Action::Open(Screen::Net(Page::Wifi { page: 0 })));
        let mut ui = signed_in();
        ui.storage_mut().out = true;
        assert_eq!(failed(&mut ui), Some(Failed::Book));

        let account = signed_in().net.account().cloned();
        let mut ui = opened("/a.txt", b"Just a text.");
        ui.change_net(Change::Account(account));
        assert_eq!(failed(&mut ui), Some(Failed::NotEpub));
    }

    #[test]
    fn a_failed_sync_can_be_tried_again_from_where_the_book_is_then() {
        let mut ui = signed_in();
        act(&mut ui, Do::Sync);
        taken(&mut ui);
        ui.net_done(Done::Failed(Failure::Sync(SyncError::Connect(ConnectError::Certificate))));
        assert_eq!(ui.screen(), Screen::Net(Page::Failed));
        act(&mut ui, Do::Again);
        assert!(matches!(taken(&mut ui), Job::Sync { .. }));
        // A wrong Wi-Fi password is no reason to ask for the sync's.
        ui.net_done(Done::Failed(Failure::Password));
        assert_eq!(ui.screen(), Screen::Net(Page::Failed));
    }

    /// Every sync screen draws, with a book title and names too long for it.
    #[test]
    fn long_names_fit() {
        let mut ui = signed_in();
        let long: String = core::iter::repeat_n("Trăm năm trong cõi người ta ", 9).collect();
        let Synced::Other(mut other) = remote("nonsense", 1.0) else { panic!() };
        other.device.clone_from(&long);
        synced(&mut ui, Synced::Other(other));
        rendered(&mut ui);
        let pages: Vec<Page> = [Page::Sync, Page::Choose, Page::Agreed, Page::Type(Field::Server), Page::Type(Field::User), Page::Type(Field::Password)].into();
        for page in pages {
            ui.open(Screen::Net(page));
            assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        }
    }
}
