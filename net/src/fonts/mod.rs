//! Fonts to download. The list is part of the firmware, with each file's
//! address, size and SHA-256, so no server has to be trusted with what a font
//! is: a file is kept only if it's the very one `tools/font_list.py` checked.
//! They come from the fonts' own repositories, all under the SIL Open Font
//! License, over HTTPS.

mod list;

pub use list::OFFERS;

use alloc::{string::String, vec::Vec};

use sha2::{Digest as _, Sha256};

use crate::{
    http::{self, HttpError, Request},
    kosync::{Connect, ConnectError},
    server::Server,
    upload::{PIECE, Refusal, Shelf},
};

/// Where all of them are.
const HOST: &str = "raw.githubusercontent.com";
const HTTPS_PORT: u16 = 443;

/// A family.
pub struct Offer {
    /// As in the font itself.
    pub name: &'static str,
    /// Regular, italic, bold, bold italic.
    pub files: [File; 4],
    /// It has every Vietnamese letter. Without one, a Vietnamese book shows
    /// '?' in its place.
    pub vietnamese: bool,
}

pub struct File {
    path: &'static str,
    pub size: u32,
    sha256: [u8; 32],
}

impl File {
    /// "Lora-Regular.ttf".
    pub fn name(&self) -> &'static str {
        self.path.rsplit_once('/').map_or(self.path, |(_, name)| name)
    }
}

impl Offer {
    pub fn size(&self) -> u32 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// Why a font didn't come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontError {
    Connect(ConnectError),
    Http(HttpError),
    /// The server has no such file any more, or doesn't give it out.
    Status(u16),
    /// What came isn't the file it should be.
    Changed,
    /// The card didn't take it.
    Card,
}

/// Gets `files` one after the other and hands each to `shelf`. One that isn't
/// what it should be never gets to `Shelf::end`. It waits as long as the
/// connection does: the caller sets a limit.
///
/// # Errors
///
/// At the first file that doesn't come. Those before it are on the shelf.
pub async fn download(net: &mut impl Connect, files: impl IntoIterator<Item = &File>, shelf: &mut impl Shelf) -> Result<(), FontError> {
    let server = Server { secure: true, host: String::from(HOST), port: HTTPS_PORT, path: String::new() };
    for file in files {
        // Connected before the shelf is asked: that's what fails most.
        let mut connection = net.connect(&server).await.map_err(FontError::Connect)?;
        shelf.begin(file.name(), file.size.into()).await.map_err(refused)?;
        match get(&mut connection, &server, file, shelf).await {
            Ok(()) => shelf.end().await.map_err(refused)?,
            Err(e) => {
                shelf.abort().await;
                return Err(e);
            }
        }
    }
    Ok(())
}

fn refused(_: Refusal) -> FontError {
    FontError::Card
}

async fn get<S: embedded_io_async::Read + embedded_io_async::Write>(stream: &mut S, server: &Server, file: &File, shelf: &mut impl Shelf) -> Result<(), FontError> {
    let mut hash = Sha256::new();
    let mut got = 0u64;
    let mut buffer = Vec::with_capacity(PIECE);
    let (mut card, mut other) = (true, None);
    let request = Request { method: "GET", path: file.path, headers: &[("accept", "application/octet-stream")], body: None };
    let status = http::fetch(stream, server, &request, file.size.into(), async |status, _, mut data: &[u8]| {
        if status != 200 {
            // What it says instead isn't read.
            other = Some(status);
            return false;
        }
        hash.update(data);
        got += data.len() as u64;
        // Full pieces, so the card writes whole blocks.
        while !data.is_empty() {
            let (now, later) = data.split_at(data.len().min(PIECE - buffer.len()));
            buffer.extend_from_slice(now);
            data = later;
            if buffer.len() == PIECE {
                match shelf.piece(core::mem::take(&mut buffer)).await {
                    Ok(back) => buffer = back,
                    Err(_) => {
                        card = false;
                        return false;
                    }
                }
                buffer.clear();
            }
        }
        true
    })
    .await;
    match status {
        Ok(200) => {}
        Ok(status) => return Err(FontError::Status(status)),
        Err(HttpError::Refused) => return Err(other.filter(|_| card).map_or(FontError::Card, FontError::Status)),
        // Larger than it should be.
        Err(HttpError::TooBig) => return Err(FontError::Changed),
        Err(e) => return Err(FontError::Http(e)),
    }
    if got != u64::from(file.size) || <[u8; 32]>::from(hash.finalize()) != file.sha256 {
        return Err(FontError::Changed);
    }
    if !buffer.is_empty() {
        shelf.piece(buffer).await.map_err(refused)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::testing::{Script, block_on};

    /// Answers each connection with the next of `answers`.
    struct Answers(Vec<Vec<u8>>);

    impl Connect for Answers {
        type Connection<'c> = Script;

        async fn connect(&mut self, server: &Server) -> Result<Script, ConnectError> {
            assert!(server.secure && server.host == HOST, "never in the open");
            if self.0.is_empty() { Err(ConnectError::Refused) } else { Ok(Script::new(&self.0.remove(0), 1460)) }
        }
    }

    #[derive(Default)]
    struct Card {
        files: Vec<(String, Vec<u8>)>,
        open: Option<(String, Vec<u8>)>,
        full: bool,
    }

    impl Shelf for Card {
        async fn begin(&mut self, name: &str, _: u64) -> Result<(), Refusal> {
            assert!(self.open.replace((name.into(), vec![])).is_none());
            Ok(())
        }

        async fn piece(&mut self, piece: Vec<u8>) -> Result<Vec<u8>, Refusal> {
            if self.full {
                return Err(Refusal::Card);
            }
            self.open.as_mut().unwrap().1.extend_from_slice(&piece);
            Ok(piece)
        }

        async fn end(&mut self) -> Result<(), Refusal> {
            self.files.extend(self.open.take());
            Ok(())
        }

        async fn abort(&mut self) {
            self.open = None;
        }
    }

    fn file(path: &'static str, data: &[u8]) -> File {
        File { path, size: data.len() as u32, sha256: Sha256::digest(data).into() }
    }

    fn answer(status: &str, body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), body].concat()
    }

    fn got(files: &[File], answers: Vec<Vec<u8>>, card: &mut Card) -> Result<(), FontError> {
        let result = block_on(download(&mut Answers(answers), files, card));
        assert!(card.open.is_none() || result == Ok(()), "nothing half done stays");
        result
    }

    #[test]
    fn whole_files_land_on_the_card() {
        let (a, b) = ((0..50_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>(), vec![7; PIECE]);
        let mut card = Card::default();
        assert_eq!(got(&[file("/x/A.ttf", &a), file("/x/B.ttf", &b)], vec![answer("200 OK", &a), answer("200 OK", &b)], &mut card), Ok(()));
        assert!(card.files == [("A.ttf".into(), a), ("B.ttf".into(), b)]);
    }

    #[test]
    fn what_isnt_the_file_is_never_kept() {
        let data = vec![5; 40_000];
        let (mut other, longer, shorter) = (data.clone(), vec![5; 40_001], vec![5; 39_999]);
        other[39_999] ^= 1;
        let chunked = [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9c41\r\n".to_vec(), longer.clone(), b"\r\n0\r\n\r\n".to_vec()].concat();
        let mut cut = answer("200 OK", &data);
        cut.truncate(20_000);
        for (answers, error) in [
            (vec![answer("200 OK", &other)], FontError::Changed),
            (vec![answer("200 OK", &longer)], FontError::Changed),
            (vec![chunked], FontError::Changed),
            (vec![answer("200 OK", &shorter)], FontError::Changed),
            (vec![answer("404 Not Found", b"404: Not Found")], FontError::Status(404)),
            (vec![answer("302 Found", b"")], FontError::Status(302)),
            (vec![answer("500 Oh", b"no")], FontError::Status(500)),
            (vec![cut], FontError::Http(HttpError::Lost)),
            (vec![b"<html>".to_vec()], FontError::Http(HttpError::Lost)),
            (vec![], FontError::Connect(ConnectError::Refused)),
        ] {
            let mut card = Card::default();
            assert_eq!(got(&[file("/x/A.ttf", &data)], answers, &mut card), Err(error));
            assert!(card.files.is_empty() && card.open.is_none(), "{error:?}");
        }
        let mut card = Card { full: true, ..Card::default() };
        assert_eq!(got(&[file("/x/A.ttf", &data)], vec![answer("200 OK", &data)], &mut card), Err(FontError::Card));
        // The first stays when the second doesn't come.
        let mut card = Card::default();
        assert!(got(&[file("/x/A.ttf", &data), file("/x/B.ttf", &data)], vec![answer("200 OK", &data)], &mut card).is_err());
        assert_eq!(card.files.len(), 1);
    }

    #[test]
    fn the_list_holds_what_kinda_can_take() {
        let mut names = HashSet::new();
        for offer in OFFERS {
            // `fonts::FAMILY_BUDGET` in kinda-ui.
            assert!(offer.size() <= 6 << 20, "{}", offer.name);
            for file in &offer.files {
                assert!(names.insert(file.name()), "{}", file.name());
                // At a fixed commit, which a moved branch can't change.
                let commit = file.path.split('/').nth(3).unwrap();
                assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()), "{}", file.path);
                assert!(file.path.ends_with(".ttf") && file.path.bytes().all(|b| b.is_ascii_graphic() && b != b'%'));
            }
        }
    }
}
