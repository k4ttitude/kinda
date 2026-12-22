use super::*;

/// What a read gives after `write` went in: the control registers, then the
/// time as written.
fn stored(write: [u8; 8]) -> [u8; READ_BYTES] {
    let [address, time @ ..] = write;
    assert_eq!(address, 0x02);
    let mut registers = [0; READ_BYTES];
    for (register, byte) in registers.iter_mut().skip(2).zip(time) {
        *register = byte;
    }
    registers
}

fn at(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Timestamp {
    DateTime::new(year, month, day, hour, minute, second).expect("real").timestamp()
}

/// 2026-12-22, a Tuesday, at 14:05:30.
const TUESDAY: [u8; READ_BYTES] = [0, 0, 0x30, 0x05, 0x14, 0x22, 2, 0x12, 0x26];

#[test]
fn the_registers_are_as_the_data_sheet_says() {
    let time = at(2026, 12, 22, 14, 5, 30);
    assert_eq!(decode(&TUESDAY), Some(time));
    assert_eq!(encode(time), Some([0x02, 0x30, 0x05, 0x14, 0x22, 2, 0x12, 0x26]));
}

#[test]
fn times_round_trip() {
    // Every day of the range at a different time, leap days and month ends
    // with it.
    for day in 0..36_525 {
        let time = Timestamp(day * Timestamp::DAY + day * 7919 % Timestamp::DAY);
        let write = encode(time).expect("before 2100");
        assert_eq!(decode(&stored(write)), Some(time), "{write:x?}");
    }
    assert_eq!(encode(Timestamp(36_525 * Timestamp::DAY)), None);
    assert_eq!(encode(Timestamp(u64::MAX / 2)), None);
}

#[test]
fn an_untrusted_or_stopped_clock_is_unset() {
    for (register, bit) in [(0, 0x80), (0, 0x20), (2, 0x80), (7, 0x80)] {
        let mut registers = TUESDAY;
        registers[register] |= bit;
        assert_eq!(decode(&registers), None, "register {register} bit {bit:#x}");
    }
}

#[test]
fn undefined_bits_and_flags_dont_matter() {
    // The unused bits (data sheet table 4), the alarm and timer flags, and
    // the weekday, which nothing reads.
    let noise = [0x5F, 0xFF, 0x00, 0x80, 0xC0, 0xC0, 0xFF, 0x60, 0x00];
    let mut registers = TUESDAY;
    for (register, bits) in registers.iter_mut().zip(noise) {
        *register |= bits;
    }
    assert_eq!(decode(&registers), decode(&TUESDAY));
}

#[test]
fn garbage_is_unset_never_a_panic() {
    // Each time register with every value: a time that encodes back, or none.
    for register in 2..READ_BYTES {
        for byte in 0..=u8::MAX {
            let mut registers = TUESDAY;
            registers[register] = byte;
            if let Some(time) = decode(&registers) {
                assert!(encode(time).is_some(), "register {register} = {byte:#x}");
            }
        }
    }
    for byte in [0x00, 0xFF, 0x99, 0xAA] {
        assert_eq!(decode(&[byte; READ_BYTES]), None, "{byte:#x} everywhere");
    }
    // Out of range one by one: seconds, minutes, hours, days, month, and
    // digits over 9.
    for (register, byte) in [(2, 0x60), (2, 0x0A), (3, 0x60), (4, 0x24), (4, 0x1A), (5, 0x00), (5, 0x32), (7, 0x00), (7, 0x13), (8, 0xA0)] {
        let mut registers = TUESDAY;
        registers[register] = byte;
        assert_eq!(decode(&registers), None, "register {register} = {byte:#x}");
    }
    // 31 April, and 29 February outside a leap year.
    for (day, month, year) in [(0x31, 0x04, 0x26), (0x29, 0x02, 0x27)] {
        let mut registers = TUESDAY;
        [registers[5], registers[7], registers[8]] = [day, month, year];
        assert_eq!(decode(&registers), None);
    }
}
