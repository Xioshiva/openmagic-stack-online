//! Turns the packets of sound that Discord sends into samples.
//!
//! The library for Discord's voice channels, songbird, can do this as well. But in version 0.6.1
//! it also decodes the few bytes that end-to-end encryption adds behind a packet, and then the
//! loudness is wrong.

use crate::matching::User;
use opus2::{Channels, Decoder};
use std::collections::HashMap;

const RATE: u32 = 48000;
/// The longest packet that there can be has 120 milliseconds.
const LONGEST: usize = RATE as usize * 120 / 1000;

/// The streams of sound in one voice channel. Samples stay until the next [`Sounds::take`].
#[derive(Default)]
pub struct Sounds(HashMap<u32, Stream>);

struct Stream {
    user: User,
    decoder: Decoder,
    samples: Vec<i16>,
}

impl Sounds {
    /// Discord numbers the streams, and says once whose they are. Nobody has two.
    pub fn belongs(&mut self, stream: u32, user: User) {
        self.0.retain(|number, s| (*number == stream) == (s.user == user));
        if let Ok(decoder) = Decoder::new(RATE, Channels::Mono) {
            let samples = Vec::new();
            self.0.entry(stream).or_insert(Stream { user, decoder, samples });
        }
    }

    pub fn owner(&self, stream: u32) -> Option<User> {
        self.0.get(&stream).map(|s| s.user)
    }

    /// Takes the next packet of a stream. One that is broken is left out.
    pub fn decode(&mut self, stream: u32, packet: &[u8]) {
        let Some(stream) = self.0.get_mut(&stream) else { return };
        let old = stream.samples.len();
        stream.samples.resize(old + LONGEST, 0);
        let new = stream.decoder.decode(packet, &mut stream.samples[old..], false);
        stream.samples.truncate(old + new.unwrap_or(0));
    }

    /// What everybody has said since the last time.
    pub fn take(&mut self) -> Vec<(User, Vec<i16>)> {
        let spoke = self.0.values_mut().filter(|s| !s.samples.is_empty());
        spoke.map(|s| (s.user, std::mem::take(&mut s.samples))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loudness::{level, power};
    use opus2::{Application, Encoder};

    /// Twenty milliseconds of a tone, packed as Discord's own program does it.
    fn packet(encoder: &mut Encoder, loudness: f32) -> Vec<u8> {
        let wave = |i| (i as f32 * 0.05).sin() * loudness * 32767.0;
        let both = (0..960).flat_map(|i| [wave(i) as i16; 2]);
        encoder.encode_vec(&both.collect::<Vec<_>>(), 1500).unwrap()
    }

    #[test]
    fn packets_become_loudness() {
        let mut encoder = Encoder::new(RATE, Channels::Stereo, Application::Voip).unwrap();
        let mut sounds = Sounds::default();
        sounds.belongs(7, 1);
        for _ in 0..10 {
            sounds.decode(7, &packet(&mut encoder, 0.1));
        }
        let heard = sounds.take();
        assert_eq!((heard.len(), heard[0].0, heard[0].1.len()), (1, 1, 9600));
        // A tone at a tenth of the full scale has -23 decibels.
        let level = level(power(&heard[0].1[4800..]));
        assert!((0.68..0.78).contains(&level), "{level}");
        assert!(sounds.take().is_empty());
    }

    #[test]
    fn streams_have_one_owner() {
        let mut encoder = Encoder::new(RATE, Channels::Stereo, Application::Voip).unwrap();
        let mut sounds = Sounds::default();
        sounds.decode(7, &packet(&mut encoder, 0.1));
        assert!(sounds.take().is_empty(), "nobody knows whose that is");
        sounds.belongs(7, 1);
        sounds.belongs(8, 2);
        // The first one has come back with a new number.
        sounds.belongs(9, 1);
        assert_eq!([7, 8, 9].map(|n| sounds.owner(n)), [None, Some(2), Some(1)]);
        // And the number has gone to somebody else.
        sounds.belongs(9, 3);
        assert_eq!([8, 9].map(|n| sounds.owner(n)), [Some(2), Some(3)]);
        // Said again, it changes nothing.
        sounds.decode(8, &packet(&mut encoder, 0.1));
        sounds.belongs(8, 2);
        sounds.decode(8, &[255; 5]);
        assert_eq!(sounds.take().len(), 1);
    }
}
