//! The card's size, from its CSD register (SD Physical Layer spec, 5.3).

/// The number of 512-byte blocks the card holds. `csd` is the 128-bit
/// register, the word with bits 127 to 96 first. `None` if the register
/// makes no sense or its version isn't known.
pub fn blocks(csd: [u32; 4]) -> Option<u32> {
    let bits = csd.iter().fold(0u128, |all, &word| all << 32 | u128::from(word));
    // Fits: every field below is at most 22 bits.
    let field = |high: u32, low: u32| (bits >> low) as u32 & ((1 << (high - low + 1)) - 1);
    match field(127, 126) {
        // Version 1, cards up to 2 GB: (C_SIZE + 1) * 2^(C_SIZE_MULT + 2)
        // units of 2^READ_BL_LEN bytes, which the spec limits to 512 to 2048.
        0 => {
            let unit = field(83, 80);
            if !(9..=11).contains(&unit) {
                return None;
            }
            // Fits: at most 2^12 * 2^9 * 2^2.
            Some((field(73, 62) + 1) << (field(49, 47) + 2) << (unit - 9))
        }
        // Version 2, SDHC and SDXC: C_SIZE + 1 units of 512 KB.
        1 => (field(69, 48) + 1).checked_mul(1024),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CSD with `value` at bit `low` for each pair.
    fn csd(fields: &[(u32, u32)]) -> [u32; 4] {
        let bits = fields.iter().fold(0u128, |all, &(low, value)| all | u128::from(value) << low);
        core::array::from_fn(|i| (bits >> (96 - 32 * i)) as u32)
    }

    #[test]
    fn sizes_of_real_cards() {
        // Version 2, a 32 GB card: C_SIZE 0xEE7F is 29.8 GiB.
        assert_eq!(blocks([0x400E_0032, 0x5B59_0000, 0xEE7F_7F80, 0x0A40_4055]), Some((0xEE7F + 1) * 1024));
        // 1 GB, version 1: C_SIZE 3919, C_SIZE_MULT 7, 512-byte units.
        assert_eq!(blocks(csd(&[(126, 0), (80, 9), (62, 3919), (47, 7)])), Some(3920 * 512));
        // 2 GB cards count in 1024-byte units.
        assert_eq!(blocks(csd(&[(126, 0), (80, 10), (62, 3919), (47, 7)])), Some(3920 * 1024));
    }

    #[test]
    fn the_largest_sizes_dont_overflow() {
        assert_eq!(blocks(csd(&[(126, 0), (80, 11), (62, 0xFFF), (47, 7)])), Some(4096 * 512 * 4));
        // 2 TB would need 2^32 blocks, one more than fits.
        assert_eq!(blocks(csd(&[(126, 1), (48, 0x3F_FFFF)])), None);
        assert_eq!(blocks(csd(&[(126, 1), (48, 0x3F_FFFE)])), Some(0xFFFF_FC00));
    }

    #[test]
    fn nonsense_has_no_size() {
        assert_eq!(blocks([u32::MAX; 4]), None, "version 4");
        assert_eq!(blocks([0; 4]), None, "1-byte units");
        assert_eq!(blocks(csd(&[(126, 2)])), None, "SDUC");
        assert_eq!(blocks(csd(&[(126, 0), (80, 15)])), None);
    }
}
