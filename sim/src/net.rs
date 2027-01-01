//! The radio's part in the emulator. Its Wi-Fi networks don't exist, so the
//! screens can be tried without a radio. Reading sync is real: it goes over
//! the computer's own network to the server typed in (`tools/kosync_mock.py`
//! is one to try it with), through the code the firmware runs.

use std::{
    error::Error,
    future::Future,
    io::{Read as _, Write as _},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use embedded_graphics::prelude::Point;
use kinda_net::{
    docid,
    kosync::{self, ConnectError},
    server::Server,
    tls::{Connection, Tls, Trust},
    upload::{Refusal, Shelf},
};
use kinda_ui::{
    Event, Key, Ui,
    net::{DeviceKey, Done, Failure, FontError, HttpError, Job, Lock, Network, Online, Ssid, net_fonts},
    stats::Timestamp,
    storage::Storage as _,
};

use crate::{framebuffer::Framebuffer, storage::DirStorage};

/// Joining a made-up network works with any password but this one.
const WRONG: &str = "wrong-password";

/// Gives `ui` the emulator's identity. Its key is no secret, so neither are
/// passwords typed here.
pub fn introduce(ui: &mut Ui<DirStorage>) {
    const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
    ui.set_device_key(DeviceKey::from_chip(*b"the emulator's i", MAC));
    ui.set_device_id(kosync::device_id(MAC));
}

/// Does `job` the way the firmware would.
pub fn run(job: &Job, utc: Option<u64>) -> Done {
    match job {
        Job::Look => Done::Found(
            [("cafe-guest", Lock::Open, -58), ("Nhà Lan", Lock::Password, -66), ("TP-LINK_4F21", Lock::Password, -71), ("office", Lock::Unsupported, -80), ("home-5G", Lock::Password, -45)]
                .into_iter()
                .filter_map(|(name, lock, dbm)| Some(Network { ssid: Ssid::new(name.as_bytes())?, lock, dbm }))
                .collect(),
        ),
        Job::Join(access) if access.password.as_ref().is_some_and(|p| p.reveal() == WRONG) => Done::Failed(Failure::Password),
        Job::Join(_) => Done::Joined(Online { address: [192, 168, 1, 23] }),
        Job::Time { .. } => Done::Time(utc),
        Job::Sync { account, task, .. } => match block_on(kosync::run(&mut Host { utc }, account, task)) {
            Ok(synced) => Done::Synced { synced, utc },
            Err(e) => Done::Failed(Failure::Sync(e)),
        },
        // `serve` and `fonts` do these.
        Job::Serve { .. } | Job::Fonts { .. } => Done::Stopped,
    }
}

/// Gets a font, as the firmware would, over the computer's own network.
pub fn fonts(ui: &mut Ui<DirStorage>, offer: u8, missing: &[bool; 4], utc: Option<u64>) -> Done {
    let Some(offer) = net_fonts::OFFERS.get(usize::from(offer)) else { return Done::Failed(Failure::Radio) };
    let files = offer.files.iter().zip(missing).filter(|(_, missing)| **missing).map(|(file, _)| file);
    match block_on(net_fonts::download(&mut Host { utc }, files, &mut ToCard(ui))) {
        Ok(()) => Done::Fonts,
        Err(e) => Done::Failed(Failure::Font(e)),
    }
}

/// Hands a downloaded file to the UI.
struct ToCard<'a>(&'a mut Ui<DirStorage>);

impl Shelf for ToCard<'_> {
    async fn begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
        self.0.upload_begin(name, size)
    }

    async fn piece(&mut self, piece: Vec<u8>) -> Result<Vec<u8>, Refusal> {
        self.0.upload_piece(&piece).map(|()| piece)
    }

    async fn end(&mut self) -> Result<(), Refusal> {
        self.0.upload_end()
    }

    async fn abort(&mut self) {
        self.0.upload_abort();
    }
}

/// Plays file transfer: a browser that sends one short text. The real server
/// is tried with `cargo run -p kinda-net --example upload_server`.
pub fn serve(ui: &mut Ui<DirStorage>) {
    ui.serving("http://192.168.1.23/4821".into());
    ui.visited();
    if let Err(why) = receive(ui, "From the emulator.txt", 1) {
        println!("the card didn't take the file: {why:?}");
    }
}

/// Has a file of `kb` KB arrive.
fn receive(ui: &mut Ui<DirStorage>, name: &str, kb: u64) -> Result<(), Refusal> {
    ui.upload_begin(name, kb << 10)?;
    for _ in 0..kb {
        ui.upload_piece(&[b'.'; 1 << 10])?;
    }
    ui.upload_end()
}

/// Connections over the computer's network.
struct Host {
    utc: Option<u64>,
}

/// How long the computer waits for a server.
const PATIENCE: Duration = Duration::from_secs(10);

impl kosync::Connect for Host {
    type Connection<'c> = Connection<Socket>;

    async fn connect(&mut self, server: &Server) -> Result<Connection<Socket>, ConnectError> {
        let address = (server.host.as_str(), server.port).to_socket_addrs().ok().and_then(|mut found| found.find(|a| a.is_ipv4())).ok_or(ConnectError::Name)?;
        let socket = TcpStream::connect_timeout(&address, PATIENCE).map_err(|_| ConnectError::Refused)?;
        socket.set_read_timeout(Some(PATIENCE)).map_err(|_| ConnectError::Refused)?;
        let socket = Socket(socket);
        if !server.secure {
            return Ok(Connection::Plain(socket));
        }
        let trust = Trust::public(self.utc.ok_or(ConnectError::NoClock)?)?;
        Ok(Connection::Secure(Box::new(Tls::connect(socket, &server.host, &trust).await?)))
    }
}

/// A socket of the computer's. Its calls block, so their futures are done at
/// once.
struct Socket(TcpStream);

impl embedded_io_async::ErrorType for Socket {
    type Error = std::io::Error;
}

impl embedded_io_async::Read for Socket {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, std::io::Error> {
        self.0.read(buf)
    }
}

impl embedded_io_async::Write for Socket {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, std::io::Error> {
        self.0.write(buf)
    }

    async fn flush(&mut self) -> Result<(), std::io::Error> {
        self.0.flush()
    }
}

/// Runs a future that never waits.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            return out;
        }
    }
}

/// What leads to a picture.
enum Step {
    /// Touches.
    Taps(Vec<(i32, i32)>),
    /// This text, on the keyboard, then its last key.
    Text(&'static str),
    Press(Key),
    /// Nothing: the job that ran changed the screen.
    Nothing,
    /// Another device syncs the open book to this XPointer and percentage.
    OtherDevice(&'static str, f64),
    /// A browser sends these files (names and KB).
    Files(&'static [(&'static str, u64)]),
}

const TOP: i32 = 2 + 48 + 96;
const FOOT: i32 = 1214 - 32 - 30;
/// The second button from the foot.
const FOOT_2: i32 = FOOT - 76;
/// "Update over Wi-Fi" under "Set".
const CLOCK_UPDATE: i32 = 900;
/// "Scan for networks" under the text of the first Wi-Fi screen.
const LOOK: i32 = 840;

/// Every network screen as a picture in `dir`. The card needs an EPUB, and
/// reading sync a server: `tools/kosync_mock.py` on its usual port.
pub fn shots(dir: &Path, storage: DirStorage) -> Result<(), Box<dyn Error>> {
    use Step::{Files, Nothing, OtherDevice, Press, Taps, Text};
    std::fs::create_dir_all(dir)?;
    let tap = |x, y| Taps(vec![(x, y)]);
    let failed = |why| Some(Done::Failed(why));
    wifi_and_sync(
        dir,
        storage,
        vec![
            ("settings", tap(150, 1165), None),
            ("wifi-start", tap(300, TOP + 4 * 120 + 60), None),
            ("wifi-looking", tap(300, LOOK), None),
            ("wifi-found", Nothing, None),
            // The third nearby network.
            ("password-empty", tap(300, TOP + 64 + 2 * 96 + 48), None),
            ("password-typed", Taps(typed("hoaS")), None),
            ("password-shown", tap(620, TOP + 32 + 31 + 16 + 30), None),
            ("password-symbols", Taps(vec![key(40, 3)]), None),
            ("password-more", Taps(vec![key(SIDE, 2)]), None),
            ("password-too-short", Taps(vec![key(600, 3)]), None),
            ("password-long", Taps(vec![letter(0, 1); 30]), None),
            ("joining", Taps(vec![key(600, 3)]), failed(Failure::Password)),
            ("password-wrong", Nothing, None),
            ("joining-again", Text("hoa-sen-2024"), None),
            ("online", Nothing, None),
            ("wifi-saved", tap(40, 90), None),
            ("saved", tap(300, TOP + 64 + 48), None),
            ("connecting", tap(300, FOOT_2), failed(Failure::OutOfReach)),
            ("out-of-reach", Nothing, None),
            ("unsupported", Taps(vec![(40, 90), (40, 90), (300, TOP + 64 + 96 + 64 + 3 * 96 + 48)]), None),
            ("clock", Taps(vec![(40, 90), (40, 90), (300, TOP + 60), (300, TOP + 2 * 96 + 48)]), None),
            ("clock-updating", tap(300, CLOCK_UPDATE), None),
            ("clock-updated", Nothing, None),
            ("clock-again", tap(300, TOP + 2 * 96 + 48), None),
            ("clock-no-answer-yet", tap(300, CLOCK_UPDATE), Some(Done::Time(None))),
            ("clock-no-answer", Nothing, None),
            // A book, some pages in.
            ("home", Press(Key::Home), None),
            ("library", tap(300, 48 + 560 + 32), None),
            ("book", tap(300, TOP + 96 + 54), None),
            ("book-2", Press(Key::Next), None),
            ("book-3", Press(Key::Next), None),
            ("book-4", Press(Key::Next), None),
            ("book-5", Press(Key::Next), None),
            ("home-with-book", Press(Key::Home), None),
            ("settings-again", tap(150, 1165), None),
            ("reader-defaults", tap(300, TOP + 120 + 60), None),
            ("sync-sign-in", tap(300, TOP + 3 * 96 + 48), None),
            ("sync-nothing-typed", tap(300, FOOT_2), None),
            ("sync-server", tap(300, TOP + 48), None),
            ("sync-server-plain", Text("http://127.0.0.1:17200"), None),
            ("sync-user", tap(300, TOP + 96 + 48), None),
            ("sync-user-typed", Text("minh"), None),
            ("sync-password", tap(300, TOP + 2 * 96 + 48), None),
            ("sync-password-typed", Text("sen-hong"), None),
            ("sync-signing-in", tap(300, FOOT_2), None),
            ("sync-no-such-account", Nothing, None),
            ("sync-registering", Taps(vec![(40, 90), (300, FOOT)]), None),
            ("sync-account", Nothing, None),
            ("sync-first", tap(300, FOOT_2), None),
            ("sync-sent", Nothing, None),
            ("sync-again", Taps(vec![(40, 90), (300, FOOT_2)]), None),
            ("sync-same", Nothing, None),
            ("sync-after-the-other", OtherDevice("/body/DocFragment[9]/body.0", 0.512), None),
            ("sync-choose", Taps(vec![(40, 90), (300, FOOT_2)]), None),
            ("sync-choose-shown", Nothing, None),
            ("sync-gone-there", tap(300, FOOT_2), None),
            ("sync-place-not-found", OtherDevice("/body/DocFragment[7]/body/div/p[999]/text().0", 0.734), None),
            ("home-from-there", Press(Key::Home), None),
            ("sync-not-found", Taps(vec![(150, 1165), (300, TOP + 120 + 60), (300, TOP + 3 * 96 + 48), (300, FOOT_2)]), None),
            ("sync-approximate", Nothing, None),
            ("sync-stay", tap(300, FOOT), None),
            ("sync-stayed", Nothing, None),
            ("home-for-transfer", Press(Key::Home), None),
            ("transfer-starting", Taps(vec![(150, 1165), (300, TOP + 6 * 120 + 60)]), None),
            ("transfer-ready", Nothing, None),
            ("transfer-received", Files(&[("Lục Vân Tiên.txt", 96), ("Walden.epub", 420), ("The Count of Monte Cristo, unabridged.epub", 1843)]), None),
            ("transfer-stopped", tap(300, FOOT), None),
            ("home-with-new-books", Press(Key::Home), None),
            ("fonts-installed", Taps(vec![(150, 1165), (300, TOP + 5 * 120 + 60)]), None),
            ("fonts-get", tap(500, TOP + 40), None),
            ("fonts-getting", tap(600, TOP + 80 + 50), failed(Failure::Font(FontError::Http(HttpError::Lost)))),
            ("fonts-failed", Nothing, None),
            ("fonts-get-2", Press(Key::Next), None),
        ],
    )
}

/// A picture's name, what leads there, and what becomes of the job its screen
/// announces, if not what `run` makes of it.
type Shot = (&'static str, Step, Option<Done>);

fn wifi_and_sync(dir: &Path, storage: DirStorage, steps: Vec<Shot>) -> Result<(), Box<dyn Error>> {
    // 2027-01-01 12:00 UTC.
    const UTC: u64 = 1_798_804_800;
    let mut ui = Ui::new(storage);
    introduce(&mut ui);
    ui.set_time(Some(Timestamp(UTC - 946_684_800 + 7 * 3600)));
    let mut fb = Framebuffer::new(kinda_ui::SCREEN_SIZE);
    let mut ms = 0;
    for (n, (name, step, done)) in steps.into_iter().enumerate() {
        let touches = match step {
            Step::Taps(taps) => taps,
            Step::Text(text) => {
                // Over what's there.
                let mut taps = vec![key(624, 2); 64];
                taps.extend(typed(text));
                taps.push(key(600, 3));
                taps
            }
            Step::Press(key) => {
                ui.handle(Event::Key(key));
                vec![]
            }
            Step::Nothing => vec![],
            Step::OtherDevice(progress, percentage) => {
                let path = ui.reader().ok_or("no book is open")?.book().path.clone();
                let document = docid::of_file(|offset, buf| ui.storage_mut().read_at(&path, offset, buf)).map_err(|_| "can't read the book")?;
                let place = format!(r#"{{"user":"minh","document":"{document}","progress":"{progress}","percentage":{percentage},"device":"Kobo Libra","device_id":"K"}}"#);
                let mut mock = TcpStream::connect("127.0.0.1:17200")?;
                write!(mock, "POST /test/progress HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{place}", place.len())?;
                mock.read_to_end(&mut vec![])?;
                vec![]
            }
            Step::Files(files) => {
                ui.visited();
                for &(name, kb) in files {
                    receive(&mut ui, name, kb).map_err(|why| format!("{why:?}"))?;
                }
                // Shown once it's quiet.
                ms += 5000;
                ui.tick(ms);
                vec![]
            }
        };
        for (x, y) in touches {
            ui.handle(Event::Tap(Point::new(x, y)));
        }
        if ui.net_stopping() {
            ui.net_done(Done::Stopped);
        }
        // What's due between inputs: the library, covers, a slow chapter.
        loop {
            let Ok(_) = ui.render(&mut fb);
            if ui.deadline().is_none_or(|due| due > ms) {
                break;
            }
            ui.work();
            ms += 50;
            ui.tick(ms);
        }
        std::fs::write(dir.join(format!("{n:02}-{name}.pgm")), fb.pgm())?;
        println!("{n:02}-{name}: {:?}", ui.screen());
        // Then the job that screen announced.
        if let Some(job) = ui.take_net_job() {
            if let Job::Serve { .. } = job {
                ui.serving("http://192.168.1.23/4821".into());
                continue;
            }
            if let Job::Fonts { .. } = job {
                ui.connected();
                let Ok(_) = ui.render(&mut fb);
                std::fs::write(dir.join(format!("{n:02}-{name}-connected.pgm")), fb.pgm())?;
            }
            ui.net_done(done.unwrap_or_else(|| run(&job, Some(UTC))));
            if ui.take_clock_request().is_some() {
                ui.clock_written(true);
            }
        }
    }
    Ok(())
}

/// Shift and the symbols' second page, left of the third row.
const SIDE: i32 = 60;

/// A point on the keyboard at `x` in row `row`.
const fn key(x: i32, row: i32) -> (i32, i32) {
    (x, 1214 - 410 + 16 + 44 + row * 98)
}

/// Letter `i` of row `row` (0: ten letters, 1: nine, 2: seven).
const fn letter(row: i32, i: i32) -> (i32, i32) {
    key(9 + 31 + i * 67 + [0, 33, 100][row as usize], row)
}

/// The touches that type `text`, from the small letters and back to them.
fn typed(text: &str) -> Vec<(i32, i32)> {
    const LETTERS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
    const SYMBOLS: [&str; 3] = ["1234567890", "@#$%&*-+()", "!?'\":;,"];
    let find = |rows: [&str; 3], c: char| (0..3).zip(rows).find_map(|(row, keys)| Some((row, i32::try_from(keys.find(c)?).ok()?)));
    let mut taps = vec![];
    for c in text.chars() {
        if c == '.' {
            taps.push(key(490, 3));
        } else if let Some((row, i)) = find(LETTERS, c.to_ascii_lowercase()) {
            taps.extend(c.is_ascii_uppercase().then_some(key(SIDE, 2)));
            taps.push(letter(row, i));
        } else if let Some((row, i)) = find(SYMBOLS, c) {
            // Its second row has ten keys too.
            let at = if row == 1 { key(9 + 31 + i * 67, 1) } else { letter(row, i) };
            taps.extend([key(40, 3), at, key(40, 3)]);
        } else if c == '/' {
            // On the symbols' second page, the second of four.
            taps.extend([key(40, 3), key(SIDE, 2), key(308, 1), key(40, 3)]);
        }
    }
    taps
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every font, from the real server.
    #[test]
    #[ignore = "needs the internet: cargo test -p kinda-sim -- --ignored"]
    fn every_font_comes_as_it_should_be() {
        let utc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("after 1970").as_secs();
        let dir = std::env::temp_dir().join(format!("kinda-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let mut ui = Ui::new(DirStorage::new(dir.clone()));
        for (i, offer) in (0u8..).zip(net_fonts::OFFERS) {
            assert_eq!(fonts(&mut ui, i, &[true; 4], Some(utc)), Done::Fonts, "{}", offer.name);
        }
        let families = kinda_ui::fonts::families(ui.storage_mut());
        for offer in net_fonts::OFFERS {
            assert!(kinda_ui::nav::get_fonts::is_installed(offer, &families), "{}", offer.name);
            let family = families.iter().find(|f| f.name == offer.name).expect("just seen");
            assert!(kinda_ui::reader::engine::FontEngine::load(ui.storage_mut(), family).is_ok(), "{} doesn't load", offer.name);
        }
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}
