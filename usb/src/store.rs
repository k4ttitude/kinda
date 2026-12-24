//! Writing blocks so that an error isn't lost. An SD card takes the data,
//! then programs it, and reports a block it couldn't program only in its
//! answer to a later command. Reading that report clears it. So the report
//! has to be asked for before the next write, while the data is still there.

/// Writes with `write`, then asks with `stored` whether the card has it. If
/// not, and `retry` says the error may pass, both run once more.
pub fn store<C, E>(card: &mut C, write: impl Fn(&mut C) -> Result<(), E>, stored: impl Fn(&mut C) -> Result<(), E>, retry: impl Fn(&E) -> bool) -> Result<(), E> {
    write(card)?;
    match stored(card) {
        Err(e) if retry(&e) => {
            write(card)?;
            stored(card)
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum Error {
        Lost,
        Gone,
    }

    /// Takes every write, and fails to program those numbered in `bad`.
    #[derive(Default)]
    struct Card {
        bad: Vec<usize>,
        writes: usize,
        /// What the next status says; reading it clears it.
        report: bool,
        stored: Vec<u8>,
        gone: bool,
    }

    impl Card {
        fn write(&mut self, piece: u8) {
            if self.bad.contains(&self.writes) {
                self.report = true;
            } else {
                self.stored.push(piece);
            }
            self.writes += 1;
        }

        fn store(&mut self, piece: u8) -> Result<(), Error> {
            store(
                self,
                |c| {
                    c.write(piece);
                    Ok(())
                },
                |c| match (c.gone, core::mem::take(&mut c.report)) {
                    (true, _) => Err(Error::Gone),
                    (false, true) => Err(Error::Lost),
                    (false, false) => Ok(()),
                },
                |e| *e == Error::Lost,
            )
        }
    }

    #[test]
    fn a_piece_the_card_lost_is_written_again_before_the_next() {
        let mut card = Card { bad: [0].into(), ..Card::default() };
        assert!((1..=3).all(|piece| card.store(piece).is_ok()));
        assert_eq!(card.stored, [1, 2, 3]);
    }

    #[test]
    fn a_piece_lost_twice_is_an_error() {
        let mut card = Card { bad: [1, 2].into(), ..Card::default() };
        assert_eq!(card.store(1), Ok(()));
        assert_eq!(card.store(2), Err(Error::Lost));
        assert_eq!(card.writes, 3);
    }

    #[test]
    fn a_card_thats_gone_isnt_written_again() {
        let mut card = Card { gone: true, ..Card::default() };
        assert_eq!(card.store(1), Err(Error::Gone));
        assert_eq!(card.writes, 1);
    }
}
