//! Looking words up as the reader does, with what each lookup reads from the
//! card: on the device the card takes most of the time, so the reads say more
//! than this machine's milliseconds.
//!
//! ```text
//! cargo run -p kinda-ui --release --example dict_bench -- CARD_DIR|--made-up [WORDS...]
//! ```
//!
//! `--made-up` uses a dictionary of 140,000 invented words, the size of an
//! English one, and needs no card.

#[path = "../../sim/src/storage.rs"]
mod storage;

use std::{error::Error, path::PathBuf, time::Instant};

use kinda_ui::{
    dict::{self, Answer, Opened, flow::Flow},
    storage::{Storage, StorageError},
};
use storage::DirStorage;

/// Counts the reads.
struct Counted {
    card: DirStorage,
    reads: usize,
    bytes: usize,
}

impl Counted {
    /// The reads and KB since the last call.
    fn take(&mut self) -> String {
        let text = format!("{} reads, {} KB", self.reads, self.bytes.div_ceil(1024));
        (self.reads, self.bytes) = (0, 0);
        text
    }
}

impl Storage for Counted {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        self.card.books()
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        self.card.fonts()
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        self.card.files(dir, keep, max)
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        self.card.folders(dir, max)
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        self.card.remove(path)
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        self.card.size(path)
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        let read = self.card.read_at(path, offset, buf)?;
        self.reads += 1;
        self.bytes += read;
        Ok(read)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        self.card.write(path, data)
    }
}

/// Writes the made-up dictionary, and gives its card.
fn made_up() -> std::io::Result<PathBuf> {
    let card = std::env::temp_dir().join(format!("kinda-dict-bench-{}", std::process::id()));
    let folder = card.join("dictionaries/Made up");
    std::fs::create_dir_all(&folder)?;
    let syllables = ["ba", "ce", "di", "fo", "gu", "ha", "ke", "li", "mo", "nu", "pa", "re", "si", "to", "vu", "wa", "ye", "zi"];
    let mut words: Vec<String> = (0..140_000usize).map(|i| [i % 18, i / 18 % 18, i / 324 % 18, i / 5832 % 18, i / 104_976].map(|s| syllables[s]).concat()).collect();
    words.sort();
    let (mut idx, mut data) = (Vec::new(), String::new());
    for word in &words {
        let from = data.len();
        data.push_str(&format!("[n]\n1. an invented word, {word}, with a definition of the usual length (synonyms: none)\n   \"nobody ever said {word}\"\n"));
        idx.extend_from_slice(word.as_bytes());
        idx.push(0);
        for n in [from, data.len() - from] {
            idx.extend_from_slice(&u32::try_from(n).map_err(std::io::Error::other)?.to_be_bytes());
        }
    }
    std::fs::write(folder.join("m.idx"), idx)?;
    std::fs::write(folder.join("m.dict"), data)?;
    std::fs::write(folder.join("m.ifo"), format!("StarDict's dict ifo file\nwordcount={}\nsametypesequence=m\n", words.len()))?;
    Ok(card)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let card = args.next().ok_or("name a card folder, or --made-up")?;
    let is_made_up = card == "--made-up";
    let card = if is_made_up { made_up()? } else { PathBuf::from(card) };
    let mut words: Vec<String> = args.collect();
    if words.is_empty() {
        let defaults = if is_made_up { ["basidifoba", "zitonurece", "walking", "momomomoci"] } else { ["acknowledged", "went", "truth", "Bennet"] };
        words.extend(defaults.map(String::from));
    }
    let mut s = Counted { card: DirStorage::new(card.clone()), reads: 0, bytes: 0 };
    let result = bench(&mut s, &words);
    if is_made_up {
        std::fs::remove_dir_all(card)?;
    }
    result
}

fn bench(s: &mut Counted, words: &[String]) -> Result<(), Box<dyn Error>> {
    let list = dict::installed(s).map_err(|e| format!("{e:?}"))?;
    let from = list.first().ok_or("no dictionary in /dictionaries")?;
    println!("{}, {:?} words; listed with {}", from.name, from.words, s.take());
    let start = Instant::now();
    let mut opened = dict::open(s, from, true).map_err(|e| format!("{e:?}"))?;
    let mut steps = 0;
    while let Opened::Build(builder) = opened {
        steps += 1;
        opened = builder.step(s).map_err(|e| format!("{e:?}"))?;
    }
    println!("index built in {steps} steps, {:.1} ms; {}", start.elapsed().as_secs_f64() * 1e3, s.take());
    let start = Instant::now();
    let Opened::Ready(dictionary) = dict::open(s, from, false).map_err(|e| format!("{e:?}"))? else { return Err("the saved index doesn't fit".into()) };
    println!("opened with the saved index in {:.2} ms; {}", start.elapsed().as_secs_f64() * 1e3, s.take());
    for word in words {
        let start = Instant::now();
        let (_, answer) = dictionary.look_up(s, &[word.as_str()]).map_err(|e| format!("{word}: {e:?}"))?;
        let looked_up = start.elapsed();
        let shown = match &answer {
            Answer::Found { word, text } => format!("{word}, {} lines", Flow::new(text, 616).lines.len()),
            Answer::Similar(words) => format!("not found, similar: {words:?}"),
        };
        println!("{word}: {shown}; looked up in {:.2} ms, laid out in {:.2} ms; {}", looked_up.as_secs_f64() * 1e3, (start.elapsed() - looked_up).as_secs_f64() * 1e3, s.take());
    }
    Ok(())
}
