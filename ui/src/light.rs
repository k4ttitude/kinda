//! The frontlight: what the pull-down sets, and the PWM duties that give it.
//!
//! The panel has two LED strings, cool and warm. The curve and the mix follow
//! freeink-sdk `FrontlightManager.cpp` (MIT), which matched the vendor's
//! firmware on this board, so a level looks the same as under CrossPoint.

use serde::{Deserialize, Serialize};

/// What the user set. Missing fields in a file take the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub on: bool,
    /// 1 to 100%.
    pub brightness: u8,
    /// 0 (cool) to 100% (warm).
    pub warmth: u8,
}

impl Default for Light {
    /// Off, with the values the pull-down shows when turned on.
    fn default() -> Self {
        Self { on: false, brightness: 40, warmth: 30 }
    }
}

/// One step of - and + in the pull-down.
pub const STEP: u8 = 5;

/// `value` moved by one step of `delta` to the next multiple of `|delta|`,
/// so steps stay on the grid the track's stops use: from 1%, + gives 5%.
pub fn step(value: u8, delta: i8) -> u8 {
    let size = delta.unsigned_abs().max(1);
    if delta > 0 {
        (value / size).saturating_add(1).saturating_mul(size).min(100)
    } else {
        value.saturating_sub(1) / size * size
    }
}

impl Light {
    /// Keeps the values in range, for a file that may hold anything.
    pub fn clamped(self) -> Self {
        Self { on: self.on, brightness: self.brightness.clamp(1, 100), warmth: self.warmth.min(100) }
    }

    /// The (cool, warm) duties out of `full`.
    pub fn duties(self, full: u32) -> (u32, u32) {
        if !self.on {
            return (0, 0);
        }
        let Light { brightness, warmth, .. } = self.clamped();
        // Brightness to duty before the split, so 1% keeps a duty of 1.
        let total = (full * u32::from(GAMMA[usize::from(brightness)]) + 32767) / 65535;
        let total = total.max(1);
        // The vendor's mix: the dominant string stays at the full level and
        // the other fades, so warmth 50% is both strings at full.
        let w = u32::from(warmth);
        let warm = (total * (2 * w).min(100) + 50) / 100;
        let cool = (total * (2 * (100 - w)).min(100) + 50) / 100;
        (cool, warm)
    }
}

/// Brightness percent to duty out of 65535, perceptually even
/// (freeink-sdk `GAMMA_TABLE`, MIT).
const GAMMA: [u16; 101] = [
    0, 32, 101, 197, 318, 460, 622, 803, 1001, 1217, 1449, 1697, 1960, 2237, 2529, 2835, 3155, 3488, 3834, 4193, 4565, 4949,
    5345, 5753, 6173, 6604, 7047, 7502, 7967, 8444, 8931, 9429, 9938, 10457, 10987, 11527, 12077, 12638, 13208, 13789, 14379,
    14979, 15588, 16208, 16836, 17474, 18122, 18779, 19445, 20120, 20804, 21497, 22200, 22911, 23631, 24360, 25097, 25843,
    26598, 27362, 28134, 28914, 29703, 30500, 31306, 32120, 32942, 33772, 34611, 35457, 36312, 37175, 38045, 38924, 39811,
    40705, 41608, 42518, 43436, 44361, 45295, 46236, 47185, 48141, 49105, 50076, 51055, 52042, 53036, 54037, 55046, 56062,
    57086, 58117, 59155, 60200, 61253, 62313, 63380, 64454, 65535,
];

#[cfg(test)]
mod tests {
    use super::*;

    const fn light(brightness: u8, warmth: u8) -> Light {
        Light { on: true, brightness, warmth }
    }

    #[test]
    fn matches_crosspoints_duties_at_10_bits() {
        // freeink-sdk test_metalioplus.cpp, as (cool, warm).
        assert_eq!(light(1, 50).duties(1023), (1, 1));
        assert_eq!(light(100, 50).duties(1023), (1023, 1023));
        assert_eq!(light(100, 25).duties(1023), (1023, 512));
        assert_eq!(light(100, 100).duties(1023), (0, 1023));
    }

    #[test]
    fn off_is_dark_and_one_percent_is_lit() {
        assert_eq!(Light { on: false, ..light(100, 50) }.duties(4000), (0, 0));
        let (cool, warm) = light(1, 0).duties(4000);
        assert_eq!((cool, warm), (2, 0));
    }

    #[test]
    fn brighter_is_never_dimmer() {
        let mut last = 0;
        for b in 1..=100 {
            let (cool, _) = light(b, 0).duties(4000);
            assert!(cool >= last, "{b}%");
            last = cool;
        }
        assert_eq!(last, 4000);
    }

    #[test]
    fn steps_stay_on_the_five_percent_grid() {
        assert_eq!(step(1, 5), 5);
        assert_eq!(step(5, 5), 10);
        assert_eq!(step(7, 5), 10);
        assert_eq!(step(100, 5), 100);
        assert_eq!(step(10, -5), 5);
        assert_eq!(step(7, -5), 5);
        assert_eq!(step(5, -5), 0);
        assert_eq!(step(0, -5), 0);
    }

    #[test]
    fn a_partial_light_in_a_file_keeps_the_rest() {
        let light: Light = serde_json::from_str(r#"{"on":true}"#).unwrap();
        assert_eq!(light, Light { on: true, ..Light::default() });
    }

    #[test]
    fn values_from_a_file_are_clamped() {
        assert_eq!(Light { on: true, brightness: 0, warmth: 200 }.clamped(), light(1, 100));
        assert_eq!(Light { on: true, brightness: 250, warmth: 0 }.duties(100), (100, 0));
    }
}
