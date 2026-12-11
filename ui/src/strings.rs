//! Every UI string in one place, so a Vietnamese table can be added later.

pub const SETTINGS: &str = "Settings";
pub const PAGE: &str = "Page";
pub const OF: &str = "of";
pub const SAMPLE_DATA: &str = "Sample data";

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
pub const FILE_TRANSFER: &str = "File transfer";
pub const FILE_TRANSFER_SUB: &str = "Send books from a browser";

// Settings
pub const DISPLAY: &str = "Display";
pub const READER_DEFAULTS: &str = "Reader defaults";
pub const CONTROLS: &str = "Controls";
pub const POWER: &str = "Power";
pub const WIFI: &str = "Wi-Fi";
pub const FONTS: &str = "Fonts";
pub const ABOUT: &str = "About";
pub const TYPOGRAPHY: &str = "Typography";
pub const STATUS_BAR: &str = "Status bar";

// Status bar settings
pub const POSITION: &str = "Position";
pub const TEXT_SIZE: &str = "Text size";
pub const SIZES: [&str; 3] = ["S", "M", "L"];
pub const PROGRESS_BAR: &str = "Progress bar";
pub const SEPARATORS: &str = "Separators";
pub const TOP_LEFT: &str = "Top left";
pub const TOP_CENTER: &str = "Top center";
pub const TOP_RIGHT: &str = "Top right";
pub const BOTTOM_LEFT: &str = "Bottom left";
pub const BOTTOM_CENTER: &str = "Bottom center";
pub const BOTTOM_RIGHT: &str = "Bottom right";
pub const ENGINE_TODO: &str = "Status bar engine: exercise 1, not written yet.";
pub const ENGINE_TODO_HINT: &str = "Set IMPLEMENTED in ui/src/statusbar/mod.rs when its tests pass.";
pub const ENGINE_ERROR: &str = "The default config didn't parse:";

// Typography (`09-typography*`) and the font list
pub const FONT: &str = "Font";
pub const SIZE: &str = "Size";
pub const LINE_SPACING: &str = "Line spacing";
pub const ALIGNMENT: &str = "Alignment";
pub const ALIGNMENTS: [&str; 2] = ["Left", "Justified"];
pub const ANTI_ALIASING: &str = "Anti-aliasing";
pub const TEXT_DARKNESS: &str = "Text darkness";
pub const HYPHENATION: &str = "Hyphenation";
pub const TEXT_WEIGHT: &str = "Text weight";
pub const TEXT: &str = "Text";
pub const LAYOUT: &str = "Layout";
pub const FEATURES: &str = "Features";
/// The fonts a book embeds, used instead of the reader font when on.
pub const BOOK_FONTS: &str = "Book fonts";
pub const FOCUS_READING: &str = "Focus reading";
pub const HINTING: &str = "Hinting";
pub const HINTINGS: [&str; 3] = ["Off", "Light", "Full"];
pub const PERCENT_SIGN: &str = "%";
pub const DARKNESS_NOTE: &str = "Darkens the gray edges of letters.";
pub const WEIGHT_NOTE: &str = "Thinner or thicker, from -1 to +2 px.";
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
pub const SIZE_NOTE: &str = "From 24 to 64 px. Changes apply as you go.";
pub const LINE_SPACING_NOTE: &str = "From 1.2 to 2 times the size.";
pub const END_MARGIN_NOTE: &str = "From 48 to 160 px. The status bar sits here.";
pub const SIDE_MARGIN_NOTE: &str = "From 8 to 120 px.";
pub const PARAGRAPH_SPACING_NOTE: &str = "Space between paragraphs, up to 1.5 lines.";
pub const LINES: &str = "lines";
pub const INDENT_NOTE: &str = "From 0 to 3 em, for paragraphs after the first.";
pub const STYLES: &str = "styles";
pub const BUILT_IN: &str = "Built in";
pub const FONT_FAILED: &str = "This font didn't load. The file may be damaged, too large, or not a TTF or OTF font.";
pub const CANT_LOAD_FONT: &str = "Can't load this font";

// Reader and library
pub const NO_BOOKS: &str = "No books yet";
pub const NO_BOOKS_HINT: &str = "Copy .epub or .txt files to the SD card.";
pub const NO_CARD_TITLE: &str = "No SD card";
pub const NO_CARD: &str = "Kinda can't read the SD card. Check that it's inserted and formatted as FAT32.";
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

// Stubs: what each unbuilt screen says.
pub const NOT_BUILT: &str = "Not built yet";
pub const READER: &str = "Reader";
pub const READING_STATS: &str = "Reading stats";
pub const STUB_STATS: &str = "Reading stats are exercise 3. The screen comes with M2.";
pub const STUB_FILE_BROWSER: &str = "The file browser isn't designed yet.";
pub const STUB_FILE_TRANSFER: &str = "File transfer comes with M5, Wi-Fi.";
pub const STUB_TYPOGRAPHY_OPTION: &str = "Focus reading comes later.";
pub const STUB_CONTROLS: &str = "Control settings come with M2.";
pub const STUB_WIFI: &str = "Wi-Fi comes with M5.";
pub const STUB_FONTS: &str = "Getting and removing fonts comes with M5. Pick a font under Reader defaults, Typography.";
pub const STUB_ABOUT: &str = "About comes with M4, with the battery reading.";
pub const STUB_STATUS_BAR_OPTION: &str = "Changing the status bar comes with M2.";
pub const RULED_LINES: &str = "Ruled Lines";
pub const STUB_RULED_LINES: &str = "Ruled Lines are exercise 2. Their settings screen comes when the drawing works.";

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

// Library and book details (M4 round 4).
pub const ALL_FOLDERS: &str = "All folders";
pub const SORT_RECENT: &str = "Recent";
pub const SORT_TITLE: &str = "Title";
pub const SORT_AUTHOR: &str = "Author";
pub const BOOKS: &str = "books";
pub const INDEXING: &str = "Indexing";
pub const READING_CARD: &str = "Reading the SD card:";
pub const INDEXING_NOTE: &str = "Done once: covers are kept on the card.";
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
