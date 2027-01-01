//! Network time (SNTP, RFC 4330): one packet out, one back.

/// The packet's size both ways.
pub const PACKET: usize = 48;
pub const PORT: u16 = 123;
/// Where Kinda asks. The pool is volunteers' servers near the user.
pub const HOST: &str = "pool.ntp.org";

/// From 1900, where network time starts, to 1970.
const TO_UNIX_S: u64 = 2_208_988_800;
/// The seconds field wraps in 2036. A value under this is from after that.
const ERA_1_BELOW: u32 = 1 << 31;
/// 2027-01-01. No true time is earlier: this code didn't exist. Anyone on
/// the network can fake an answer, so an old date, which could bring an
/// expired certificate back to life, is refused.
pub const EARLIEST_UNIX_S: u64 = 1_798_761_600;
/// 2100-01-01, the end of what the clock chip holds.
const LATEST_UNIX_S: u64 = 4_102_444_800;

/// A question. `cookie` is any number: the answer repeats it, which tells it
/// from answers to other questions.
pub fn request(cookie: u64) -> [u8; PACKET] {
    let mut packet = [0; PACKET];
    // Leap indicator 0, version 4, mode 3 (client).
    packet[0] = 0b00_100_011;
    packet[40..48].copy_from_slice(&cookie.to_be_bytes());
    packet
}

/// The time in an answer to `request(cookie)`, in seconds since 1970, UTC.
/// `None` if it's no such answer, or the server has no good time itself.
pub fn parse(answer: &[u8], cookie: u64) -> Option<u64> {
    let packet = answer.first_chunk::<PACKET>()?;
    let [flags, stratum, ..] = *packet;
    let (leap, mode) = (flags >> 6, flags & 7);
    // Leap 3: its clock isn't set. Stratum 0: "go away"; above 15: not set.
    if mode != 4 || leap == 3 || !(1..=15).contains(&stratum) {
        return None;
    }
    let (_, originate) = packet.get(..32)?.split_last_chunk::<8>()?;
    if u64::from_be_bytes(*originate) != cookie {
        return None;
    }
    let seconds = u32::from_be_bytes(*packet.get(40..)?.first_chunk()?);
    let era = if seconds < ERA_1_BELOW { 1u64 << 32 } else { 0 };
    let unix = (era + u64::from(seconds)).checked_sub(TO_UNIX_S)?;
    (EARLIEST_UNIX_S..LATEST_UNIX_S).contains(&unix).then_some(unix)
}

/// How far back network time may move a clock that's known to be right.
const MAX_BACK_S: u64 = 24 * 60 * 60;

/// Whether to believe the network's `utc` with Kinda's own clock at `own`.
/// Anyone on the network can fake an answer, and an old date would bring
/// expired certificates back to life. A clock may fall behind, but it doesn't
/// run ahead by a day.
pub fn is_likely(utc: u64, own: Option<u64>) -> bool {
    own.is_none_or(|own| utc.saturating_add(MAX_BACK_S) >= own)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COOKIE: u64 = 0x0123_4567_89AB_CDEF;

    #[test]
    fn a_known_clock_isnt_moved_back_by_years() {
        let now = EARLIEST_UNIX_S + 100 * MAX_BACK_S;
        for (utc, own, likely) in [
            (now, None, true),
            (now, Some(now + 300), true),
            (now, Some(now + MAX_BACK_S), true),
            (now, Some(now + MAX_BACK_S + 1), false),
            (EARLIEST_UNIX_S, Some(now), false),
            // Its battery was empty for a while.
            (now, Some(EARLIEST_UNIX_S), true),
            (u64::MAX, Some(now), true),
        ] {
            assert_eq!(is_likely(utc, own), likely, "{utc} {own:?}");
        }
    }

    fn answer(unix: u64) -> [u8; PACKET] {
        let mut p = [0; PACKET];
        p[0] = 0b00_100_100;
        p[1] = 2;
        p[24..32].copy_from_slice(&COOKIE.to_be_bytes());
        p[40..44].copy_from_slice(&((unix + TO_UNIX_S) as u32).to_be_bytes());
        p
    }

    #[test]
    fn asks_as_a_client_and_reads_the_answer() {
        let q = request(COOKIE);
        assert_eq!((q[0], &q[40..48]), (0x23, &COOKIE.to_be_bytes()[..]));
        // 2027-01-01 12:00 and 2040, after the seconds wrapped.
        for unix in [1_798_804_800, 2_208_988_800] {
            assert_eq!(parse(&answer(unix), COOKIE), Some(unix));
        }
    }

    #[test]
    fn refuses_what_isnt_a_good_answer() {
        let good = answer(1_798_804_800);
        assert_eq!(parse(&good, COOKIE + 1), None, "an answer to something else");
        let with = |i: usize, v: u8| {
            let mut p = good;
            p[i] = v;
            parse(&p, COOKIE)
        };
        assert_eq!(with(0, 0b11_100_100), None, "its clock isn't set");
        assert_eq!(with(0, 0b00_100_011), None, "a question");
        assert_eq!((with(1, 0), with(1, 16)), (None, None));
        assert_eq!(parse(&answer(1_700_000_000), COOKIE), None, "before this code existed");
        assert_eq!(parse(&answer(4_200_000_000), COOKIE), None, "past the clock chip's range");
        for cut in 0..PACKET {
            assert_eq!(parse(&good[..cut], COOKIE), None);
        }
        assert_eq!(parse(&[0xFF; 200], COOKIE), None);
        assert_eq!(parse(&[&good[..], &[0; 20]].concat(), COOKIE), Some(1_798_804_800), "extensions are fine");
    }
}
