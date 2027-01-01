//! How loud somebody speaks, as a number from 0 to 1, and when to tell it.

use std::time::{Duration, Instant};

/// Decibels below full scale. Up to here it is silence.
const QUIET: f32 = -45.0;
/// From here on a mouth is wide open.
const LOUD: f32 = -15.0;
/// At most eight messages a second.
const PACE: Duration = Duration::from_millis(125);
/// A mouth stays open for this long, so that it does not close between words.
const HOLD: Duration = Duration::from_millis(200);
/// The server takes a second without news as silence, so an unchanged level is said again.
const AGAIN: Duration = Duration::from_millis(500);

/// The mean of the squares, where 1 is as loud as it gets.
pub fn power(samples: &[i16]) -> f32 {
    let sum: f64 = samples.iter().map(|s| (f64::from(*s) / 32768.0).powi(2)).sum();
    (sum / samples.len().max(1) as f64) as f32
}

/// From 0 to 1, rounded to two digits as the server does it.
pub fn level(power: f32) -> f32 {
    let decibels = 10.0 * power.max(1e-10).log10();
    let level = (decibels - QUIET) / (LOUD - QUIET);
    (level.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

/// What the others were last told about one speaker.
#[derive(Debug, Default)]
pub struct Mouth {
    told: f32,
    told_at: Option<Instant>,
    heard_at: Option<Instant>,
    /// The sum since the last look, and of how many pieces.
    power: f32,
    pieces: u16,
}

impl Mouth {
    /// Takes the next piece of sound, 20 milliseconds or so, or a power of 0 if there
    /// was none. Returns the level if it is time to tell it.
    pub fn hear(&mut self, now: Instant, power: f32) -> Option<f32> {
        let since = |at: Option<Instant>| at.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        if level(power) > 0.0 {
            self.heard_at = Some(now);
        }
        self.power += power;
        self.pieces += 1;
        if since(self.told_at) < PACE {
            return None;
        }
        let mut level = level(self.power / f32::from(self.pieces));
        (self.power, self.pieces) = (0.0, 0);
        if level == 0.0 && since(self.heard_at) < HOLD {
            level = self.told;
        }
        let again = level > 0.0 && since(self.told_at) >= AGAIN;
        if level == self.told && !again {
            return None;
        }
        (self.told, self.told_at) = (level, Some(now));
        Some(level)
    }

    pub fn is_open(&self) -> bool {
        self.told > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 20 milliseconds of a tone. A sine is 3 decibels quieter than its peak.
    fn tone(peak_decibels: f32) -> Vec<i16> {
        let peak = 32767.0 * 10f32.powf(peak_decibels / 20.0);
        let wave = |i| (i as f32 / 48_000.0 * 400.0 * std::f32::consts::TAU).sin();
        (0..960).map(|i| (peak * wave(i)) as i16).collect()
    }

    /// Plays pieces of sound and returns what was told, with the time in milliseconds.
    fn play(mouth: &mut Mouth, pieces: impl IntoIterator<Item = f32>) -> Vec<(u64, f32)> {
        let start = Instant::now();
        let time = |i| i as u64 * 20;
        let heard = pieces.into_iter().enumerate();
        heard
            .filter_map(|(i, p)| Some((time(i), mouth.hear(start + Duration::from_millis(time(i)), p)?)))
            .collect()
    }

    #[test]
    fn decibels_become_levels() {
        let of = |decibels: f32| level(power(&tone(decibels + 3.01)));
        assert_eq!(of(-45.5), 0.0);
        assert!((of(-30.0) - 0.5).abs() < 0.02, "{}", of(-30.0));
        assert!((of(-15.0) - 1.0).abs() < 0.02, "{}", of(-15.0));
        assert_eq!(of(-5.0), 1.0);
        assert_eq!(level(power(&[i16::MIN; 960])), 1.0);
        assert_eq!(level(power(&[0; 960])), 0.0);
        assert_eq!(level(power(&[])), 0.0);
    }

    #[test]
    fn opens_at_once_and_closes_once() {
        let loud = power(&tone(-20.0));
        let told = play(&mut Mouth::default(), [vec![loud; 10], vec![0.0; 500]].concat());
        assert_eq!(told[0].0, 0);
        assert!(told[0].1 > 0.5);
        let (at, last) = told[told.len() - 1];
        assert_eq!(last, 0.0);
        assert!((380..=500).contains(&at), "closed after {at} ms");
        assert_eq!(told.iter().filter(|(_, l)| *l == 0.0).count(), 1);
    }

    #[test]
    fn stays_open_between_words() {
        let loud = power(&tone(-20.0));
        let word = [vec![loud; 15], vec![0.0; 8]].concat();
        let told = play(&mut Mouth::default(), word.repeat(20));
        assert!(told.iter().all(|(_, l)| *l > 0.0), "{told:?}");
    }

    #[test]
    fn tells_at_most_eight_times_a_second() {
        let pieces = (0..500).map(|i| power(&tone(-40.0 + (i * 7 % 30) as f32)));
        let told = play(&mut Mouth::default(), pieces);
        for (i, (at, _)) in told.iter().enumerate() {
            let in_a_second = told[i..].iter().take_while(|(t, _)| *t < at + 1000).count();
            assert!(in_a_second <= 8, "{in_a_second} from {at} ms on");
        }
        assert!(told.len() > 60);
    }

    /// The server closes a mouth that it hears nothing about for a second.
    #[test]
    fn an_even_tone_is_told_again() {
        let told = play(&mut Mouth::default(), vec![power(&tone(-20.0)); 200]);
        assert!(told.len() >= 7);
        assert!(told.windows(2).all(|w| w[1].0 - w[0].0 <= 600), "{told:?}");
    }

    #[test]
    fn silence_is_not_worth_a_word() {
        assert_eq!(play(&mut Mouth::default(), vec![power(&tone(-50.0)); 100]), []);
    }
}
