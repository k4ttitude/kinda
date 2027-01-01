//! What the network screens say.

// Wi-Fi and the keyboard.
pub const WIFI_LOOK: &str = "Scan for networks";
pub const WIFI_LOOK_AGAIN: &str = "Scan again";
pub const WIFI_SAVED: &str = "Saved networks";
pub const WIFI_NEARBY: &str = "Available networks";
pub const WIFI_START: &str = "Connect to Wi-Fi";
pub const WIFI_START_BODY: &str = "Scan for networks and choose yours. Wi-Fi turns on only when needed and stays off while you read.";
pub const WIFI_NONE: &str = "No networks found";
pub const WIFI_NONE_BODY: &str = "Move closer to your router and scan again. Hidden networks aren't supported.";
pub const WIFI_LOOKING: &str = "Scanning for networks";
pub const WIFI_LOOKING_BODY: &str = "This takes a few seconds.";
pub const WIFI_CONNECT_TO: &str = "Connect to";
pub const WIFI_JOINING: &str = "Connecting to";
pub const WIFI_JOINING_BODY: &str = "This may take a moment.";
pub const WIFI_SECURITY: &str = "Security";
pub const WIFI_WITH_PASSWORD: &str = "Password protected";
pub const WIFI_OPEN: &str = "Open network";
pub const WIFI_PASSWORD: &str = "Password";
pub const WIFI_PASSWORD_NONE: &str = "Not required";
pub const WIFI_PASSWORD_SEALED: &str = "Saved, encrypted";
pub const WIFI_PASSWORD_IN_MEMORY: &str = "Kept until sleep";
pub const WIFI_CONNECT: &str = "Connect";
pub const WIFI_FORGET: &str = "Forget network";
pub const WIFI_CONNECT_NOTE: &str = "Kinda connects automatically when Wi-Fi is needed. Tap Connect to test the connection.";
pub const WIFI_STATUS: &str = "Status";
pub const WIFI_WORKS: &str = "Connection successful";
pub const WIFI_ADDRESS: &str = "IP address";
pub const WIFI_ONLINE_NOTE: &str = "Wi-Fi turns off when it isn't in use. Kinda reconnects automatically when needed.";
pub const CLOCK_UPDATE: &str = "Update over Wi-Fi";
pub const CLOCK_UPDATING: &str = "Updating the clock";
pub const CLOCK_SET_FIRST: &str = "Set the clock first";
pub const CLOCK_SET_FIRST_BODY: &str = "Set the date and time once, so Kinda knows your time zone. After that, you can update them over Wi-Fi.";
pub const CLOCK_CANT_UPDATE: &str = "Can't update the clock";
pub const CLOCK_ODD: &str = "The current time is too far off to tell your time zone. Set the date and time, then update again.";
pub const CLOCK_NO_ANSWER: &str = "Time server not responding";
pub const CLOCK_NO_ANSWER_BODY: &str = "The clock wasn't changed. Try again later.";
pub const TRY_AGAIN: &str = "Try again";
pub const WIFI_UNSUPPORTED: &str = "Network not supported";
pub const WIFI_UNSUPPORTED_BODY: &str = "Kinda supports open networks and networks with WPA2 or WPA3 passwords. This network uses a different type of security.";
pub const WIFI_RADIO: &str = "Can't turn on Wi-Fi";
pub const WIFI_RADIO_BODY: &str = "Try again. If the problem continues, restart Kinda.";
pub const WIFI_OUT_OF_REACH: &str = "Network not found";
pub const WIFI_OUT_OF_REACH_BODY: &str = "Check that your router is on, or move closer and try again.";
pub const WIFI_REFUSED: &str = "Can't connect";
pub const WIFI_REFUSED_BODY: &str = "The network refused the connection. Try again, or restart your router.";
pub const WIFI_PASSWORD_CHANGED: &str = "The password may have changed. In Settings, Wi-Fi, choose your network and tap Connect to enter it again.";
pub const WIFI_NO_ADDRESS: &str = "No IP address";
pub const WIFI_NO_ADDRESS_BODY: &str = "The router didn't assign an IP address. Try again, or restart your router.";
pub const WIFI_TIMED_OUT: &str = "Connection timed out";
pub const WIFI_TIMED_OUT_BODY: &str = "Move closer to your router and try again.";
pub const PASSWORD_KEPT: &str = "Your password is saved on the SD card, encrypted.";
pub const PASSWORD_NOT_KEPT: &str = "Your password can't be saved on this device. You'll need to enter it again after sleep.";
pub const PASSWORD_LENGTH: &str = "Wi-Fi passwords have 8 to 63 characters.";
pub const WRONG_PASSWORD: &str = "Can't connect. Check the password and try again.";
pub const KEY_NUMBERS: &str = "123";
pub const KEY_LETTERS: &str = "abc";
pub const KEY_MORE: &str = "=\\<";
pub const KEY_SPACE: &str = "space";

// Reading sync
pub const SYNC: &str = "Reading sync";
pub const SYNC_OFF: &str = "Off";
pub const SYNC_SERVER: &str = "Server";
pub const SYNC_USER: &str = "Username";
pub const SYNC_PASSWORD: &str = "Password";
pub const SYNC_NOT_TYPED: &str = "Not set";
pub const SYNC_TYPED: &str = "Entered";
pub const SYNC_BOOK: &str = "Book";
pub const SYNC_NO_BOOK: &str = "No book open";
pub const SYNC_PLACE: &str = "Position";
pub const SYNC_CHAPTER: &str = "Chapter";
pub const SYNC_NO_CHAPTER: &str = "Unknown";
pub const SYNC_SENT: &str = "Synced";
pub const SYNC_NOW: &str = "Sync now";
pub const SYNC_SIGN_OUT: &str = "Sign out";
pub const SYNC_DO_SIGN_IN: &str = "Sign in";
pub const SYNC_REGISTER: &str = "Create account";
pub const SYNC_ABOUT: &str = "Sync your reading position with KOReader on other devices. Each device needs the same EPUB file. Syncing starts when you tap Sync now.";
pub const SYNC_NOTE: &str = "Syncs your position in the book you opened last. If another device has a different position, you choose which one to keep.";
pub const SYNC_PLAIN: &str = "This server uses http://, which isn't encrypted. Others could read your sign-in details or change your position. Use it only for your own server on a trusted network.";
pub const SYNC_FILL_IN: &str = "Enter a username and password. Usernames can't contain spaces or colons.";
pub const SYNC_SERVER_NOTE: &str = "Use the KOReader server or enter your own. The connection is encrypted unless the address starts with http://.";
pub const SYNC_USER_NOTE: &str = "The username for your sync account.";
pub const SYNC_PASSWORD_NOTE: &str = "Your sign-in is saved on the SD card, encrypted. Choose a password you don't use anywhere else.";
pub const ADDRESS_EMPTY: &str = "Enter a server address.";
pub const ADDRESS_BAD: &str = "Invalid address. Examples: books.example.com or http://192.168.1.5:17200";
pub const ADDRESS_SCHEME: &str = "Invalid address. Only https:// and http:// are supported.";
pub const ADDRESS_PORT: &str = "Invalid port. Use a number from 1 to 65535.";
pub const SYNC_SIGNING_IN: &str = "Signing in";
pub const SYNC_REGISTERING: &str = "Creating your account";
pub const SYNC_RUNNING: &str = "Syncing";
pub const SYNC_RUNNING_BODY: &str = "This may take a moment.";
pub const SYNC_CHOOSE: &str = "Choose a position";
pub const SYNC_HERE: &str = "On this device";
pub const SYNC_OTHER_DEVICE: &str = "On another device";
pub const SYNC_GO_TO: &str = "Go to";
pub const SYNC_KEEP: &str = "Keep";
pub const SYNC_AND_SEND: &str = "and sync";
pub const SYNC_ABOUT_THERE: &str = "The exact position wasn't found in this book. Kinda will use the percentage, which may be a few pages off.";
pub const SYNC_SENT_IT: &str = "Position synced";
pub const SYNC_SAME: &str = "Already up to date";
pub const SYNC_YOUR_PLACE: &str = "Your position in this book is";
pub const SYNC_NO_SERVER: &str = "Server not found";
pub const SYNC_NO_SERVER_BODY: &str = "Check the server address and your internet connection.";
pub const SYNC_NO_ANSWER: &str = "Server not responding";
pub const SYNC_NO_ANSWER_BODY: &str = "Check the server address, or try again later.";
pub const SYNC_CERTIFICATE: &str = "Server not trusted";
pub const SYNC_CERTIFICATE_BODY: &str = "The server's security certificate isn't valid, so no data was sent. Check the server address.";
pub const SYNC_DATE: &str = "Certificate out of date";
pub const SYNC_DATE_BODY: &str = "The server's security certificate isn't valid today, so no data was sent. Check the clock in Settings, Display, Date and time.";
pub const SYNC_MOVED: &str = "Server address changed";
pub const SYNC_MOVED_BODY: &str = "The server redirects to another address. If yours starts with http://, try https:// instead.";
pub const SYNC_SECURE: &str = "Can't connect securely";
pub const SYNC_SECURE_BODY: &str = "A secure connection couldn't be made. Check the server address and port.";
pub const SYNC_NO_CLOCK: &str = "Clock not set";
pub const SYNC_NO_CLOCK_BODY: &str = "A secure connection needs the correct date and time. Set them in Settings, Display, Date and time.";
pub const SYNC_SIGN_IN: &str = "Sign-in failed";
pub const SYNC_SIGN_IN_BODY: &str = "Check your username and password, or create an account.";
pub const SYNC_TAKEN: &str = "Username not available";
pub const SYNC_TAKEN_BODY: &str = "Choose a different username. If this account is yours, sign in instead.";
pub const SYNC_CLOSED: &str = "Can't create an account";
pub const SYNC_CLOSED_BODY: &str = "This server doesn't accept new accounts. Contact its administrator.";
pub const SYNC_BROKEN: &str = "Server error";
pub const SYNC_BROKEN_BODY: &str = "The server reported a problem. Try again later.";
pub const SYNC_NOT_A_SERVER: &str = "Not a sync server";
pub const SYNC_NOT_A_SERVER_BODY: &str = "This address doesn't lead to a KOReader sync server. Check it and try again.";
pub const SYNC_NO_NETWORK: &str = "No Wi-Fi network";
pub const SYNC_NO_NETWORK_BODY: &str = "Connect to a Wi-Fi network first, then try again.";
pub const SYNC_NEEDS_BOOK: &str = "No book open";
pub const SYNC_NEEDS_BOOK_BODY: &str = "Open a book, then try again.";
pub const SYNC_NEEDS_EPUB: &str = "EPUB books only";
pub const SYNC_NEEDS_EPUB_BODY: &str = "Reading sync works with EPUB books. Text files aren't supported.";
pub const SYNC_MARKUP: &str = "Can't sync this chapter";
pub const SYNC_MARKUP_BODY: &str = "This chapter's format isn't supported. Try again from another chapter.";
pub const SYNC_BOOK_ERROR: &str = "Can't read this book";
pub const SYNC_BOOK_ERROR_BODY: &str = "Check the SD card and try again. Very large chapters can't be synced.";

// File transfer
pub const TRANSFER_STARTING: &str = "Starting file transfer";
pub const TRANSFER_STARTING_BODY: &str = "Connecting to your Wi-Fi network.";
pub const TRANSFER_OPEN: &str = "Open in a browser on the same Wi-Fi network:";
pub const TRANSFER_SCAN: &str = "Or scan this code with your phone. The address changes each time to keep others out.";
pub const TRANSFER_VISITED: &str = "Device connected. Choose files in the browser. Existing files won't be replaced.";
pub const TRANSFER_RECEIVED: &str = "Received:";
pub const TRANSFER_AGAIN: &str = "Start again";
pub const TRANSFER_STOP: &str = "Stop";
pub const TRANSFER_IDLE: &str = "File transfer ended";
pub const TRANSFER_IDLE_BODY: &str = "File transfer ends after 10 minutes without activity. Files already received are saved.";
pub const TRANSFER_GUESSED: &str = "File transfer stopped";
pub const TRANSFER_GUESSED_BODY: &str = "Too many incorrect addresses were entered, so file transfer stopped for security. Files already received are saved.";

// Fonts
pub const FONTS_INSTALLED: &str = "Installed";
pub const FONTS_GET: &str = "Get fonts";
pub const FONTS_OFFLINE: &str = "No Wi-Fi network";
pub const FONTS_OFFLINE_BODY: &str = "Connect to Wi-Fi to download fonts.";
pub const FONTS_WIFI: &str = "Wi-Fi settings";
pub const FONT_GET: &str = "Get";
pub const FONT_RETRY: &str = "Retry";
pub const FONT_GETTING: &str = "Downloading";
pub const FONT_GETTING_BODY: &str = "This may take a minute or two. The screen updates when it's finished.";
pub const FONT_NOT_GOT: &str = "Download failed";
pub const FONT_OUT_OF_REACH: &str = "No saved network in range.";
pub const FONT_REFUSED: &str = "Can't connect to your Wi-Fi network.";
pub const FONT_NO_SERVER: &str = "Can't reach the server.";
pub const FONT_NO_TRUST: &str = "Server not trusted.";
pub const FONT_CLOCK: &str = "Check the date and time.";
pub const FONT_DROPPED: &str = "Connection lost.";
pub const FONT_CHANGED: &str = "The file couldn't be verified.";
pub const FONT_MISSING: &str = "This font isn't available right now.";
pub const FONT_BUSY: &str = "Server busy. Try again later.";
pub const FONT_CARD: &str = "The SD card is full or can't be written to.";
pub const FONT_RADIO: &str = "Can't turn on Wi-Fi.";
pub const FONT_TIMED_OUT: &str = "Connection timed out.";

#[cfg(test)]
mod tests {
    use crate::gfx::text::{BOLD_26, BOLD_38, REGULAR_22, REGULAR_26, REGULAR_30};

    /// This file is ASCII, so the fonts that draw its strings have them all.
    #[test]
    fn the_fonts_have_every_character() {
        let all: alloc::string::String = (' '..='~').collect();
        assert!(include_str!("net.rs").chars().all(|c| c == '\n' || all.contains(c)));
        for font in [&BOLD_26, &BOLD_38, &REGULAR_22, &REGULAR_26, &REGULAR_30] {
            assert!(font.has_all(&all));
        }
    }
}
