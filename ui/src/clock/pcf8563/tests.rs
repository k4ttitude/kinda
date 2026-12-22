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

/// A chip whose bus takes `budget` more bytes, then fails, and whose clock
/// moves on by `passes` seconds before each read.
struct Fake {
    registers: [u8; READ_BYTES],
    budget: usize,
    failed_reads: usize,
    passes: u64,
}

impl Fake {
    fn new(registers: [u8; READ_BYTES], budget: usize) -> Self {
        Self { registers, budget, failed_reads: 0, passes: 0 }
    }
}

impl Chip for Fake {
    type Error = ();

    fn write(&mut self, bytes: &[u8]) -> Result<(), ()> {
        let (&address, data) = bytes.split_first().ok_or(())?;
        self.budget = self.budget.checked_sub(1).ok_or(())?;
        for (register, &byte) in self.registers.iter_mut().skip(address.into()).zip(data) {
            // Each byte lands as it's sent: a cut write leaves the first ones.
            self.budget = self.budget.checked_sub(1).ok_or(())?;
            *register = byte;
        }
        Ok(())
    }

    fn read(&mut self) -> Result<[u8; READ_BYTES], ()> {
        if self.failed_reads > 0 {
            self.failed_reads -= 1;
            return Err(());
        }
        match decode(&self.registers) {
            Some(time) => Ok(stored(encode(Timestamp(time.0 + self.passes)).ok_or(())?)),
            None => Ok(self.registers),
        }
    }
}

/// The bytes of a whole `set`: stop, the time, run.
const SET_BYTES: usize = 2 + 8 + 2;

#[test]
fn a_set_cut_short_at_any_byte_never_leaves_a_wrong_time() {
    let new = at(2031, 7, 9, 6, 41, 0);
    let mut unset = TUESDAY;
    unset[2] |= VL;
    for old in [TUESDAY, unset] {
        for budget in 0..SET_BYTES {
            let mut chip = Fake::new(old, budget);
            assert_eq!(set(&mut chip, new), Err(SetError::Bus(())), "{budget} bytes");
            let left = decode(&chip.registers);
            assert!(left.is_none() || left == decode(&old), "{budget} bytes left {left:?}");
        }
        let mut chip = Fake::new(old, SET_BYTES);
        assert_eq!(set(&mut chip, new), Ok(()));
        assert_eq!(decode(&chip.registers), Some(new));
    }
}

#[test]
fn a_set_starts_a_stopped_clock() {
    let mut chip = Fake::new([0xFF; READ_BYTES], SET_BYTES);
    assert_eq!(set(&mut chip, at(2026, 12, 22, 12, 0, 0)), Ok(()));
    assert_eq!(chip.registers[0], 0);
}

#[test]
fn a_set_counts_only_if_the_chip_kept_it() {
    let time = at(2026, 12, 31, 23, 59, 59);
    let with = |passes, failed_reads| set(&mut Fake { passes, failed_reads, ..Fake::new(TUESDAY, SET_BYTES) }, time);
    assert_eq!(with(0, 0), Ok(()));
    assert_eq!(with(1, 0), Ok(()), "the second turned before the read");
    assert_eq!(with(2, 0), Err(SetError::NotKept(Some(Timestamp(time.0 + 2)))));
    assert_eq!(with(0, 1), Ok(()), "one bad read is tried again");
    assert_eq!(with(0, 2), Err(SetError::Bus(())));
    assert_eq!(set(&mut Fake::new(TUESDAY, SET_BYTES), Timestamp(u64::MAX / 2)), Err(SetError::OutOfRange));

    /// Takes every write and keeps none.
    struct Deaf;
    impl Chip for Deaf {
        type Error = ();
        fn write(&mut self, _: &[u8]) -> Result<(), ()> {
            Ok(())
        }
        fn read(&mut self) -> Result<[u8; READ_BYTES], ()> {
            Ok(TUESDAY)
        }
    }
    assert_eq!(set(&mut Deaf, time), Err(SetError::NotKept(decode(&TUESDAY))));
}
