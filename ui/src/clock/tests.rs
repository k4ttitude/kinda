use super::*;

fn at(year: u16, month: u8, day: u8) -> DateTime {
    DateTime::new(year, month, day, 23, 59, 58).expect("a real date")
}

#[test]
fn every_day_from_2000_to_2099_round_trips() {
    // 100 years with 25 leap days.
    for day in 0..36_525 {
        let stamp = Timestamp(day * Timestamp::DAY + day * 7919 % Timestamp::DAY);
        let date = DateTime::from_timestamp(stamp).expect("in range");
        assert_eq!(date.timestamp(), stamp, "{date:?}");
        assert_eq!(u64::from(date.weekday()), (day + 6) % 7);
    }
    assert_eq!(DateTime::from_timestamp(Timestamp(36_525 * Timestamp::DAY)), None, "2100");
    assert_eq!(DateTime::from_timestamp(Timestamp(u64::MAX / 2)), None);
}

#[test]
fn known_dates() {
    // 2026-12-22, a Tuesday, at 14:05:30.
    let date = DateTime::new(2026, 12, 22, 14, 5, 30).expect("real");
    assert_eq!((date.timestamp(), date.weekday()), (Timestamp(851_263_530), 2));
    assert_eq!(at(2000, 1, 1).weekday(), 6);
    assert_eq!(at(2028, 2, 29).timestamp().day() + 1, at(2028, 3, 1).timestamp().day());
}

#[test]
fn there_is_no_such_date_or_time() {
    for (y, mo, d, h, mi, s) in [
        (1999, 12, 31, 0, 0, 0),
        (2100, 1, 1, 0, 0, 0),
        (2026, 0, 1, 0, 0, 0),
        (2026, 13, 1, 0, 0, 0),
        (2026, 1, 0, 0, 0, 0),
        (2026, 1, 32, 0, 0, 0),
        (2026, 4, 31, 0, 0, 0),
        (2026, 2, 29, 0, 0, 0),
        (2028, 2, 30, 0, 0, 0),
        (2026, 1, 1, 24, 0, 0),
        (2026, 1, 1, 0, 60, 0),
        (2026, 1, 1, 0, 0, 60),
        (u16::MAX, u8::MAX, u8::MAX, u8::MAX, u8::MAX, u8::MAX),
    ] {
        assert_eq!(DateTime::new(y, mo, d, h, mi, s), None, "{y}-{mo}-{d} {h}:{mi}:{s}");
    }
}

#[test]
fn a_step_wraps_in_its_own_field() {
    let end = at(2099, 12, 31);
    assert_eq!(Field::ALL.map(|f| end.step(f, 1).get(f)), [2000, 1, 1, 0, 0]);
    let start = DateTime::new(2000, 1, 1, 0, 0, 0).expect("real");
    assert_eq!(Field::ALL.map(|f| start.step(f, -1).get(f)), [2099, 12, 31, 23, 59]);
    // The other fields stay.
    assert_eq!(end.step(Field::Minute, 1), DateTime::new(2099, 12, 31, 23, 0, 58).expect("real"));
    assert_eq!(end.step(Field::Minute, -10).get(Field::Minute), 49);
    assert_eq!(at(2026, 4, 25).step(Field::Day, 10).get(Field::Day), 5);
}

#[test]
fn a_day_the_month_lacks_becomes_its_last() {
    assert_eq!(at(2026, 1, 31).step(Field::Month, 1), at(2026, 2, 28));
    assert_eq!(at(2028, 1, 31).step(Field::Month, 1), at(2028, 2, 29));
    assert_eq!(at(2028, 2, 29).step(Field::Year, 1), at(2029, 2, 28));
    assert_eq!(at(2026, 5, 31).step(Field::Month, -1), at(2026, 4, 30));
}

#[test]
fn every_step_of_any_size_is_a_real_date() {
    for date in [DateTime::START, at(2000, 2, 29), at(2099, 12, 31)] {
        for field in Field::ALL {
            for delta in i8::MIN..=i8::MAX {
                let d = date.step(field, delta);
                assert_eq!(DateTime::new(d.year, d.month, d.day, d.hour, d.minute, d.second), Some(d), "{date:?} {field:?} {delta}");
            }
        }
    }
}
