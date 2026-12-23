//! How each turn was said: its pitch, how much the pitch moves, and its level, each against the same
//! speaker's usual voice in the same recording.
//!
//! The pitch is Boersma's autocorrelation method with his path finder, on the sound with its high
//! frequencies faded out, as Praat's "filtered autocorrelation" does it and with that method's defaults.
//! Only frames in which nobody else speaks are counted, since one microphone cannot tell two voices'
//! pitch apart. Nothing here names a feeling.

use crate::error::Result;
use crate::models::{Segment, Speaker, TurnVoice, UsualVoice};
use crate::pcm::{Pcm, SAMPLE_RATE_HZ};
use crate::timecode::round_s;

// doi: Boersma 1993, "Accurate short-term analysis of the fundamental frequency and the
// harmonics-to-noise ratio of a sampled sound", IFA Proceedings 17, 97-110 (it has no DOI).
const FLOOR_HZ: f32 = 75.0;
const TOP_HZ: f32 = 800.0;
/// What is left of a frequency at the top; below it the fade is a bell curve.
const LEFT_AT_TOP: f32 = 0.03;
/// Faded like that, every second sample holds all there is, for a quarter of the work.
const KEPT_EVERY: usize = 2;
const RATE_HZ: f32 = SAMPLE_RATE_HZ as f32 / KEPT_EVERY as f32;
const PERIODS_PER_WINDOW: f32 = 3.0;
const HOP_S: f64 = 0.01;
const SILENCE_THRESHOLD: f32 = 0.09;
const VOICING_THRESHOLD: f32 = 0.5;
const OCTAVE_COST: f32 = 0.055;
const OCTAVE_JUMP_COST: f32 = 0.35;
const VOICED_UNVOICED_COST: f32 = 0.14;
const CANDIDATES_MAX: usize = 15;

/// A turn needs this much voiced speech of its own, and a speaker this much in all, to be measured.
const TURN_VOICED_MIN_S: f64 = 0.3;
const SPEAKER_VOICED_MIN_S: f64 = 10.0;
/// One voice keeps mostly within half an octave of its usual pitch. A speaker whose frames do not is
/// noise read as pitch, or two people, and is not measured.
const HALF_AN_OCTAVE_ST: f64 = 6.0;
const NEAR_USUAL_MIN: f64 = 0.75;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const FULL_SCALE: f32 = 32768.0;

/// One voiced frame: its pitch and its level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Voiced {
    pub at_s: f64,
    pub pitch_hz: f32,
    pub level_db: f32,
}

#[derive(Clone, Copy)]
struct Candidate {
    hz: f32, // 0 when unvoiced
    strength: f32,
}

pub struct PitchTracker {
    fade: Vec<f32>,
    window: Vec<f32>,
    window_autocorrelation: Vec<f32>,
    hop: usize,
    lag_min: usize,
    lag_max: usize,
}

impl Default for PitchTracker {
    fn default() -> Self {
        let size = (PERIODS_PER_WINDOW / FLOOR_HZ * RATE_HZ) as usize;
        let window: Vec<f32> = (0..size)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / size as f32).cos())
            .collect();
        let lag_max = (RATE_HZ / FLOOR_HZ) as usize + 1;
        let window_autocorrelation = autocorrelation(&window, lag_max + 1);
        Self {
            fade: fade(),
            window,
            window_autocorrelation,
            hop: (HOP_S * f64::from(RATE_HZ)) as usize,
            lag_min: (RATE_HZ / TOP_HZ) as usize,
            lag_max,
        }
    }
}

/// One half of the bell curve in time that fades frequencies by exp(-a (f / TOP_HZ)^2).
fn fade() -> Vec<f32> {
    const WIDTHS_KEPT: f32 = 4.0;
    let a = -LEFT_AT_TOP.ln();
    let width = SAMPLE_RATE_HZ as f32 / TOP_HZ * (a / 2.0).sqrt() / std::f32::consts::PI;
    let bell: Vec<f32> = (0..=(WIDTHS_KEPT * width) as usize)
        .map(|i| (-0.5 * (i as f32 / width).powi(2)).exp())
        .collect();
    let whole = 2.0 * bell.iter().sum::<f32>() - bell[0];
    bell.iter().map(|v| v / whole).collect()
}

/// Summed in lanes, which the compiler turns into vector instructions; a plain float sum it may not.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 8;
    let mut sums = [0.0f32; LANES];
    let (a_lanes, b_lanes) = (a.chunks_exact(LANES), b.chunks_exact(LANES));
    let rest: f32 = a_lanes
        .remainder()
        .iter()
        .zip(b_lanes.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (x, y) in a_lanes.zip(b_lanes) {
        for lane in 0..LANES {
            sums[lane] += x[lane] * y[lane];
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// Normalized so that lag 0 is 1; all zeros for a silent frame.
fn autocorrelation(x: &[f32], lags: usize) -> Vec<f32> {
    let whole = dot(x, x);
    if whole <= 0.0 {
        return vec![0.0; lags + 1];
    }
    (0..=lags)
        .map(|lag| dot(&x[..x.len() - lag], &x[lag..]) / whole)
        .collect()
}

impl PitchTracker {
    /// The sound without its high frequencies, every `KEPT_EVERY`th sample of it.
    fn faded(&self, x: &[f32]) -> Vec<f32> {
        let reach = self.fade.len() - 1;
        let mut wide = vec![0.0; x.len() + 2 * reach];
        wide[reach..reach + x.len()].copy_from_slice(x);
        (reach..reach + x.len())
            .step_by(KEPT_EVERY)
            .map(|i| {
                self.fade[1..]
                    .iter()
                    .enumerate()
                    .fold(self.fade[0] * wide[i], |sum, (k, w)| {
                        sum + w * (wide[i - 1 - k] + wide[i + 1 + k])
                    })
            })
            .collect()
    }

    /// The voiced frames of a stretch that starts `from_s` into the recording.
    pub fn track(&self, samples: &[i16], from_s: f64) -> Vec<Voiced> {
        let size = self.window.len();
        if samples.len() < size * KEPT_EVERY {
            return Vec::new();
        }
        let heard: Vec<f32> = samples.iter().map(|s| f32::from(*s) / FULL_SCALE).collect();
        let x = self.faded(&heard);
        let mean = x.iter().sum::<f32>() / x.len() as f32;
        let global_peak = x.iter().fold(0.0f32, |m, v| m.max((v - mean).abs()));
        if global_peak <= 0.0 {
            return Vec::new();
        }
        let starts: Vec<usize> = (0..=x.len() - size).step_by(self.hop).collect();
        let frames: Vec<Vec<Candidate>> = starts
            .iter()
            .map(|&at| self.candidates(&x[at..at + size], global_peak))
            .collect();
        starts
            .iter()
            .zip(best_path(&frames))
            .filter(|(_, hz)| *hz > 0.0)
            .map(|(&at, pitch_hz)| {
                let frame = &heard[at * KEPT_EVERY..((at + size) * KEPT_EVERY).min(heard.len())];
                let power = dot(frame, frame) / frame.len() as f32;
                Voiced {
                    at_s: from_s + (at + size / 2) as f64 / f64::from(RATE_HZ),
                    pitch_hz,
                    level_db: 10.0 * power.max(f32::MIN_POSITIVE).log10(),
                }
            })
            .collect()
    }

    fn candidates(&self, frame: &[f32], global_peak: f32) -> Vec<Candidate> {
        let mean = frame.iter().sum::<f32>() / frame.len() as f32;
        let shaped: Vec<f32> = frame
            .iter()
            .zip(&self.window)
            .map(|(v, w)| (v - mean) * w)
            .collect();
        // How loud the frame is at its middle, over one longest period: its edges belong to its neighbours.
        let (middle, half) = (frame.len() / 2, self.lag_max / 2);
        let local_peak = shaped[middle - half..middle + half]
            .iter()
            .fold(0.0f32, |m, v| m.max(v.abs()));
        let quiet =
            2.0 - (local_peak / global_peak) / (SILENCE_THRESHOLD / (1.0 + VOICING_THRESHOLD));
        let mut found = vec![Candidate {
            hz: 0.0,
            strength: VOICING_THRESHOLD + quiet.max(0.0),
        }];
        let raw = autocorrelation(&shaped, self.lag_max + 1);
        let r: Vec<f32> = raw
            .iter()
            .zip(&self.window_autocorrelation)
            .map(|(a, w)| a / w)
            .collect();
        for lag in self.lag_min.max(1)..=self.lag_max {
            let (before, here, after) = (r[lag - 1], r[lag], r[lag + 1]);
            if here <= before || here < after || here < 0.5 * VOICING_THRESHOLD {
                continue;
            }
            let curve = 2.0 * here - before - after;
            let shift = if curve > 0.0 {
                0.5 * (after - before) / curve
            } else {
                0.0
            };
            let hz = RATE_HZ / (lag as f32 + shift);
            if !(FLOOR_HZ..=TOP_HZ).contains(&hz) {
                continue;
            }
            // A peak above 1 is an artefact of the interpolation; Boersma reflects it.
            let mut height = here + 0.25 * (after - before) * shift;
            if height > 1.0 {
                height = 1.0 / height;
            }
            found.push(Candidate {
                hz,
                strength: height - OCTAVE_COST * (TOP_HZ / hz).log2(),
            });
        }
        if found.len() > CANDIDATES_MAX {
            found[1..].sort_by(|a, b| b.strength.total_cmp(&a.strength));
            found.truncate(CANDIDATES_MAX);
        }
        found
    }
}

/// The cheapest way through the frames' candidates; 0 where the way is unvoiced.
fn best_path(frames: &[Vec<Candidate>]) -> Vec<f32> {
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    let mut score: Vec<f32> = first.iter().map(|c| c.strength).collect();
    let mut came_from: Vec<Vec<usize>> = Vec::with_capacity(frames.len());
    for pair in frames.windows(2) {
        let (before, now) = (&pair[0], &pair[1]);
        let mut best = vec![f32::NEG_INFINITY; now.len()];
        let mut from = vec![0usize; now.len()];
        for (j, to) in now.iter().enumerate() {
            for (i, was) in before.iter().enumerate() {
                let cost = match (was.hz > 0.0, to.hz > 0.0) {
                    (true, true) => OCTAVE_JUMP_COST * (was.hz / to.hz).log2().abs(),
                    (false, false) => 0.0,
                    _ => VOICED_UNVOICED_COST,
                };
                let total = score[i] - cost + to.strength;
                if total > best[j] {
                    best[j] = total;
                    from[j] = i;
                }
            }
        }
        came_from.push(from);
        score = best;
    }
    let mut at = (0..score.len())
        .max_by(|&a, &b| score[a].total_cmp(&score[b]))
        .unwrap_or(0);
    let mut way = vec![0.0; frames.len()];
    for t in (0..frames.len()).rev() {
        way[t] = frames[t][at].hz;
        if t > 0 {
            at = came_from[t - 1][at];
        }
    }
    way
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    let at = share * (sorted.len() - 1) as f64;
    let (low, high) = (at.floor() as usize, at.ceil() as usize);
    sorted[low] + (sorted[high] - sorted[low]) * (at - low as f64)
}

fn sorted(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    v
}

fn semitones(hz: f64, usual_hz: f64) -> f64 {
    SEMITONES_PER_OCTAVE * (hz / usual_hz).log2()
}

fn tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// Measures every turn and each speaker's usual voice.
pub fn measure(pcm: &mut Pcm, segments: &mut [Segment], speakers: &mut [Speaker]) -> Result<()> {
    let tracker = PitchTracker::default();
    let mut frames: Vec<Vec<Voiced>> = Vec::with_capacity(segments.len());
    for segment in segments.iter() {
        let samples = pcm.stretch(segment.start_s, segment.end_s)?;
        let mut voiced = tracker.track(&samples, segment.start_s);
        if segment.overlap_s > 0.0 {
            let others: Vec<(f64, f64)> = segments
                .iter()
                .filter(|s| {
                    s.speaker != segment.speaker
                        && s.start_s < segment.end_s
                        && s.end_s > segment.start_s
                })
                .map(|s| (s.start_s, s.end_s))
                .collect();
            voiced.retain(|f| {
                !others
                    .iter()
                    .any(|(from, to)| (*from..=*to).contains(&f.at_s))
            });
        }
        frames.push(voiced);
    }

    for speaker in speakers {
        let own: Vec<usize> = (0..segments.len())
            .filter(|&i| segments[i].speaker == speaker.id)
            .collect();
        let all = || own.iter().flat_map(|&i| &frames[i]);
        let voiced_s = all().count() as f64 * HOP_S;
        if voiced_s < SPEAKER_VOICED_MIN_S {
            continue;
        }
        let usual_hz = percentile(&sorted(all().map(|f| f64::from(f.pitch_hz))), 0.5);
        let near = all()
            .filter(|f| semitones(f64::from(f.pitch_hz), usual_hz).abs() <= HALF_AN_OCTAVE_ST)
            .count();
        if (near as f64) < NEAR_USUAL_MIN * all().count() as f64 {
            continue;
        }
        let usual_db = percentile(&sorted(all().map(|f| f64::from(f.level_db))), 0.5);
        speaker.voice = Some(UsualVoice {
            pitch_hz: tenth(usual_hz),
            voiced_s: round_s(voiced_s),
        });
        for i in own {
            if (frames[i].len() as f64) * HOP_S < TURN_VOICED_MIN_S {
                continue;
            }
            let pitch = sorted(
                frames[i]
                    .iter()
                    .map(|f| semitones(f64::from(f.pitch_hz), usual_hz)),
            );
            let level = sorted(frames[i].iter().map(|f| f64::from(f.level_db)));
            segments[i].voice = Some(TurnVoice {
                pitch_st: tenth(percentile(&pitch, 0.5)),
                range_st: tenth(percentile(&pitch, 0.9) - percentile(&pitch, 0.1)),
                level_db: tenth(percentile(&level, 0.5) - usual_db),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: impl Fn(f64) -> f64, seconds: f64, loud: f64) -> Vec<i16> {
        let rate = f64::from(SAMPLE_RATE_HZ);
        let mut phase = 0.0f64;
        (0..(seconds * rate) as usize)
            .map(|i| {
                phase += std::f64::consts::TAU * hz(i as f64 / rate) / rate;
                // A few harmonics, as a voice has, with the second stronger than the first.
                let v = 0.5 * phase.sin() + 0.8 * (2.0 * phase).sin() + 0.4 * (3.0 * phase).sin();
                (v / 1.7 * loud * 32000.0) as i16
            })
            .collect()
    }

    fn middle(frames: &[Voiced]) -> f64 {
        percentile(&sorted(frames.iter().map(|f| f64::from(f.pitch_hz))), 0.5)
    }

    #[test]
    fn a_steady_voice_is_measured_within_a_tenth_of_a_semitone() {
        let tracker = PitchTracker::default();
        for hz in [85.0, 110.0, 180.0, 240.0, 410.0] {
            let frames = tracker.track(&tone(|_| hz, 1.0, 0.3), 0.0);
            assert!(frames.len() > 90, "{hz}: {} frames", frames.len());
            let off = semitones(middle(&frames), hz).abs();
            assert!(off < 0.1, "{hz} Hz read {off} semitones off");
        }
    }

    #[test]
    fn a_rising_voice_is_followed_without_octave_jumps() {
        let frames = PitchTracker::default().track(&tone(|t| 120.0 + 120.0 * t, 1.0, 0.3), 2.0);
        assert!(frames.windows(2).all(|p| semitones(
            f64::from(p[1].pitch_hz),
            f64::from(p[0].pitch_hz)
        )
        .abs()
            < 1.0));
        assert!(frames[0].at_s >= 2.0 && frames[0].pitch_hz < 130.0);
        assert!(frames[frames.len() - 1].pitch_hz > 225.0);
    }

    #[test]
    fn silence_and_noise_are_not_voiced() {
        let tracker = PitchTracker::default();
        assert!(tracker.track(&vec![0; 16000], 0.0).is_empty());
        let mut seed = 7u32;
        let noise: Vec<i16> = (0..16000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 16) as i32 - 32768) as i16 / 4
            })
            .collect();
        let frames = tracker.track(&noise, 0.0);
        assert!(frames.len() < 10, "{} frames of noise voiced", frames.len());
    }

    #[test]
    fn a_stretch_of_any_length_is_measured_to_its_end() {
        let tracker = PitchTracker::default();
        let long = tone(|_| 150.0, 0.2, 0.3);
        for samples in 640..=970 {
            tracker.track(&long[..samples], 0.0);
        }
    }

    #[test]
    fn a_stretch_shorter_than_a_window_is_empty() {
        assert!(PitchTracker::default().track(&[100; 100], 0.0).is_empty());
    }
}
