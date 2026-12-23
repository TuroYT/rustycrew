//! How long to wait before connecting again.

const FIRST_MS: f64 = 400.0;
const LONGEST_MS: f64 = 15_000.0;

/// Doubles from 0.4 s up to 15 s. `random` in `0..1` shortens the wait by up to half,
/// so that many clients do not come back at the same instant.
pub fn delay_ms(attempt: u32, random: f64) -> f64 {
    let doubled = FIRST_MS * 2_f64.powi(attempt.min(16) as i32);
    let ceiling = doubled.min(LONGEST_MS);
    ceiling * (0.5 + 0.5 * random.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_to_a_ceiling_and_stay_within_their_jitter() {
        assert_eq!(delay_ms(0, 1.0), 400.0);
        assert_eq!(delay_ms(0, 0.0), 200.0);
        assert_eq!(delay_ms(3, 1.0), 3200.0);
        assert_eq!(delay_ms(6, 1.0), 15_000.0);
        assert_eq!(delay_ms(u32::MAX, 0.0), 7_500.0);
        assert_eq!(delay_ms(1, 7.0), 800.0);
    }
}
