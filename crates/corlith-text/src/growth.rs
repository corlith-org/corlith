//! A check that a step takes time in proportion to its input, for unit tests.

use std::time::{Duration, Instant};

/// Bytes of the smaller input; the larger is sixteen times as long.
const SMALL: usize = 8 * 1024;
/// Growth between the 16 of a linear step and the 256 of a quadratic one (four times either).
const MOST: f64 = 64.0;
/// Rounds measured before the first judgement, and in all.
const ROUNDS: (usize, usize) = (5, 40);

/// Fails if `step` takes much more than sixteen times as long for sixteen times the input
/// (`prefix`, then `unit` repeated, then `suffix`); a quadratic step takes 256 times as long.
pub(crate) fn assert_linear(prefix: &str, unit: &str, suffix: &str, step: impl Fn(&str)) {
    let input = |size: usize| format!("{prefix}{}{suffix}", unit.repeat(size / unit.len()));
    assert_linear_for(&format!("{unit:?}"), input, step);
}

/// As [`assert_linear`], for the inputs of about so many bytes that `input` makes.
pub(crate) fn assert_linear_for(name: &str, input: impl Fn(usize) -> String, step: impl Fn(&str)) {
    let (small, large) = (input(SMALL), input(16 * SMALL));
    let time = |input: &str| {
        let started = Instant::now();
        step(input);
        started.elapsed()
    };
    if let Err(grown) = judge(|| (time(&small), time(&large))) {
        panic!("{name}: sixteen times the input took {grown:.0} times as long");
    }
}

/// Compares the fastest run of each size, the two measured in turn. Other work on the machine
/// only ever adds time, so the fastest runs come closest to what the step takes; one slow run,
/// of either size, changes nothing. While the growth looks too great more rounds are measured,
/// so a machine that is busy for a moment does not fail the step.
fn judge(mut round: impl FnMut() -> (Duration, Duration)) -> Result<(), f64> {
    let (first, all) = ROUNDS;
    let mut fastest = (Duration::MAX, Duration::MAX);
    let mut grown = f64::INFINITY;
    for done in 1..=all {
        let (small, large) = round();
        fastest = (fastest.0.min(small), fastest.1.min(large));
        grown = fastest.1.as_secs_f64() / fastest.0.as_secs_f64().max(1e-9);
        if done >= first && grown < MOST {
            return Ok(());
        }
    }
    Err(grown)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rounds of a step growing `growth` times, with `stalled` telling which runs of a round
    /// (small, large) another program held up fifty times over.
    fn judged(growth: u32, stalled: impl Fn(usize) -> (bool, bool)) -> bool {
        let mut round = 0;
        judge(|| {
            let slow = |stalled: bool| if stalled { 50 } else { 1 };
            let (small, large) = stalled(round);
            round += 1;
            let unit = Duration::from_micros(10);
            (unit * slow(small), unit * growth * slow(large))
        })
        .is_ok()
    }

    #[test]
    fn a_stalled_run_neither_hides_a_quadratic_step_nor_fails_a_linear_one() {
        assert!(judged(16, |_| (false, false)));
        assert!(!judged(256, |_| (false, false)));
        // The small runs of most rounds.
        assert!(!judged(256, |round| (round % 5 != 0, false)));
        // The large runs of the first rounds, and of most.
        assert!(judged(16, |round| (false, round < 20)));
        assert!(judged(16, |round| (false, round % 5 != 0)));
        // All large runs but the first two: those stay the fastest.
        assert!(judged(16, |round| (false, round > 1)));
    }

    #[test]
    #[should_panic(expected = "sixteen times the input")]
    fn a_quadratic_step_is_found() {
        assert_linear("", "ab", "", |text| {
            let bytes = text.as_bytes();
            let mut sum = 0_u64;
            for end in (0..bytes.len()).step_by(1024) {
                sum += bytes[..end].iter().map(|&b| u64::from(b)).sum::<u64>();
            }
            std::hint::black_box(sum);
        });
    }
}
