//! Dictionaries on the card, in the StarDict format: a folder each in
//! `/dictionaries/`, where `CrossPoint` keeps them too.
//!
//! - `index`: finds a word in the sorted word lists (`.idx`, `.syn`).
//! - `dictzip`: reads packed definitions (`.dict.dz`).
//! - `words`: from a word on a page to the ones to look for.
//! - `entry`: definitions as paragraphs, `flow`: as lines and pages.
//!
//! The files come from outside, so every size in them is checked before it's
//! used, and a damaged file gives `Error::Damaged`.
//!
//! The first lookup in a dictionary reads its word lists through once
//! (`Builder`) and saves what it needs to find words quickly under
//! `/.kinda/dict/`.

mod dictzip;
pub mod entry;
pub mod flow;
mod index;
mod words;

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

use dictzip::DictZip;
use entry::Text;
use index::{MAX_SAMPLES, Sampler, Scan, Table};

use crate::{
    reader::progress::fnv,
    storage::{Storage, StorageError},
};

/// Where dictionaries are looked for, in this order, as `CrossPoint` does.
pub const ROOTS: [&str; 2] = ["/dictionaries", "/.dictionaries"];
/// The most dictionaries listed.
const MAX_INSTALLED: usize = 64;
/// The largest `.ifo` file read: they are a few lines.
const MAX_IFO: u64 = 64 << 10;
/// The most of one definition read.
const MAX_ENTRY: u32 = 64 << 10;
/// The most entries shown for one word: "Polish" and "polish", and those of
/// a word that has several.
const MAX_HITS: usize = 8;
/// The most similar words offered.
pub const MAX_SIMILAR: usize = 4;
/// How far around a missing word similar ones are looked for, in bytes of
/// the word list: about 6,000 words to each side.
const SIMILAR_REACH: u32 = 128 << 10;
/// What `Builder::step` reads: about 20 ms on the device (an estimate, from
/// the card's 5 MB/s).
const STEP_BYTES: usize = 64 << 10;

/// Why a dictionary can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Storage(StorageError),
    /// The files aren't what they should be.
    Damaged,
    /// They changed since the index was built: build it again.
    Stale,
}

impl From<StorageError> for Error {
    fn from(e: StorageError) -> Self {
        Error::Storage(e)
    }
}

/// A dictionary on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// Its folder's name.
    pub name: String,
    /// How many words it says it has.
    pub words: Option<u32>,
    /// Its files' path up to the extension.
    base: String,
    packed: bool,
}

/// What Kinda needs from an `.ifo` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Ifo {
    words: Option<u32>,
    /// The types of an entry's fields; empty if each entry has its own.
    types: String,
    /// Places in the `.dict` file take 8 bytes, not 4.
    wide: bool,
}

impl Ifo {
    fn parse(data: &[u8]) -> Self {
        let mut ifo = Self::default();
        for line in String::from_utf8_lossy(data).lines() {
            let Some((name, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match name.trim() {
                "wordcount" => ifo.words = value.parse().ok(),
                "sametypesequence" => ifo.types = value.chars().filter(char::is_ascii_alphabetic).take(16).collect(),
                "idxoffsetbits" => ifo.wide = value == "64",
                _ => {}
            }
        }
        ifo
    }

    /// The `.ifo` next to `base`. One that's missing or huge says nothing.
    fn read(storage: &mut impl Storage, base: &str) -> Result<(Self, Vec<u8>), Error> {
        let path = format!("{base}.ifo");
        let data = match storage.size(&path) {
            Ok(size) if size <= MAX_IFO => storage.read(&path)?,
            Ok(_) | Err(StorageError::NotFound) => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        Ok((Self::parse(&data), data))
    }
}

/// Whether the file at `path` is on the card.
fn exists(storage: &mut impl Storage, path: &str) -> Result<bool, StorageError> {
    match storage.size(path) {
        Ok(_) => Ok(true),
        Err(StorageError::NotFound) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The dictionaries on the card, by name. A folder without exactly one word
/// list and its definitions isn't one.
///
/// # Errors
///
/// The card's.
pub fn installed(storage: &mut impl Storage) -> Result<Vec<Installed>, StorageError> {
    let is_index = |path: &str| path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("idx"));
    let mut out: Vec<Installed> = Vec::new();
    for root in ROOTS {
        for name in storage.folders(root, MAX_INSTALLED)? {
            let lists = storage.files(&format!("{root}/{name}"), is_index, 2)?;
            let [list] = lists.as_slice() else { continue };
            // The extension is ASCII: 4 bytes.
            let base = String::from(list.get(..list.len() - 4).unwrap_or_default());
            // Plain definitions come first: they need no unpacking.
            let packed = !exists(storage, &format!("{base}.dict"))?;
            if packed && !exists(storage, &format!("{base}.dict.dz"))? || out.iter().any(|d| d.name == name) {
                continue;
            }
            let words = match Ifo::read(storage, &base) {
                Ok((ifo, _)) => ifo.words,
                Err(Error::Storage(e)) => return Err(e),
                Err(Error::Damaged | Error::Stale) => None,
            };
            // In order as they come: a sort of its own takes 6 KB of flash.
            let at = out.partition_point(|d| d.name.to_lowercase() <= name.to_lowercase());
            out.insert(at, Installed { name, words, base, packed });
        }
    }
    out.truncate(MAX_INSTALLED);
    Ok(out)
}

/// Where the definitions are.
#[derive(Debug)]
enum Data {
    Plain,
    Packed(DictZip),
}

/// An open dictionary's files, without its word lists.
#[derive(Debug)]
struct Files {
    name: String,
    base: String,
    ifo: Ifo,
    data: Data,
    /// The sizes of the `.idx` file, and of the `.syn` file if there is one.
    idx_len: u32,
    syn_len: Option<u32>,
    /// Tells these files from others of the same name.
    mark: u64,
}

impl Files {
    fn open(storage: &mut impl Storage, from: &Installed) -> Result<Self, Error> {
        let base = from.base.clone();
        let (ifo, ifo_data) = Ifo::read(storage, &base)?;
        let data = if from.packed { Data::Packed(DictZip::open(storage, &format!("{base}.dict.dz"))?) } else { Data::Plain };
        // A list of 4 GB has no place in 32 bits.
        let len = |size: u64| u32::try_from(size).map_err(|_| Error::Damaged);
        let idx_len = len(storage.size(&format!("{base}.idx"))?)?;
        let syn_len = match storage.size(&format!("{base}.syn")) {
            Ok(size) => Some(len(size)?),
            Err(StorageError::NotFound) => None,
            Err(e) => return Err(e.into()),
        };
        let mut mark = fnv1a(&ifo_data, FNV);
        for (path, len) in [(format!("{base}.idx"), Some(idx_len)), (format!("{base}.syn"), syn_len)] {
            let Some(len) = len else { continue };
            mark = fnv1a(&len.to_le_bytes(), mark);
            // Its ends: the card keeps no reliable time of a change.
            let mut end = [0; 2048];
            for at in [0, u64::from(len).saturating_sub(end.len() as u64)] {
                let read = storage.read_at(&path, at, &mut end)?;
                mark = fnv1a(end.get(..read).unwrap_or_default(), mark);
            }
        }
        Ok(Self { name: from.name.clone(), base, ifo, data, idx_len, syn_len, mark })
    }

    fn idx(&self) -> String {
        format!("{}.idx", self.base)
    }

    fn syn(&self) -> String {
        format!("{}.syn", self.base)
    }

    /// The bytes after a word in the `.idx` file.
    const fn idx_tail(&self) -> usize {
        if self.ifo.wide { 12 } else { 8 }
    }

    /// Where the saved index is.
    fn saved(&self) -> String {
        format!("/.kinda/dict/{:016x}.idx", fnv(&self.base))
    }
}

/// The bytes after a word in the `.syn` file.
const SYN_TAIL: usize = 4;

const FNV: u64 = 0xCBF2_9CE4_8422_2325;

/// FNV-1a, going on from `hash`.
fn fnv1a(data: &[u8], hash: u64) -> u64 {
    data.iter().fold(hash, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

/// The start of a saved index, with its version.
const MAGIC: &[u8; 8] = b"KDICT\0\0\x01";
/// The largest saved index: two full tables, their heads, and the rest.
const MAX_SAVED: u64 = (2 * MAX_SAMPLES * 16 + 256) as u64;

/// A dictionary words can be looked up in.
#[derive(Debug)]
pub struct Dictionary {
    files: Files,
    idx: Table,
    syn: Option<Table>,
}

/// A dictionary, or the work it needs before its first lookup.
#[derive(Debug)]
pub enum Opened {
    Ready(Box<Dictionary>),
    Build(Box<Builder>),
}

/// Opens `from`, with its saved index if that still fits its files. With
/// `fresh`, the index is built again whatever is saved.
///
/// # Errors
///
/// The card's, or the files are damaged.
pub fn open(storage: &mut impl Storage, from: &Installed, fresh: bool) -> Result<Opened, Error> {
    let files = Files::open(storage, from)?;
    if !fresh && let Some((idx, syn)) = load_index(storage, &files)? {
        return Ok(Opened::Ready(Box::new(Dictionary { files, idx, syn })));
    }
    let scan = Scan::new(&files.idx(), 0, files.idx_tail(), STEP_BYTES);
    Ok(Opened::Build(Box::new(Builder { files, idx: None, scan, sampler: Sampler::new() })))
}

/// The saved index of `files`, `None` if there's none that fits. Damaged
/// ones count as none.
fn load_index(storage: &mut impl Storage, files: &Files) -> Result<Option<(Table, Option<Table>)>, Error> {
    let path = files.saved();
    let data = match storage.size(&path) {
        Ok(size) if size <= MAX_SAVED => storage.read(&path)?,
        Ok(_) | Err(StorageError::NotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(parse_index(&data, files))
}

fn parse_index(data: &[u8], files: &Files) -> Option<(Table, Option<Table>)> {
    let (data, sum) = data.split_last_chunk::<8>()?;
    let rest = data.strip_prefix(MAGIC)?;
    let (mark, rest) = rest.split_first_chunk::<8>()?;
    if u64::from_le_bytes(*sum) != fnv1a(data, FNV) || u64::from_le_bytes(*mark) != files.mark {
        return None;
    }
    let (idx, rest) = Table::load(rest, files.idx_len)?;
    let syn = match files.syn_len {
        Some(len) => Some(Table::load(rest, len)?.0),
        None => None,
    };
    Some((idx, syn))
}

/// Reads a dictionary's word lists through, a step at a time.
#[derive(Debug)]
pub struct Builder {
    files: Files,
    /// Set once the `.idx` file is done and the `.syn` file is being read.
    idx: Option<Table>,
    scan: Scan,
    sampler: Sampler,
}

impl Builder {
    /// How many bytes there are to read in all.
    pub fn bytes(&self) -> u64 {
        u64::from(self.files.idx_len) + u64::from(self.files.syn_len.unwrap_or(0))
    }

    /// How much is read, in percent.
    pub fn percent(&self) -> u8 {
        let before = if self.idx.is_some() { u64::from(self.files.idx_len) } else { 0 };
        let done = (before + self.scan.place()).saturating_mul(100).checked_div(self.bytes()).unwrap_or(100);
        u8::try_from(done.min(100)).unwrap_or(100)
    }

    /// Reads the next `STEP_BYTES`. Gives the dictionary once all is read,
    /// and saves its index.
    ///
    /// # Errors
    ///
    /// The card's, or the files are damaged: the work is over then.
    pub fn step(mut self: Box<Self>, storage: &mut impl Storage) -> Result<Opened, Error> {
        let until = self.scan.place() + STEP_BYTES as u64;
        while self.scan.place() < until {
            if let Some(item) = self.scan.next(storage)? {
                self.sampler.push(&item)?;
                continue;
            }
            let sampler = core::mem::replace(&mut self.sampler, Sampler::new());
            match (self.idx.take(), self.files.syn_len) {
                (None, Some(_)) => {
                    self.idx = Some(sampler.finish(self.files.idx_len)?);
                    self.scan = Scan::new(&self.files.syn(), 0, SYN_TAIL, STEP_BYTES);
                    return Ok(Opened::Build(self));
                }
                (None, None) => {
                    let idx = sampler.finish(self.files.idx_len)?;
                    return Ok(Self::done(storage, self.files, idx, None));
                }
                (Some(idx), syn_len) => {
                    let syn = sampler.finish(syn_len.unwrap_or(0))?;
                    return Ok(Self::done(storage, self.files, idx, Some(syn)));
                }
            }
        }
        Ok(Opened::Build(self))
    }

    fn done(storage: &mut impl Storage, files: Files, idx: Table, syn: Option<Table>) -> Opened {
        let mut data = Vec::from(MAGIC);
        data.extend_from_slice(&files.mark.to_le_bytes());
        idx.save(&mut data);
        if let Some(syn) = &syn {
            syn.save(&mut data);
        }
        data.extend_from_slice(&fnv1a(&data, FNV).to_le_bytes());
        #[expect(clippy::let_underscore_must_use, reason = "Not fatal: the next start reads the lists again.")]
        let _ = storage.write(&files.saved(), &data);
        Opened::Ready(Box::new(Dictionary { files, idx, syn }))
    }
}

/// One entry found.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    word: String,
    offset: u64,
    len: u32,
}

/// What `Dictionary::find` has put together so far.
#[derive(Debug, Default)]
struct Shown {
    /// The first entry's word.
    title: Option<String>,
    /// The word the text goes on under: the title or the last heading.
    under: String,
    text: Text,
    /// An entry was left out because it's damaged.
    damaged: bool,
}

/// What a dictionary says about a word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Found { word: String, text: Text },
    /// Nothing, but these words are close to it.
    Similar(Vec<String>),
}

impl Dictionary {
    pub fn name(&self) -> &str {
        &self.files.name
    }

    /// Looks up the first of `words` the dictionary has, as they stand in a
    /// book: as they are, in other cases, and in the plain form of an English
    /// word. After an entry of its own that comes only for the endings of verbs
    /// and plurals ("acknowledged" shows its own entry, if there is one, and
    /// then "acknowledge"). Says which one it was; without any, words like the
    /// last.
    ///
    /// It blocks. A word that's there takes 2 to 4 card reads, one that isn't
    /// up to 12 with about 170 KB in all (`dict_bench`), for the similar words. The
    /// device logs the time ("a word looked up in N ms"); not measured yet.
    ///
    /// # Errors
    ///
    /// The card's, `Stale` if the files changed, or `Damaged` if a damaged
    /// entry was all there is.
    pub fn look_up(&self, storage: &mut impl Storage, words: &[&str]) -> Result<(usize, Answer), Error> {
        let mut damaged = false;
        for (i, raw) in words.iter().enumerate() {
            match self.find(storage, &words::clean(raw)) {
                Ok(Some(found)) => return Ok((i, found)),
                Ok(None) => {}
                Err(Error::Damaged) => damaged = true,
                Err(e @ (Error::Storage(_) | Error::Stale)) => return Err(e),
            }
        }
        if damaged {
            return Err(Error::Damaged);
        }
        let last = words::clean(words.last().copied().unwrap_or_default());
        let similar = self.similar(storage, words::without_possessive(&last))?;
        Ok((words.len().saturating_sub(1), Answer::Similar(similar)))
    }

    /// What the dictionary says about `word`, `None` if that's nothing Kinda
    /// can show (a sound or a picture). `Damaged` only if a damaged entry was
    /// all there is.
    fn find(&self, storage: &mut impl Storage, word: &str) -> Result<Option<Answer>, Error> {
        let mut hits = self.hits(storage, word)?;
        let plain = words::without_possessive(word);
        if hits.is_empty() && plain != word {
            hits = self.hits(storage, plain)?;
        }
        let mut shown = Shown::default();
        self.show(storage, &hits, &mut shown)?;
        if shown.text.is_empty() || words::may_be_inflected(plain) {
            for form in words::plain_forms(plain) {
                let mut more = match self.hits(storage, &form) {
                    Ok(more) => more,
                    Err(Error::Damaged) => {
                        shown.damaged = true;
                        break;
                    }
                    Err(e @ (Error::Storage(_) | Error::Stale)) => return Err(e),
                };
                if !more.is_empty() {
                    more.retain(|m| !hits.iter().any(|h| h.offset == m.offset));
                    // As many in all as a word may have.
                    more.truncate(MAX_HITS.saturating_sub(hits.len()));
                    self.show(storage, &more, &mut shown)?;
                    break;
                }
            }
        }
        match shown {
            Shown { title: Some(word), text, .. } if !text.is_empty() => Ok(Some(Answer::Found { word, text })),
            Shown { damaged: true, .. } => Err(Error::Damaged),
            Shown { .. } => Ok(None),
        }
    }

    /// Adds the entries `hits` to `shown`, but for damaged ones: those hide
    /// none of the others.
    fn show(&self, storage: &mut impl Storage, hits: &[Hit], shown: &mut Shown) -> Result<(), Error> {
        for hit in hits {
            if shown.text.full() {
                break;
            }
            if shown.title.is_none() {
                shown.title = Some(hit.word.clone());
                shown.under.clone_from(&hit.word);
            }
            let data = match self.read(storage, hit) {
                Ok(data) => data,
                Err(Error::Damaged) => {
                    shown.damaged = true;
                    continue;
                }
                Err(e @ (Error::Storage(_) | Error::Stale)) => return Err(e),
            };
            let text = &mut shown.text;
            // An entry in the same word goes on under the title.
            let from = text.paras.len();
            let headed = shown.under != hit.word;
            if headed {
                text.heading(&hit.word);
            }
            let headings = text.paras.len();
            text.add(&data, &self.files.ifo.types, &hit.word);
            if headed && text.paras.len() == headings {
                // Nothing to show under it.
                text.paras.truncate(from);
            } else {
                shown.under.clone_from(&hit.word);
            }
        }
        Ok(())
    }

    /// The entries of `word`, the ones in its own case first.
    fn hits(&self, storage: &mut impl Storage, word: &str) -> Result<Vec<Hit>, Error> {
        let mut hits: Vec<Hit> = Vec::new();
        if word.is_empty() {
            return Ok(hits);
        }
        let mut tried: Vec<String> = Vec::new();
        for form in words::cases(word) {
            // One search finds every case of the ASCII letters, if the list
            // is sorted without them.
            if self.idx.order == index::Order::Fold && tried.iter().any(|t| t.eq_ignore_ascii_case(&form)) {
                continue;
            }
            let mut numbers = Vec::new();
            if let Some(syn) = &self.syn {
                syn.find(storage, &self.files.syn(), SYN_TAIL, form.as_bytes(), |item| {
                    if let Some(&n) = item.tail.first_chunk() && numbers.len() < MAX_HITS {
                        numbers.push(u32::from_be_bytes(n));
                    }
                })?;
            }
            let (path, tail) = (self.files.idx(), self.files.idx_tail());
            let mut found = Vec::new();
            let mut add = |item: &index::Item<'_>| {
                if found.len() < MAX_HITS {
                    found.extend(Self::hit(item));
                }
            };
            self.idx.find(storage, &path, tail, form.as_bytes(), &mut add)?;
            // A number past the end: that synonym is damaged, not the word.
            for n in numbers.into_iter().filter(|&n| n < self.idx.count) {
                self.idx.nth(storage, &path, tail, n, &mut add)?;
            }
            for hit in found {
                if !hits.iter().any(|h| h.offset == hit.offset) {
                    hits.push(hit);
                }
            }
            tried.push(form);
        }
        // The page's own case first, else in the order found.
        let (mut own, others): (Vec<Hit>, Vec<Hit>) = hits.into_iter().partition(|h| h.word == word);
        own.extend(others);
        own.truncate(MAX_HITS);
        Ok(own)
    }

    /// The entry an item of the `.idx` file names.
    fn hit(item: &index::Item<'_>) -> Option<Hit> {
        let (offset, len) = item.tail.split_last_chunk::<4>()?;
        let offset = match offset {
            [_, _, _, _] => u64::from(u32::from_be_bytes(*offset.first_chunk()?)),
            _ => u64::from_be_bytes(*offset.first_chunk()?),
        };
        Some(Hit { word: String::from_utf8_lossy(item.word).into_owned(), offset, len: u32::from_be_bytes(*len) })
    }

    /// The definition's data, at most `MAX_ENTRY` of it.
    fn read(&self, storage: &mut impl Storage, hit: &Hit) -> Result<Vec<u8>, Error> {
        // Fits: 64 KB at most.
        let len = hit.len.min(MAX_ENTRY) as usize;
        match &self.files.data {
            Data::Packed(zip) => zip.read(storage, &format!("{}.dict.dz", self.files.base), hit.offset, len),
            // No file on a FAT card is that long. Its driver calls the place an
            // I/O error, as if the card had failed.
            Data::Plain if hit.offset > u64::from(u32::MAX) => Err(Error::Damaged),
            Data::Plain => {
                let mut data = vec![0; len];
                let read = storage.read_at(&format!("{}.dict", self.files.base), hit.offset, &mut data)?;
                if read < len { Err(Error::Damaged) } else { Ok(data) }
            }
        }
    }

    /// Words of the list that differ from `word` in a letter or two, the
    /// closest first. They start with the same letter.
    fn similar(&self, storage: &mut impl Storage, word: &str) -> Result<Vec<String>, Error> {
        let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<Vec<char>>();
        let wanted = lower(word);
        let max = if wanted.len() <= 4 { 1 } else { 2 };
        if wanted.len() < 2 {
            return Ok(Vec::new());
        }
        let mut best: Vec<(usize, String)> = Vec::new();
        // Reused for every word compared.
        let (mut last, mut letters) = (Vec::new(), Vec::new());
        self.idx.around(storage, &self.files.idx(), self.files.idx_tail(), &word.to_lowercase(), SIMILAR_REACH, |entry| {
            // A letter takes 1 to 4 bytes: this only passes over the longest.
            if entry.len() > 4 * (wanted.len() + max) || entry.contains(&b' ') {
                return;
            }
            let Ok(entry) = core::str::from_utf8(entry) else { return };
            // The word itself, with an entry Kinda can't show.
            if entry == word {
                return;
            }
            letters.clear();
            letters.extend(entry.chars().flat_map(char::to_lowercase));
            if letters == last {
                return;
            }
            if let Some(d) = words::distance(&wanted, &letters, max) {
                let at = best.partition_point(|(other, _)| *other <= d);
                if at < MAX_SIMILAR {
                    best.insert(at, (d, String::from(entry)));
                    best.truncate(MAX_SIMILAR);
                }
            }
            core::mem::swap(&mut last, &mut letters);
        })?;
        Ok(best.into_iter().map(|(_, word)| word).collect())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::storage::MemStorage;

    /// `testdata/make.py` made these.
    pub(crate) const ENGLISH: [(&str, &[u8]); 4] = [
        ("/dictionaries/English/english.ifo", include_bytes!("testdata/english/english.ifo")),
        ("/dictionaries/English/english.idx", include_bytes!("testdata/english/english.idx")),
        ("/dictionaries/English/english.syn", include_bytes!("testdata/english/english.syn")),
        ("/dictionaries/English/english.dict.dz", include_bytes!("testdata/english/english.dict.dz")),
    ];
    const VIET: [(&str, &[u8]); 3] = [
        ("/.dictionaries/Việt/viet.ifo", include_bytes!("testdata/viet/viet.ifo")),
        ("/.dictionaries/Việt/viet.idx", include_bytes!("testdata/viet/viet.idx")),
        ("/.dictionaries/Việt/viet.dict", include_bytes!("testdata/viet/viet.dict")),
    ];

    fn built(storage: &mut MemStorage, from: &Installed) -> Result<Box<Dictionary>, Error> {
        let mut opened = open(storage, from, false)?;
        loop {
            match opened {
                Opened::Ready(dictionary) => return Ok(dictionary),
                Opened::Build(builder) => opened = builder.step(storage)?,
            }
        }
    }

    fn card() -> MemStorage {
        MemStorage::with(&[&ENGLISH[..], &VIET[..]].concat())
    }

    /// The word shown and the text, or the similar words.
    fn answer(storage: &mut MemStorage, name: &str, word: &str) -> (String, String) {
        let from = installed(storage).unwrap().into_iter().find(|d| d.name == name).unwrap();
        match built(storage, &from).unwrap().look_up(storage, &[word]).unwrap().1 {
            Answer::Found { word, text } => (word, entry::tests::dump(&text)),
            Answer::Similar(words) => (String::new(), words.join(" ")),
        }
    }

    #[test]
    fn lists_what_is_installed() {
        let mut s = card();
        for (path, data) in [
            ("/dictionaries/No data/a.idx", &b""[..]),
            ("/dictionaries/Two/a.idx", b""),
            ("/dictionaries/Two/b.idx", b""),
            ("/dictionaries/Two/a.dict", b""),
            ("/dictionaries/loose.idx", b""),
            ("/dictionaries/Bare/x.idx", b""),
            ("/dictionaries/Bare/x.dict", b""),
        ] {
            s.files.insert(path.into(), data.to_vec());
        }
        let found = installed(&mut s).unwrap();
        let names: Vec<_> = found.iter().map(|d| (d.name.as_str(), d.words)).collect();
        assert_eq!(names, [("Bare", None), ("English", Some(12)), ("Việt", Some(3))]);
        assert_eq!(installed(&mut MemStorage::default()), Ok(Vec::new()));
        assert_eq!(installed(&mut MemStorage::no_card()), Err(StorageError::NoCard));
        // An empty list of words has none.
        assert_eq!(answer(&mut s, "Bare", "word"), (String::new(), String::new()));
    }

    #[test]
    fn finds_words_as_books_write_them() {
        let mut s = card();
        for (raw, word) in [
            ("“acknowledged,”", "acknowledge"),
            ("ac\u{AD}knowl\u{AD}edged", "acknowledge"),
            ("OTHER", "other"),
            ("Replied", "reply"),
            ("replies", "reply"),
            ("truth’s", "truth"),
            ("Were", "be"),
            ("nai\u{308}ve", "naïve"),
            ("well\u{2011}known", "well-known"),
        ] {
            let (shown, text) = answer(&mut s, "English", raw);
            assert_eq!(shown, word, "{raw}: {text}");
        }
        for raw in ["Đẹp", "đe\u{323}p", "SÁNG", "trời"] {
            let (shown, text) = answer(&mut s, "Việt", raw);
            assert!(text.starts_with(if raw.starts_with(['Đ', 'đ']) { "tính từ\n" } else { "danh từ\n" }), "{raw}: {shown} {text}");
        }
    }

    #[test]
    fn the_case_of_the_page_comes_first() {
        let mut s = card();
        let (shown, text) = answer(&mut s, "English", "polish");
        assert_eq!((shown.as_str(), text.as_str()), ("polish", "# verb\n>[1]To rub something until it shines.\n# Polish\n# adjective\n>[1]From Poland.\n"));
        assert_eq!(answer(&mut s, "English", "Polish").0, "Polish");
    }

    #[test]
    fn a_missing_word_gives_close_ones() {
        let mut s = card();
        assert_eq!(answer(&mut s, "English", "Bennet"), (String::new(), "benet bonnet".into()));
        assert_eq!(answer(&mut s, "English", "ackowledge").1, "acknowledge");
        for word in ["zzz", "x", "", "—", "\u{0}"] {
            assert_eq!(answer(&mut s, "English", word), (String::new(), String::new()), "{word:?}");
        }
    }

    #[test]
    fn a_bad_synonym_or_an_empty_entry_hides_nothing_else() {
        let mut s = MemStorage::with(&[
            ("/dictionaries/A/a.ifo", b"sametypesequence=h\n"),
            ("/dictionaries/A/a.idx", b"truth\0\0\0\0\0\0\0\0\x04truths\0\0\0\0\x04\0\0\0\x05"),
            ("/dictionaries/A/a.syn", b"truth\0\0\0\0\x09"),
            ("/dictionaries/A/a.dict", b"real<img>"),
        ]);
        assert_eq!(answer(&mut s, "A", "truth"), ("truth".into(), "real\n".into()), "its synonym names no entry");
        assert_eq!(answer(&mut s, "A", "truths").1, "# truth\nreal\n", "only a picture: the plain form shows under its name");
        s.files.insert("/dictionaries/A/a.dict".into(), b"<b/><img>".to_vec());
        assert_eq!(answer(&mut s, "A", "truth"), (String::new(), "truths".into()), "nothing to show counts as not found");
        assert_eq!(answer(&mut s, "A", "truths"), (String::new(), "truth".into()), "no heading alone, and not the word itself");
        let from = installed(&mut s).unwrap().swap_remove(0);
        s.files.insert("/dictionaries/A/a.dict".into(), b"real<img>".to_vec());
        let (i, found) = built(&mut s, &from).unwrap().look_up(&mut s, &["half-truth", "truth"]).unwrap();
        assert!(i == 1 && matches!(found, Answer::Found { .. }), "the first one there is");
    }

    /// A dictionary "A" of plain text. An entry without text is damaged: it
    /// lies past the end of the data.
    fn made(entries: &[(&str, Option<&str>)]) -> MemStorage {
        let (mut idx, mut dict) = (Vec::new(), Vec::new());
        for (word, text) in entries {
            let at = if text.is_some() { u32::try_from(dict.len()).unwrap() } else { 1 << 20 };
            let len = u32::try_from(text.map_or(9, str::len)).unwrap();
            idx.extend([word.as_bytes(), &[0], &at.to_be_bytes(), &len.to_be_bytes()].concat());
            dict.extend_from_slice(text.unwrap_or_default().as_bytes());
        }
        MemStorage::with(&[("/dictionaries/A/a.ifo", b"sametypesequence=m\n"), ("/dictionaries/A/a.idx", &idx), ("/dictionaries/A/a.dict", &dict)])
    }

    #[test]
    fn a_damaged_entry_hides_no_good_one() {
        let found = |word: &str, text: &str| (String::from(word), String::from(text));
        let mut s = made(&[("truth", None), ("truths", Some("own"))]);
        assert_eq!(answer(&mut s, "A", "truths"), found("truths", "own\n"), "its plain form is damaged");
        let mut s = made(&[("truth", Some("plain")), ("truths", None)]);
        assert_eq!(answer(&mut s, "A", "truths"), found("truths", "# truth\nplain\n"), "its own entry is damaged");
        let mut s = made(&[("Polish", None), ("polish", Some("rub"))]);
        assert_eq!(answer(&mut s, "A", "Polish"), found("Polish", "# polish\nrub\n"), "one of two cases is");
        let mut s = made(&[("half-truth", None), ("truth", Some("real"))]);
        let from = installed(&mut s).unwrap().swap_remove(0);
        let dictionary = built(&mut s, &from).unwrap();
        assert!(matches!(dictionary.look_up(&mut s, &["half-truth", "truth"]), Ok((1, Answer::Found { .. }))));
        assert_eq!(dictionary.look_up(&mut s, &["half-truth"]), Err(Error::Damaged), "nothing else to show");
    }

    #[test]
    fn an_own_entry_brings_only_the_plain_form_of_a_verb_or_plural() {
        let mut s = made(&[("but", Some("yet")), ("butter", Some("fat")), ("tall", Some("high")), ("turn", Some("spin")), ("turned", Some("lathe"))]);
        assert_eq!(answer(&mut s, "A", "butter").1, "fat\n");
        assert_eq!(answer(&mut s, "A", "turned").1, "lathe\n# turn\nspin\n");
        assert_eq!(answer(&mut s, "A", "taller"), ("tall".into(), "high\n".into()), "no entry of its own: any ending");
    }

    #[test]
    fn the_index_is_saved_and_follows_the_files() {
        let mut s = card();
        let from = installed(&mut s).unwrap().swap_remove(0);
        built(&mut s, &from).unwrap();
        let saved = s.files.keys().find(|p| p.starts_with("/.kinda/dict/")).unwrap().clone();
        assert!(matches!(open(&mut s, &from, false), Ok(Opened::Ready(_))), "the second start reads it");
        assert!(matches!(open(&mut s, &from, true), Ok(Opened::Build(_))));
        // Any damage, or a cut, means a new one.
        let good = s.files[&saved].clone();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0x40;
            s.files.insert(saved.clone(), bad);
            assert!(matches!(open(&mut s, &from, false), Ok(Opened::Build(_))), "byte {i}");
            s.files.insert(saved.clone(), good[..i].to_vec());
            assert!(matches!(open(&mut s, &from, false), Ok(Opened::Build(_))), "cut at {i}");
        }
        s.files.insert(saved.clone(), good);
        // Another dictionary in the same folder.
        let mut idx = s.files["/dictionaries/English/english.idx"].clone();
        idx[0] = b'b';
        s.files.insert("/dictionaries/English/english.idx".into(), idx);
        assert!(matches!(open(&mut s, &from, false), Ok(Opened::Build(_))));
        // A full card: it works, without a saved index.
        s.files.remove(&saved);
        s.fail_writes = true;
        assert!(built(&mut s, &from).is_ok());
        assert!(!s.files.contains_key(&saved));
    }

    #[test]
    fn damaged_files_never_panic() {
        let mut seed = 3u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize
        };
        let files = [&ENGLISH[..], &VIET[..]].concat();
        for round in 0..4000 {
            let mut s = card();
            let path = files[random() % files.len()].0;
            let data = s.files.get_mut(path).unwrap();
            if round % 3 == 0 {
                let len = data.len();
                data.truncate(random() % len);
            }
            for _ in 0..random() % 4 {
                let len = data.len().max(1);
                if let Some(b) = data.get_mut(random() % len) {
                    *b = (random() & 0xFF) as u8;
                }
            }
            for from in installed(&mut s).unwrap() {
                let Ok(dictionary) = built(&mut s, &from) else { continue };
                for word in ["acknowledged", "Bennet", "was", "đẹp", "truth"] {
                    // Any answer but a panic.
                    if let Ok((_, Answer::Found { text, .. })) = dictionary.look_up(&mut s, &[word]) {
                        flow::Flow::new(&text, 616).pages(300);
                    }
                }
            }
        }
    }

    #[test]
    fn huge_sizes_in_the_files_allocate_little() {
        // An entry that claims 4 GB, in a plain and a packed dictionary.
        for (base, tail) in [("/dictionaries/English/english", 1), ("/.dictionaries/Việt/viet", 0)] {
            let mut s = card();
            let idx = s.files.get_mut(&format!("{base}.idx")).unwrap();
            let nul = idx.iter().position(|&b| b == 0).unwrap();
            idx[nul + 5..nul + 9].fill(0xFF);
            let from = installed(&mut s).unwrap().swap_remove(1 - tail);
            let first = if tail == 1 { "acknowledge" } else { "sáng" };
            assert_eq!(built(&mut s, &from).unwrap().look_up(&mut s, &[first]), Err(Error::Damaged), "{base}");
        }
    }
}
