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
