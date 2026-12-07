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
pub const STUB_DISPLAY: &str = "Display settings come later in step 3.";
pub const STUB_TYPOGRAPHY: &str = "Typography comes with M2 and M3.";
pub const STUB_CONTROLS: &str = "Control settings come with M2.";
pub const STUB_POWER: &str = "Power settings come with M4.";
pub const STUB_WIFI: &str = "Wi-Fi comes with M5.";
pub const STUB_FONTS: &str = "Fonts come with M3.";
pub const STUB_ABOUT: &str = "About comes with M4, with the battery reading.";
pub const STUB_STATUS_BAR_OPTION: &str = "Changing the status bar comes with M2.";
pub const RULED_LINES: &str = "Ruled Lines";
pub const STUB_RULED_LINES: &str = "Ruled Lines are exercise 2. Their settings screen comes when the drawing works.";
