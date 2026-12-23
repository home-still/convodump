//! Diarizer turns -> runs: the stretches of one speaker that are recognized one by one.
//!
//! Recognizing a whole recording and then handing its words to the turns they overlap puts the words
//! at every change of speaker on the wrong side, because a recognizer stamps a word a few tenths of a
//! second late. A run holds one voice, so whatever is recognized in it is that speaker's.

use crate::diarize::Turn;
use crate::error::Result;
use crate::pcm::{Pcm, SAMPLE_RATE_HZ};

/// How far before the limit a long run may be cut, looking for the quietest moment.
const CUT_SEARCH_S: f64 = 8.0;
const QUIET_WINDOW_S: f64 = 0.1;

/// One stretch of one speaker, in seconds from the start of the audio.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub start_s: f64,
    pub end_s: f64,
    pub speaker: String,
}

/// Consecutive turns of one speaker, with nobody else's between them and at most `gap_s` apart, are
/// one run. `turns` are sorted by start.
pub fn join_turns(turns: &[Turn], gap_s: f64) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for turn in turns {
        match runs.last_mut() {
            Some(run) if run.speaker == turn.speaker && turn.start_s - run.end_s <= gap_s => {
                run.end_s = run.end_s.max(turn.end_s);
            }
            _ => runs.push(Run {
                start_s: turn.start_s,
                end_s: turn.end_s,
                speaker: turn.speaker.clone(),
            }),
        }
    }
    runs
}

/// Runs longer than `max_s` cut into pieces, each at the quietest moment near the limit, so that a cut
/// does not land inside a word.
pub fn cut_long(runs: Vec<Run>, max_s: f64, pcm: &mut Pcm) -> Result<Vec<Run>> {
    let mut out = Vec::with_capacity(runs.len());
    for mut run in runs {
        while run.end_s - run.start_s > max_s {
            let limit = run.start_s + max_s;
            let from = (limit - CUT_SEARCH_S).max(run.start_s + max_s / 2.0);
            let cut = quietest(pcm, from, limit)?;
            out.push(Run {
                start_s: run.start_s,
                end_s: cut,
                speaker: run.speaker.clone(),
            });
            run.start_s = cut;
        }
        out.push(run);
    }
    Ok(out)
}

/// The middle of the quietest [`QUIET_WINDOW_S`] between two moments.
fn quietest(pcm: &mut Pcm, from_s: f64, to_s: f64) -> Result<f64> {
    let samples = pcm.stretch(from_s, to_s)?;
    let window = (QUIET_WINDOW_S * f64::from(SAMPLE_RATE_HZ)) as usize;
    let quiet = samples
        .windows(window)
        .step_by(window / 2)
        .enumerate()
        .min_by_key(|(_, w)| w.iter().map(|s| i64::from(*s).pow(2)).sum::<i64>())
        .map(|(i, _)| i);
    Ok(match quiet {
        Some(i) => from_s + (i * (window / 2) + window / 2) as f64 / f64::from(SAMPLE_RATE_HZ),
        None => to_s,
    })
}
