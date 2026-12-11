use alloc::{format, string::String, vec, vec::Vec};

use super::*;
use crate::storage::MemStorage;

const EPUB2: &[u8] = include_bytes!("../reader/testdata/cover2.epub");
const TINY3: &[u8] = include_bytes!("../reader/testdata/tiny3.epub");

fn card() -> MemStorage {
    MemStorage::with(&[
        ("/Novels/b.epub", TINY3),
        ("/Novels/zeta.txt", b"z"),
        ("/Classics/a.epub", EPUB2),
        ("/alpha.txt", b"a"),
    ])
}

fn titles(library: &Library) -> Vec<&str> {
    library.shown().iter().filter_map(|&i| library.book(i)).map(|b| b.title.as_str()).collect()
}

fn index_all(library: &mut Library, s: &mut MemStorage) -> usize {
    let mut steps = 0;
    while library.indexing().is_some() {
        library.index_step(s);
        steps += 1;
    }
    steps
}

#[test]
fn books_show_their_file_name_until_indexed_then_their_title() {
    let mut s = card();
    let mut library = Library::scan(&mut s, Vec::new()).unwrap();
    assert_eq!(library.indexing(), Some((0, 4)));
    assert!(titles(&library).contains(&"b"));
    assert_eq!(index_all(&mut library, &mut s), 4, "a book a step");
    // Every indexed size is cached: a page turn or going home only reads them.
    for (w, h) in [THUMB, TILE, ROW_COVER] {
        assert!(cover::cached(&mut s, "/Classics/a.epub", w, h, Fit::Crop).unwrap().is_some());
    }
    assert_eq!(cover::cached(&mut s, "/Novels/zeta.txt", THUMB.0, THUMB.1, Fit::Crop), Err(CoverError::NoCover));
    assert_eq!(library.indexing(), None);
    let b = library.book(library.find("/Novels/b.epub").unwrap()).unwrap();
    assert_eq!((b.title.as_str(), b.author.as_str(), b.size), ("Tiếng Việt & Friends", "Kinda Tests", TINY3.len() as u64));
    // The index is saved: a new scan knows every book.
    assert_eq!(Library::scan(&mut s, Vec::new()).unwrap().indexing(), None);
}

#[test]
fn sorts_by_recent_title_and_author_and_filters_by_folder() {
    let mut s = card();
    let mut library = Library::scan(&mut s, Vec::new()).unwrap();
    index_all(&mut library, &mut s);
    library.set_recent(vec![String::from("/alpha.txt"), String::from("/Novels/zeta.txt")]);
    assert_eq!(titles(&library).first().copied(), Some("alpha"));
    assert_eq!(titles(&library).get(1).copied(), Some("zeta"));
    library.sort = Sort::Title;
    library.resort();
    let sorted = titles(&library);
    let mut expected = sorted.clone();
    expected.sort_by(|a, b| cmp_text(a, b));
    assert_eq!(sorted, expected);
    // By author: books without one go last.
    library.sort = Sort::Author;
    library.resort();
    let first = library.book(library.shown()[0]).unwrap();
    assert!(!first.author.is_empty());
    assert!(library.book(*library.shown().last().unwrap()).unwrap().author.is_empty());

    assert_eq!(library.folders(), ["Classics", "Novels"]);
    library.folder = Some(1);
    library.resort();
    assert_eq!(library.shown().len(), 2);
    assert!(library.shown().iter().all(|&i| library.book(i).unwrap().folder() == "Novels"));
}

#[test]
fn pages_split_the_list_by_view() {
    let files: Vec<(String, Vec<u8>)> = (0..20).map(|i| (format!("/b{i:02}.txt"), vec![b'x'])).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    let mut s = MemStorage::with(&refs);
    let mut library = Library::scan(&mut s, Vec::new()).unwrap();
    assert_eq!((library.pages(), library.page(0).len(), library.page(2).len()), (3, 8, 4));
    assert_eq!(library.page(99), library.page(2), "past the end is the last page");
    library.view = View::Grid;
    assert_eq!((library.pages(), library.page(3).len()), (4, 2));
    library.remove(&mut s, 0);
    assert_eq!(library.len(), 19);
}

#[test]
fn a_damaged_index_or_book_is_read_again_not_fatal() {
    let mut s = card();
    s.files.insert(String::from(INDEX), b"{not json".to_vec());
    s.files.insert(String::from("/bad.epub"), b"PK garbage".to_vec());
    let mut library = Library::scan(&mut s, Vec::new()).unwrap();
    index_all(&mut library, &mut s);
    let bad = library.book(library.find("/bad.epub").unwrap()).unwrap();
    assert_eq!((bad.title.as_str(), bad.author.as_str()), ("bad", ""));
    assert!(Library::scan(&mut crate::storage::NoCard, Vec::new()).is_err());
}

#[test]
fn folders_are_the_top_level_and_capped() {
    assert_eq!(folder_of("/Novels/a/b.epub"), "Novels");
    assert_eq!(folder_of("/a.epub"), "");
    let files: Vec<(String, Vec<u8>)> = (0..MAX_FOLDERS + 3).map(|i| (format!("/f{i:02}/a.txt"), vec![b'x'])).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    let library = Library::scan(&mut MemStorage::with(&refs), Vec::new()).unwrap();
    assert_eq!(library.folders().len(), MAX_FOLDERS);
}

#[test]
fn last_read_reads_like_a_person_would_say_it() {
    let day = |d: u64, h: u64, m: u64| Timestamp(d * Timestamp::DAY + h * 3600 + m * 60);
    assert_eq!(civil(0), (2000, 1, 1));
    assert_eq!(civil(59), (2000, 2, 29));
    assert_eq!(civil(60), (2000, 3, 1));
    assert_eq!(civil(9839), (2026, 12, 9));
    assert_eq!(civil(36_524), (2099, 12, 31));
    assert_eq!(when(day(9839, 14, 5), Some(day(9839, 20, 0))).as_str(), "Today, 14:05");
    assert_eq!(when(day(9838, 9, 30), Some(day(9839, 8, 0))).as_str(), "Yesterday, 09:30");
    assert_eq!(when(day(9832, 9, 30), Some(day(9839, 8, 0))).as_str(), "2 Dec 2026");
    assert_eq!(when(day(9839, 9, 30), None).as_str(), "9 Dec 2026");
}

#[test]
fn an_oversized_index_is_ignored_and_long_text_is_cut() {
    let mut s = card();
    s.files.insert(String::from(INDEX), vec![b' '; usize::try_from(MAX_INDEX_BYTES).unwrap() + 1]);
    let library = Library::scan(&mut s, Vec::new()).unwrap();
    assert_eq!(library.indexing(), Some((0, 4)), "read again, not loaded");
    // Truncated JSON: also read again.
    s.files.insert(String::from(INDEX), br#"[{"path":"/alpha.txt","title":"A","aut"#.to_vec());
    assert_eq!(Library::scan(&mut s, Vec::new()).unwrap().indexing(), Some((0, 4)));
    let long = "Tiếng ".repeat(100);
    let short = cut(&long);
    assert!(short.len() <= MAX_TEXT && long.starts_with(&short) && !short.is_empty());
    assert_eq!(cut("short"), "short");
}

#[test]
fn deleting_the_last_book_of_a_folder_drops_the_folder() {
    let mut s = card();
    let mut library = Library::scan(&mut s, Vec::new()).unwrap();
    library.folder = Some(0);
    library.resort();
    let classics = library.find("/Classics/a.epub").unwrap();
    library.remove(&mut s, classics);
    assert_eq!((library.folders(), library.folder), (&[String::from("Novels")][..], None));
}

#[test]
fn a_new_run_counts_from_zero() {
    let mut s = card();
    let mut library = Library::scan(&mut s, Vec::new()).unwrap();
    index_all(&mut library, &mut s);
    library.requeue(0);
    library.requeue(1);
    assert_eq!(library.indexing(), Some((0, 2)));
    library.index_step(&mut s);
    assert_eq!(library.indexing(), Some((1, 2)));
}

/// A library of `n` text books, `/b00.txt` up, and the paths of the first
/// ones in `recent`, most recent first.
fn of(n: usize, recent: &[usize]) -> (Library, Vec<String>) {
    let mut s = MemStorage::with(&[]);
    for i in 0..n {
        s.files.insert(format!("/b{i:02}.txt"), vec![b'x']);
    }
    let recent: Vec<String> = recent.iter().map(|i| format!("/b{i:02}.txt")).collect();
    (Library::scan(&mut s, Vec::new()).unwrap(), recent)
}

fn row_titles(library: &Library, row: &HomeRow) -> Vec<String> {
    row.books.iter().filter_map(|&i| library.book(i)).map(|b| b.title.clone()).collect()
}

#[test]
fn home_row_fills_five_slots_and_counts_the_rest_on_the_tile() {
    // (books on the card, titles in the row, the tile's count; 0 is no tile)
    let cases: [(usize, &[&str], usize); 6] = [
        (0, &[], 0),
        (1, &["b00"], 0),
        (5, &["b00", "b01", "b02", "b03", "b04"], 0),
        (6, &["b00", "b01", "b02", "b03"], 2),
        (7, &["b00", "b01", "b02", "b03"], 3),
        (250, &["b00", "b01", "b02", "b03"], 246),
    ];
    for (n, titles, more) in cases {
        let (library, recent) = of(n, &[]);
        let row = library.home_row(&recent, None);
        assert_eq!((row_titles(&library, &row), row.more), (titles.iter().map(|t| String::from(*t)).collect(), more), "{n} books");
        assert!(row.books.len() <= ROW_SLOTS);
        // Every book is in the row or counted on the tile.
        assert_eq!(row.books.len() + row.more, n);
    }
}

#[test]
fn home_row_leaves_out_the_current_book_and_puts_recent_ones_first() {
    // Six books, one under Continue reading: the other five fit, no tile.
    let (library, recent) = of(6, &[3, 5]);
    let row = library.home_row(&recent, Some("/b03.txt"));
    assert_eq!((row_titles(&library, &row), row.more), (vec![String::from("b05"), "b00".into(), "b01".into(), "b02".into(), "b04".into()], 0));
    // Seven: four in the row, the current one above it, two on the tile.
    let (library, recent) = of(7, &[3, 5]);
    let row = library.home_row(&recent, Some("/b03.txt"));
    assert_eq!((row_titles(&library, &row), row.more), (vec![String::from("b05"), "b00".into(), "b01".into(), "b02".into()], 2));
    // A current book the card no longer has counts for nothing.
    let (library, recent) = of(5, &[]);
    let row = library.home_row(&recent, Some("/gone.txt"));
    assert_eq!((row.books.len(), row.more), (5, 0));
}
