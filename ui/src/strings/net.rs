//! What the network screens say.

// Wi-Fi and the keyboard.
pub const WIFI_LOOK: &str = "Look for networks";
pub const WIFI_LOOK_AGAIN: &str = "Look again";
pub const WIFI_SAVED: &str = "Saved";
pub const WIFI_NEARBY: &str = "Nearby";
pub const WIFI_START: &str = "No network yet";
pub const WIFI_START_BODY: &str = "Look for your network to join it. Wi-Fi is on only while Kinda uses it, and off while you read.";
pub const WIFI_NONE: &str = "No networks found";
pub const WIFI_NONE_BODY: &str = "Move closer to the router and look again. Kinda doesn't see networks that hide their name.";
pub const WIFI_LOOKING: &str = "Looking for networks";
pub const WIFI_LOOKING_BODY: &str = "This takes a few seconds.";
pub const WIFI_JOIN: &str = "Join";
pub const WIFI_JOINING: &str = "Connecting to";
pub const WIFI_JOINING_BODY: &str = "Kinda also asks for the time, then turns Wi-Fi off again.";
pub const WIFI_SECURITY: &str = "Security";
pub const WIFI_WITH_PASSWORD: &str = "With a password";
pub const WIFI_OPEN: &str = "Open to everyone";
pub const WIFI_PASSWORD: &str = "Password";
pub const WIFI_PASSWORD_NONE: &str = "None";
pub const WIFI_PASSWORD_SEALED: &str = "On the card, encrypted";
pub const WIFI_PASSWORD_IN_MEMORY: &str = "Until Kinda sleeps";
pub const WIFI_CONNECT: &str = "Connect and set the clock";
pub const WIFI_FORGET: &str = "Forget network";
pub const WIFI_CONNECT_NOTE: &str = "You don't need to connect first: Kinda does it when you start something that needs Wi-Fi.";
pub const WIFI_STATUS: &str = "Status";
pub const WIFI_WORKS: &str = "It works";
pub const WIFI_ADDRESS: &str = "Address";
pub const WIFI_ONLINE_NOTE: &str = "Wi-Fi is off again. Kinda connects when you start something that needs it.";
pub const CLOCK: &str = "Clock";
pub const CLOCK_SET: &str = "Set from the network";
pub const CLOCK_NOT_SET: &str = "Not set";
pub const CLOCK_LEFT: &str = "Left as it was";
pub const CLOCK_SET_FIRST: &str = "Set the clock once in Settings, Display, Date and time. That tells Kinda your time zone, and Wi-Fi keeps the clock right from then on.";
pub const CLOCK_ODD: &str = "The clock is off by more than a time zone explains. Set it in Settings, Display, Date and time, then connect again.";
pub const CLOCK_NO_ANSWER: &str = "No time server answered. Everything else works.";
pub const TRY_AGAIN: &str = "Try again";
pub const WIFI_UNSUPPORTED: &str = "Kinda can't join this network";
pub const WIFI_UNSUPPORTED_BODY: &str = "Its kind of lock is too old to be safe, or one Kinda doesn't know. Kinda joins networks without a password, and those with WPA2 or WPA3.";
pub const WIFI_RADIO: &str = "Wi-Fi didn't start";
pub const WIFI_RADIO_BODY: &str = "Try again. If that doesn't help, turn Kinda off and on.";
pub const WIFI_OUT_OF_REACH: &str = "Network not found";
pub const WIFI_OUT_OF_REACH_BODY: &str = "It's off or too far away. Move closer to the router and try again.";
pub const WIFI_REFUSED: &str = "The network said no";
pub const WIFI_REFUSED_BODY: &str = "It may be full, or block new devices. Try again, or restart the router.";
pub const WIFI_NO_ADDRESS: &str = "No address from the network";
pub const WIFI_NO_ADDRESS_BODY: &str = "Kinda joined, but the router didn't give it an address. Try again, or restart the router.";
pub const WIFI_TIMED_OUT: &str = "That took too long";
pub const WIFI_TIMED_OUT_BODY: &str = "Kinda stopped waiting and turned Wi-Fi off. Try again closer to the router.";
pub const PASSWORD_KEPT: &str = "Kept on the SD card, encrypted for this Kinda. The card alone doesn't give it away.";
pub const PASSWORD_NOT_KEPT: &str = "This Kinda can't encrypt it, so it isn't saved: it's asked again after sleep.";
pub const PASSWORD_LENGTH: &str = "A Wi-Fi password has 8 to 63 characters.";
pub const WRONG_PASSWORD: &str = "That didn't work. Check the password: capital letters count.";
pub const KEY_NUMBERS: &str = "123";
pub const KEY_LETTERS: &str = "abc";
pub const KEY_MORE: &str = "=\\<";
pub const KEY_SPACE: &str = "space";

// Reading sync
pub const SYNC: &str = "Reading sync";
pub const SYNC_OFF: &str = "Off";
pub const SYNC_SERVER: &str = "Server";
pub const SYNC_USER: &str = "User name";
pub const SYNC_PASSWORD: &str = "Password";
pub const SYNC_NOT_TYPED: &str = "Not typed";
pub const SYNC_TYPED: &str = "Typed";
pub const SYNC_BOOK: &str = "Book";
pub const SYNC_NO_BOOK: &str = "None open";
pub const SYNC_PLACE: &str = "Place";
pub const SYNC_CHAPTER: &str = "Chapter";
pub const SYNC_NO_CHAPTER: &str = "Not in the contents";
pub const SYNC_SENT: &str = "Sent";
pub const SYNC_NOW: &str = "Sync now";
pub const SYNC_SIGN_OUT: &str = "Sign out";
pub const SYNC_DO_SIGN_IN: &str = "Sign in";
pub const SYNC_REGISTER: &str = "Create this account";
pub const SYNC_ABOUT: &str = "Keeps your place in a book the same here and in KOReader. Both need the same EPUB file. Kinda syncs only when you tap Sync now.";
pub const SYNC_NOTE: &str = "Syncs the place in the book you opened last. Your place here never moves unless you choose the other one.";
pub const SYNC_PLAIN: &str = "This address starts with http://, so nothing is encrypted: others on the way can read your sign-in and change your place. Use it only for a server of your own, on your own network.";
pub const SYNC_FILL_IN: &str = "Type a user name without spaces or colons, and a password.";
pub const SYNC_SERVER_NOTE: &str = "KOReader's public server, or your own. Without http:// in front, the connection is encrypted.";
pub const SYNC_USER_NOTE: &str = "The name of your account on the sync server.";
pub const SYNC_PASSWORD_NOTE: &str = "Kinda keeps only what the server needs to know you (its MD5), encrypted on the SD card.";
pub const ADDRESS_EMPTY: &str = "Type the server's address.";
pub const ADDRESS_BAD: &str = "That isn't an address. It looks like books.example.com or http://192.168.1.5:17200";
pub const ADDRESS_SCHEME: &str = "The address can start with https:// or http:// only.";
pub const ADDRESS_PORT: &str = "The number after the colon is a port, from 1 to 65535.";
pub const SYNC_SIGNING_IN: &str = "Signing in";
pub const SYNC_REGISTERING: &str = "Creating the account";
pub const SYNC_RUNNING: &str = "Syncing";
pub const SYNC_RUNNING_BODY: &str = "Kinda joins your Wi-Fi, asks the server, and turns Wi-Fi off again.";
pub const SYNC_CHOOSE: &str = "Two places";
pub const SYNC_HERE: &str = "On this Kinda";
pub const SYNC_OTHER_DEVICE: &str = "On another device";
pub const SYNC_GO_TO: &str = "Go to";
pub const SYNC_KEEP: &str = "Stay at";
pub const SYNC_AND_SEND: &str = "and send it";
pub const SYNC_ABOUT_THERE: &str = "Kinda can't find their exact place in this file, so it goes by the percentage. That may be a few pages off.";
pub const SYNC_SENT_IT: &str = "The server has your place";
pub const SYNC_SAME: &str = "Already in sync";
pub const SYNC_YOUR_PLACE: &str = "You're at";
pub const SYNC_WIFI_OFF: &str = "Wi-Fi is off again.";
pub const SYNC_NO_SERVER: &str = "Server not found";
pub const SYNC_NO_SERVER_BODY: &str = "No server has this name. Check the address, and that your network reaches the internet.";
pub const SYNC_NO_ANSWER: &str = "The server doesn't answer";
pub const SYNC_NO_ANSWER_BODY: &str = "It may be off, or the address or port is wrong. Try again later.";
pub const SYNC_CERTIFICATE: &str = "Kinda can't trust this server";
pub const SYNC_CERTIFICATE_BODY: &str = "Nobody Kinda knows signed its certificate, or it's for another name. Kinda sent nothing.";
pub const SYNC_DATE: &str = "The server's certificate is out of date";
pub const SYNC_DATE_BODY: &str = "Or Kinda's clock is wrong. Check it in Settings, Display, Date and time. Kinda sent nothing.";
pub const SYNC_MOVED: &str = "The server has moved";
pub const SYNC_MOVED_BODY: &str = "It sends Kinda to another address. If you typed http://, try https:// instead.";
pub const SYNC_SECURE: &str = "No secure connection";
pub const SYNC_SECURE_BODY: &str = "Kinda and the server found no way to encrypt the connection. Check the address and the port.";
pub const SYNC_NO_CLOCK: &str = "Kinda needs the time";
pub const SYNC_NO_CLOCK_BODY: &str = "Without it, Kinda can't tell whether the server can be trusted. Set the clock in Settings, Display, Date and time.";
pub const SYNC_SIGN_IN: &str = "Wrong user name or password";
pub const SYNC_SIGN_IN_BODY: &str = "The server doesn't know this account. Check both, or create the account.";
pub const SYNC_TAKEN: &str = "This user name is taken";
pub const SYNC_TAKEN_BODY: &str = "If it's yours, sign in. Otherwise pick another name.";
pub const SYNC_CLOSED: &str = "No new accounts here";
pub const SYNC_CLOSED_BODY: &str = "This server doesn't let new users in. Ask whoever runs it for an account.";
pub const SYNC_BROKEN: &str = "The server has a problem";
pub const SYNC_BROKEN_BODY: &str = "It answered with an error of its own. Try again later.";
pub const SYNC_NOT_A_SERVER: &str = "That isn't a sync server";
pub const SYNC_NOT_A_SERVER_BODY: &str = "Something answers there, but not the way a KOReader sync server does. Check the address.";
pub const SYNC_NO_NETWORK: &str = "No network yet";
pub const SYNC_NO_NETWORK_BODY: &str = "Join your Wi-Fi once, then try this again.";
pub const SYNC_NEEDS_BOOK: &str = "No book is open";
pub const SYNC_NEEDS_BOOK_BODY: &str = "Open the book you want to sync, then come back here.";
pub const SYNC_NEEDS_EPUB: &str = "Only EPUB books sync";
pub const SYNC_NEEDS_EPUB_BODY: &str = "KOReader and Kinda have no common way to name a place in a text file.";
pub const SYNC_MARKUP: &str = "Kinda can't name this place";
pub const SYNC_MARKUP_BODY: &str = "This chapter is put together in a way KOReader and Kinda would count differently.";
pub const SYNC_BOOK_ERROR: &str = "Can't read the book";
pub const SYNC_BOOK_ERROR_BODY: &str = "The SD card gave an error, or this chapter is too large.";

// File transfer
pub const TRANSFER_STARTING: &str = "Starting file transfer";
pub const TRANSFER_STARTING_BODY: &str = "Kinda joins your Wi-Fi and shows an address to open in a browser.";
pub const TRANSFER_OPEN: &str = "Open this in a browser on the same Wi-Fi:";
pub const TRANSFER_SCAN: &str = "Or scan the code with your phone. The number lets in only who sees this screen.";
pub const TRANSFER_VISITED: &str = "The page is open. Choose files there. Kinda adds them and never replaces any.";
pub const TRANSFER_RECEIVED: &str = "Received:";
pub const TRANSFER_AGAIN: &str = "Start again";
pub const TRANSFER_STOP: &str = "Stop";
pub const TRANSFER_IDLE: &str = "File transfer stopped";
pub const TRANSFER_IDLE_BODY: &str = "Nothing came in for 10 minutes, so Kinda turned Wi-Fi off. Files that arrived are in the library.";
pub const TRANSFER_GUESSED: &str = "File transfer stopped";
pub const TRANSFER_GUESSED_BODY: &str = "Something on your network tried many wrong addresses, perhaps to guess the number. Files that arrived are in the library.";

// Fonts
pub const FONTS_INSTALLED: &str = "Installed";
pub const FONTS_GET: &str = "Get fonts";
pub const FONTS_OFFLINE: &str = "No Wi-Fi";
pub const FONTS_OFFLINE_BODY: &str = "Connect to Wi-Fi to get fonts.";
pub const FONTS_WIFI: &str = "Wi-Fi settings";
pub const FONT_GET: &str = "Get";
pub const FONT_RETRY: &str = "Retry";
pub const FONT_GETTING: &str = "Getting";
pub const FONT_GETTING_BODY: &str = "This may take a minute or two. The screen changes once it's done.";
pub const FONT_NOT_GOT: &str = "Download failed";
pub const FONT_OUT_OF_REACH: &str = "None of your networks is in reach.";
pub const FONT_REFUSED: &str = "Your network didn't let Kinda in.";
pub const FONT_NO_SERVER: &str = "The server can't be reached.";
pub const FONT_NO_TRUST: &str = "The server can't be trusted.";
pub const FONT_CLOCK: &str = "Kinda's clock is wrong or not set.";
pub const FONT_DROPPED: &str = "The connection dropped.";
pub const FONT_CHANGED: &str = "The server has another file than Kinda expects.";
pub const FONT_BUSY: &str = "The server is busy. Try again later.";
pub const FONT_CARD: &str = "The SD card is full or gave an error.";
pub const FONT_RADIO: &str = "Wi-Fi didn't start.";
pub const FONT_TIMED_OUT: &str = "It took too long.";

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
