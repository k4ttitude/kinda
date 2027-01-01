//! Every UI string in one place, so a Vietnamese table can be added later.

mod net;

pub use net::*;

pub const SETTINGS: &str = "Settings";
/// What's in each settings group, in the order of the list. About's line is
/// the version.
pub const SETTINGS_SUMMARIES: [&str; 7] = [
    "Page refresh, frontlight, clock",
    "Typography, status bar, dictionary, sync",
    "Tap areas and keys",
    "Sleep and lock screen",
    "Connect to a network",
    "Installed fonts and downloads",
    "Send books from a phone or computer",
];
pub const PAGE: &str = "Page";
pub const OF: &str = "of";
pub const KINDA: &str = "Kinda";

// Home
pub const CONTINUE_READING: &str = "Continue reading";
pub const READING_WEEKS: &str = "Reading, last 18 weeks";
pub const LIBRARY: &str = "Library";
pub const MORE: &str = "more";
pub const LESS: &str = "Less";
pub const MORE_LEGEND: &str = "More";
pub const FILES: &str = "Files";
pub const FILE_BROWSER: &str = "File browser";
pub const FILE_BROWSER_SUB: &str = "Every file and folder on the SD card";
pub const USB_DRIVE: &str = "USB drive";
pub const USB_DRIVE_SUB: &str = "Open the SD card on a computer";
pub const FILE_TRANSFER: &str = "File transfer";

// Settings
pub const DISPLAY: &str = "Display";
pub const READER_DEFAULTS: &str = "Reader defaults";
pub const CONTROLS: &str = "Controls";
pub const POWER: &str = "Power";
pub const WIFI: &str = "Wi-Fi";
pub const FONTS: &str = "Fonts";
pub const ABOUT: &str = "About";
pub const FIRMWARE: &str = "Firmware";
pub const DEVICE: &str = "Device";
/// The board the firmware runs on (`fw/`); the sim draws the same panel.
pub const DEVICE_NAME: &str = "Metalio E-Ink 4 Plus";
pub const TYPOGRAPHY: &str = "Typography";
pub const STATUS_BAR: &str = "Status bar";

// Status bar settings (`10-statusbar*.html`)
pub const TOP_BAR: &str = "Top bar";
pub const BOTTOM_BAR: &str = "Bottom bar";
pub const SHOW_BAR: &str = "Show";
pub const TEXT_SIZE: &str = "Text size";
pub const SIZES: [&str; 3] = ["S", "M", "L"];
pub const SEPARATORS: &str = "Separators";
pub const LEFT: &str = "Left";
pub const CENTER: &str = "Center";
pub const RIGHT: &str = "Right";
pub const TOP_LEFT: &str = "Top left";
pub const TOP_CENTER: &str = "Top center";
pub const TOP_RIGHT: &str = "Top right";
pub const BOTTOM_LEFT: &str = "Bottom left";
pub const BOTTOM_CENTER: &str = "Bottom center";
pub const BOTTOM_RIGHT: &str = "Bottom right";
/// A slot with no items.
pub const NONE: &str = "None";
pub const ADD_ITEM: &str = "Add item";
/// The count is `statusbar::MAX_SLOT_ITEMS`.
pub const SLOT_FULL_NOTE: &str = "A slot holds up to 7 items.";
pub const MOVE_LEFT: &str = "Move left";
pub const MOVE_RIGHT: &str = "Move right";
pub const ALREADY_FIRST: &str = "Already first";
pub const ALREADY_LAST: &str = "Already last";
pub const REMOVE: &str = "Remove";
pub const THICKNESS: &str = "Thickness";
pub const THICKNESSES: [&str; 3] = ["Thin", "Normal", "Thick"];
pub const MAX_WIDTH: &str = "Max width";
pub const MAX_WIDTH_NOTE: &str = "The widest the bar gets, as a share of its slot.";
pub const TRACK: &str = "Track";
pub const TRACK_NOTE: &str = "The track shows the unread part of the bar in gray.";
pub const ITEM_CLOCK: &str = "Clock";
pub const ITEM_DATE: &str = "Date";
pub const ITEM_BATTERY: &str = "Battery icon and %";
pub const ITEM_BATTERY_ICON: &str = "Battery icon";
pub const ITEM_BATTERY_PERCENT: &str = "Battery %";
pub const ITEM_BOOK_TITLE: &str = "Book title";
pub const ITEM_CHAPTER_TITLE: &str = "Chapter title";
pub const ITEM_PAGE_IN_CHAPTER: &str = "Page in chapter";
pub const ITEM_PAGE: &str = "Page in book";
pub const ITEM_BOOK_PERCENT: &str = "Book %";
pub const ITEM_CHAPTER_PERCENT: &str = "Chapter %";
pub const ITEM_CHAPTER_TIME_LEFT: &str = "Time left in chapter";
pub const ITEM_BOOK_TIME_LEFT: &str = "Time left in book";
pub const ITEM_PROGRESS_BAR: &str = "Progress bar";

// Typography (`09-typography*`) and the font list
pub const TYPOGRAPHY_TABS: [&str; 3] = ["Style", "Layout", "Features"];
pub const FONT: &str = "Font";
pub const SIZE: &str = "Size";
pub const LINE_SPACING: &str = "Line spacing";
pub const LETTER_SPACING: &str = "Letter spacing";
pub const ALIGNMENT: &str = "Alignment";
pub const ALIGNMENTS: [&str; 2] = ["Left", "Justified"];
pub const ANTI_ALIASING: &str = "Anti-aliasing";
pub const TEXT_DARKNESS: &str = "Text darkness";
pub const HYPHENATION: &str = "Hyphenation";
pub const TEXT_WEIGHT: &str = "Text weight";
/// The fonts a book embeds, used instead of the reader font when on.
pub const BOOK_FONTS: &str = "Book fonts";
pub const FOCUS_READING: &str = "Focus reading";
pub const HINTING: &str = "Hinting";
pub const HINTINGS: [&str; 3] = ["Off", "Light", "Full"];
pub const PERCENT_SIGN: &str = "%";
pub const PARAGRAPH_SPACING: &str = "Paragraph spacing";
pub const FIRST_LINE_INDENT: &str = "First-line indent";
pub const TOP_MARGIN: &str = "Top margin";
pub const BOTTOM_MARGIN: &str = "Bottom margin";
pub const LEFT_MARGIN: &str = "Left margin";
pub const RIGHT_MARGIN: &str = "Right margin";
pub const PX: &str = "px";
pub const EM: &str = "em";
/// The typography preview, with soft hyphens where the mockup has them, in
/// two paragraphs so the indent and paragraph spacing show: the one-line
/// Vietnamese one first, so the second starts within the preview box.
pub const PREVIEW_PARAGRAPHS: [&str; 2] = [
    "Tiếng Việt có dấu: ệ, ẫ, ở, ựa.",
    "It is a truth universally ac\u{AD}knowl\u{AD}edged, that a single man in pos\u{AD}ses\u{AD}sion of a good fortune, must be in want of a wife.",
];
pub const LINES: &str = "lines";
pub const STYLES: &str = "styles";
pub const BUILT_IN: &str = "Built in";
/// After a font's other facts.
pub const FONT_NO_VIETNAMESE: &str = " · No Vietnamese";
pub const FONT_FAILED: &str = "This font didn't load. The file may be damaged, too large, or not a TTF or OTF font.";
pub const CANT_LOAD_FONT: &str = "Can't load this font";

// Reader and library
pub const NO_BOOKS: &str = "No books yet";
pub const NO_BOOKS_HINT: &str = "Copy .epub or .txt files to the SD card.";
/// Home's library row when the only book is the one being read.
pub const NO_OTHER_BOOKS: &str = "No other books";
pub const NO_OTHER_BOOKS_HINT: &str = "Copy more .epub or .txt files to the SD card.";
/// Home before any book has been opened (`03-home-no-book.html`).
pub const PICK_A_BOOK: &str = "Pick a book to start";
pub const PICK_A_BOOK_HINT: &str = "Your progress and reading time show up here once you open one.";
pub const OPEN_LIBRARY: &str = "Open library";
pub const NO_CARD_TITLE: &str = "No SD card";
pub const NO_CARD: &str = "Kinda can't read the SD card. Check that it's inserted and formatted as FAT32.";
pub const CARD_OUT: &str = "The SD card is out";
pub const CARD_ERROR: &str = "The SD card gave an error. Take it out, put it back, and try again.";
pub const BOOK_MISSING: &str = "This book isn't on the SD card anymore.";
pub const BOOK_TOO_BIG: &str = "This book is too large for Kinda to open.";
pub const CANT_OPEN: &str = "Can't open this book";
pub const SD_CARD: &str = "SD card";

// Reader menu, go to, contents
pub const CONTENTS: &str = "Contents";
pub const NO_CONTENTS: &str = "No contents";
pub const NO_CONTENTS_HINT: &str = "This book has no table of contents. Go to in the reader menu still jumps by chapter or percent.";
pub const READING: &str = "Reading";
pub const GO_TO: &str = "Go to";
pub const CHAPTER: &str = "Chapter";
pub const PERCENT: &str = "Percent";
pub const CANCEL: &str = "Cancel";
pub const GO: &str = "Go";
pub const IS_IN: &str = "is in";
pub const NO_BOOK_OPEN: &str = "No book is open. Pick one in the library.";

// Stubs: what each screen still to come will do. Milestone and exercise
// names stay out of these: users read them.
pub const COMING_SOON: &str = "Coming soon";
pub const READER: &str = "Reader";
pub const READING_STATS: &str = "Reading stats";
pub const READ_TODAY: &str = "today";
pub const PAGES_TODAY: &str = "pages today";
pub const DAILY_GOAL: &str = "Daily goal";
pub const LAST_7_DAYS: &str = "Last 7 days, minutes per day";
pub const TOTALS: &str = "Totals";
pub const READ_IN_TOTAL: &str = "read in total";
pub const BOOKS_FINISHED: &str = "books finished";
pub const CURRENT_STREAK: &str = "current streak";
pub const ACTIVE_DAYS: &str = "active days this month";
pub const PER_BOOK: &str = "Per book";
pub const NO_CLOCK_TITLE: &str = "The clock isn't set";
pub const NO_CLOCK_STATS: &str = "Kinda counts pages without it, but no minutes or days. Tap here to set the date and time.";
/// A history over the size Kinda reads.
pub const STATS_TOO_BIG: &str = "The file .kinda/stats/history.json on the SD card is too big to be Kinda's. Rename or delete it to start again.";
pub const FINISHED: &str = "Finished";
pub const HOURS: &str = "h";
pub const PAGES_PER_HOUR: &str = "pages/h";
pub const LEFT_OF_BOOK: &str = "left";
pub const PAGE_COUNT: [&str; 2] = ["page", "pages"];
/// Single letters for the days, Monday first.
pub const DAY_LETTERS: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];
/// "1 day", "6 days", and so on.
pub const DAY_COUNT: [&str; 2] = ["day", "days"];
pub const SESSION_COUNT: [&str; 2] = ["session", "sessions"];
// USB drive (`20-usb-*.html`)
pub const USB_WAITING: &str = "Connect to a computer";
pub const USB_WAITING_BODY: &str = "Plug the USB cable into a computer. The SD card shows up there as a disk.";
pub const USB_CONNECTED: &str = "Connected";
pub const USB_CONNECTED_BODY: &str = "Copy books and other files on your computer. When you're done, eject the disk there before you unplug the cable or tap Stop.";
pub const USB_STOP: &str = "Stop";
pub const USB_EJECTED: &str = "Ejected";
pub const USB_EJECTED_BODY: &str = "You can unplug the cable. Kinda restarts to show your files.";
pub const USB_CLOSING: &str = "Reading the SD card";
pub const USB_CLOSING_BODY: &str = "Kinda restarts to show your files.";
pub const USB_NO_CARD_BODY: &str = "Put an SD card in. Kinda finds it by itself and shows its books.";
pub const USB_FAILED: &str = "The USB drive stopped";
pub const USB_FAILED_BODY: &str = "The SD card gave an error or was taken out. Put it back in and Kinda restarts, or go back to restart now.";

pub const STUB_FILE_BROWSER: &str = "The file browser will list every file and folder on the SD card.";
pub const STUB_TYPOGRAPHY_OPTION: &str = "Focus reading will be a setting on this panel.";
pub const RULED_LINES: &str = "Ruled Lines";
pub const RULE_STYLE: &str = "Style";
pub const RULE_STYLES: [&str; 3] = ["Solid", "Dashed", "Dotted"];
pub const RULE_THICKNESS: &str = "Thickness";
pub const RULE_THICKNESSES: [&str; 3] = ["1 px", "2 px", "3 px"];
pub const RULE_DARKNESS: &str = "Darkness";
pub const RULE_DARKNESSES: [&str; 3] = ["Black", "Dark", "Light"];
/// Keep ruling below the last text line.
pub const FILL_TO_BOTTOM: &str = "Fill to bottom";

// Battery (M4).
pub const OK: &str = "OK";
pub const CHARGING: &str = "Charging";
/// Followed by the percent: "Battery at 5%".
pub const BATTERY_AT: &str = "Battery at";
pub const LOW_BATTERY_BODY: &str = "Charge Kinda soon. At 2% it saves your place and goes to sleep.";

// Frontlight (M4).
pub const FRONTLIGHT: &str = "Frontlight";
pub const BRIGHTNESS: &str = "Brightness";
pub const WARMTH: &str = "Warmth";

// Power and the lock screen (M4).
pub const SLEEP_AFTER: &str = "Sleep after";
pub const MIN: &str = "min";
pub const NEVER: &str = "Never";
/// The design says "Lock screen shows", which the 40% label column cuts.
pub const LOCK_SHOWS: &str = "Lock screen";
pub const LOCK_SOURCES: [&str; 3] = ["Book", "Image", "Art"];
pub const BOOK_COVER: &str = "Book cover";
pub const COVER_FITS: [&str; 2] = ["Crop", "Fit"];
pub const LOCK_NOTE: &str = "If the book is finished or has no cover, Kinda shows a random image from /.kinda/sleep/, then the built-in art.";

// Display settings (M5).
/// The design says "Full refresh every", which the 40% label column cuts.
pub const FULL_REFRESH: &str = "Full refresh";
pub const EVERY_PAGE: &str = "Every page";
pub const EVERY: &str = "Every";
pub const PAGES: &str = "pages";
pub const OFF: &str = "Off";
pub const REFRESH_NOTE: &str = "A full refresh flashes the screen once and clears ghosting. Page turns and new screens count; taps don't.";

// Date and time (`13-settings-datetime.html`).
pub const DATE_AND_TIME: &str = "Date and time";
pub const NOT_SET: &str = "Not set";
pub const YEAR: &str = "Year";
pub const MONTH: &str = "Month";
pub const DAY: &str = "Day";
pub const HOUR: &str = "Hour";
pub const MINUTE: &str = "Minute";
pub const MINUS_TEN: &str = "-10";
pub const PLUS_TEN: &str = "+10";
pub const SET: &str = "Set";
pub const SET_CLOCK_NOTE: &str = "Updating over Wi-Fi keeps your time zone. After a trip or a change to summer time, set the hour yourself.";
pub const CANT_SET_CLOCK: &str = "Can't set the clock";
pub const CLOCK_FAILED: &str = "Kinda's clock didn't take the new time. Go back and try again.";
/// From Sunday, as `clock::DateTime::weekday` counts.
pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

// Library and book details (M4 round 4).
pub const ALL_FOLDERS: &str = "All folders";
pub const SORT_RECENT: &str = "Recent";
pub const SORT_TITLE: &str = "Title";
pub const SORT_AUTHOR: &str = "Author";
pub const BOOKS: &str = "books";
pub const INDEXING: &str = "Indexing";
pub const READING_CARD: &str = "Reading the SD card:";
pub const INDEXING_NOTE: &str = "Done once: covers are kept on the card.";
// The popup while slow work runs.
pub const LOADING: &str = "Loading";
pub const OPENING_BOOK: &str = "Opening the book";
pub const CHANGING_FONT: &str = "Changing the font";
pub const UPDATING_LAYOUT: &str = "Updating the layout";
pub const OPENING_CHAPTER: &str = "Opening the chapter";
pub const PREPARING_COVER: &str = "Preparing the cover";
pub const NEW: &str = "New";
pub const DONE: &str = "Done";
pub const BOOK_DETAILS: &str = "Book details";
pub const LAST_READ: &str = "Last read";
pub const NEVER_READ: &str = "Never";
pub const FORMAT: &str = "Format";
pub const FOLDER: &str = "Folder";
pub const START_READING: &str = "Start reading";
pub const MARK_FINISHED: &str = "Mark finished";
pub const MARK_UNREAD: &str = "Mark unread";
pub const DELETE_BOOK: &str = "Delete book";
pub const DELETE_TITLE: &str = "Delete this book?";
/// After the quoted title.
pub const DELETE_BODY: &str = "\" and its reading progress will be removed from the SD card. Reading stats stay.";
pub const DELETE: &str = "Delete";
pub const CANT_DELETE: &str = "Can't delete the book";
pub const TODAY: &str = "Today";
pub const YESTERDAY: &str = "Yesterday";
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub const CANT_SAVE: &str = "Can't save to the card";

// The dictionary (`21-dictionary-*.html`, `13-settings-dictionary.html`).
pub const DICTIONARY: &str = "Dictionary";
pub const NOT_IN_DICTIONARY: &str = "Not in this dictionary.";
pub const SIMILAR_WORDS: &str = "Similar words";
pub const NO_DICTIONARY: &str = "No dictionary yet";
pub const NO_DICTIONARY_BODY: &str = "Connect Kinda to your PC and copy a StarDict dictionary folder to /dictionaries.";
pub const OPEN_USB_DRIVE: &str = "Open USB drive";
pub const DICTIONARY_BUILDING: &str = "Getting the dictionary ready. This happens once.";
pub const DICTIONARY_CARD_OUT: &str = "The SD card is out. Put it back in to look words up.";
pub const DICTIONARY_FAILED: &str = "This dictionary can't be read. Copy its folder to the SD card again.";
pub const DICTIONARY_NOTE: &str = "Add a dictionary: copy its folder to /dictionaries with the USB drive.";
pub const DICTIONARY_OFF_SUB: &str = "Holding a word does what Controls says";
pub const NO_DICTIONARIES: &str = "None";
pub const WORDS: &str = "words";

// Controls (M7, `13-settings-controls.html`).
pub const CONTROLS_TABS: [&str; 2] = ["Touch", "Keys"];
pub const KEY_PREV: &str = "PREV";
pub const KEY_NEXT: &str = "NEXT";
pub const KEY_VOLUME_UP: &str = "Volume up";
pub const KEY_VOLUME_DOWN: &str = "Volume down";
pub const KEY_BOOT: &str = "BOOT";
pub const KEY_HOME: &str = "HOME";
pub const KEY_POWER: &str = "POWER";
pub const PRESS: &str = "Press";
pub const HOLD: &str = "Hold";
/// The value of a key with neither a press nor a hold.
pub const NO_ACTION: &str = "–";
pub const LAYOUT_ROW: &str = "Layout";
pub const THREE_AREAS: &str = "3 areas";
pub const TWO_AREAS: &str = "2 areas";
pub const LEFT_TAP: &str = "Left tap";
pub const LEFT_HOLD: &str = "Left hold";
pub const MIDDLE_HOLD: &str = "Middle hold";
pub const RIGHT_TAP: &str = "Right tap";
pub const RIGHT_HOLD: &str = "Right hold";
pub const PREV_PRESS: &str = "PREV press";
pub const PREV_HOLD: &str = "PREV hold";
pub const NEXT_PRESS: &str = "NEXT press";
pub const NEXT_HOLD: &str = "NEXT hold";
pub const VOLUME_UP_PRESS: &str = "Volume up press";
pub const VOLUME_UP_HOLD: &str = "Volume up hold";
pub const VOLUME_DOWN_PRESS: &str = "Volume down press";
pub const VOLUME_DOWN_HOLD: &str = "Volume down hold";
pub const BOOT_PRESS: &str = "BOOT press";
pub const BOOT_HOLD: &str = "BOOT hold";
pub const HOME_HOLD: &str = "HOME hold";
pub const POWER_PRESS: &str = "POWER press";
pub const PREVIOUS_PAGE: &str = "Previous page";
pub const NEXT_PAGE: &str = "Next page";
pub const PREVIOUS_CHAPTER: &str = "Previous chapter";
pub const NEXT_CHAPTER: &str = "Next chapter";
pub const NOTHING: &str = "Nothing";
pub const HOME: &str = "Home";
pub const READER_MENU: &str = "Reader menu";
pub const SLEEP: &str = "Sleep";
/// The diagram's label for the middle area's tap.
pub const ZONE_MENU: &str = "Menu";
pub const TWO_AREAS_NOTE: &str = "Swipe up from the bottom edge to open the reader menu.";
pub const HOLD_NOTE: &str = "A button with a hold acts when you let go of it, not when you press it.";

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec::Vec};

    /// The string literals in `source`, comments left out. Good enough for
    /// these files: no `//` or escaped quote inside a literal.
    fn literals(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        for line in source.lines() {
            let code = line.split("//").next().unwrap_or("");
            let mut parts = code.split('"');
            parts.next();
            while let (Some(text), _) = (parts.next(), parts.next()) {
                out.push(String::from(text));
            }
        }
        out
    }

    /// A milestone ("M4") or exercise name, which users can't place.
    fn names_a_milestone(text: &str) -> bool {
        let lower = text.to_lowercase();
        let milestone = text.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.len() > 1 && w.starts_with('M') && w[1..].bytes().all(|b| b.is_ascii_digit()));
        milestone || lower.contains("exercise") || lower.contains("milestone")
    }

    /// Covers `strings.rs` and `placeholder.rs` only, where every text users
    /// see lives. A literal written into a screen file isn't checked.
    #[test]
    fn no_text_users_see_names_a_milestone_or_an_exercise() {
        assert!(names_a_milestone("comes with M4.") && names_a_milestone("exercise 3") && !names_a_milestone("S, M, L"));
        let shown = [include_str!("strings.rs"), include_str!("strings/net.rs"), include_str!("placeholder.rs")];
        // Up to the tests, which name what they look for.
        let texts: Vec<String> = shown.iter().filter_map(|source| source.split("#[cfg(test)]").next()).flat_map(literals).collect();
        assert!(texts.iter().any(|t| t == super::COMING_SOON), "the scan finds the strings");
        let named: Vec<&String> = texts.iter().filter(|t| names_a_milestone(t)).collect();
        assert!(named.is_empty(), "{named:?}");
    }
}
