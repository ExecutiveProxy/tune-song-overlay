//! The size of the dot in the ring, from the loudness of the music (DESIGN.md §3.1).
//! Pure logic: the caller gives the newest sound, one slice for each tick.

/// The largest dot. 0 is the smallest one.
const MAX: u8 = 3;
/// Quieter than this is silence.
const FLOOR_DB: f32 = -60.0;
/// The smallest range from quiet to loud. Music at one steady level keeps a medium dot, and
/// small changes in it do not become big jumps.
const MIN_RANGE_DB: f32 = 6.0;
/// How far the loudest and the quietest level move to each other in a tick (50 ms), so the
/// dot uses its full range again some seconds after a loud or a quiet part.
const DRIFT_DB: f32 = 0.1;

/// Follows the music between its own quiet and loud, so the dot beats the same for a quiet
/// film score and for a loud video.
#[derive(Default)]
pub struct Level {
    /// The quietest and the loudest level of the last seconds, in dB.
    range: Option<(f32, f32)>,
    size: u8,
}

impl Level {
    /// The dot's size for the newest sound. It grows at once and shrinks one size each tick.
    pub fn tick(&mut self, samples: &[f32]) -> u8 {
        let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
        let db = (10.0 * power.log10()).max(FLOOR_DB);
        let (low, high) = self.range.unwrap_or((db, db));
        let (low, high) = ((low + DRIFT_DB).min(db), (high - DRIFT_DB).max(db));
        self.range = Some((low, high));

        let range = (high - low).max(MIN_RANGE_DB);
        let start = (low + high - range) / 2.0;
        let size = ((db - start) / range * f32::from(MAX)).round() as u8;
        self.size = size.max(self.size.saturating_sub(1)).min(MAX);
        self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(level: &mut Level, amplitudes: &[f32]) -> Vec<u8> {
        amplitudes.iter().map(|&a| level.tick(&[a; 800])).collect()
    }

    #[test]
    fn a_beat_grows_the_dot_at_once_and_lets_it_shrink() {
        let mut level = Level::default();
        run(&mut level, &[0.02; 10]);
        assert_eq!(
            run(&mut level, &[0.5, 0.02, 0.02, 0.02, 0.02]),
            [3, 2, 1, 0, 0]
        );
    }

    #[test]
    fn quiet_and_loud_music_beat_the_same() {
        let beat = [0.02, 0.02, 0.02, 0.2, 0.02, 0.02, 0.02, 0.2];
        let quiet = beat.map(|a| a / 20.0);
        assert_eq!(
            run(&mut Level::default(), &beat),
            run(&mut Level::default(), &quiet)
        );
    }

    #[test]
    fn a_steady_level_is_a_medium_dot_and_silence_is_no_error() {
        assert_eq!(run(&mut Level::default(), &[0.3; 4]), [2; 4]);
        assert_eq!(run(&mut Level::default(), &[0.0; 4]), [2; 4]);
        assert_eq!(Level::default().tick(&[]), 2);
    }
}
