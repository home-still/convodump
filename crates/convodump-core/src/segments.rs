//! Runs and what was heard in them -> [`Transcript`].
//!
//! One run is one segment, and every word of a segment is its speaker's: the words were heard in that
//! speaker's stretch of the audio, so there is nothing to hand out and nothing to lose. A run in which
//! nothing was recognized (a laugh, a sigh, a murmur) stays a segment with no words, because the
//! segments are also the timeline of who spoke when.

use crate::align::Heard;
use crate::models::{Segment, Speaker, Transcript, Word};
use crate::runs::Run;
use crate::timecode::{round_s, timecode};

/// Decimals of a confidence: a share of a turn's words is no finer than this.
const CONFIDENCE_SCALE: f64 = 100.0;

/// `heard` holds one entry per run, in order.
pub fn build_transcript(
    runs: &[Run],
    heard: Vec<Vec<Heard>>,
    languages: Vec<String>,
    duration_s: f64,
) -> Transcript {
    // Labels in order of appearance -> `S1..Sn`; a voice that comes back keeps the id it first took.
    let mut labels: Vec<&str> = Vec::new();
    for run in runs {
        if !labels.contains(&run.speaker.as_str()) {
            labels.push(&run.speaker);
        }
    }
    let id_of = |label: &str| -> String {
        let at = labels
            .iter()
            .position(|l| *l == label)
            .unwrap_or(labels.len());
        format!("S{}", at + 1)
    };

    let mut words: Vec<Word> = Vec::new();
    let mut segments: Vec<Segment> = Vec::with_capacity(runs.len());
    for (index, (run, said)) in runs.iter().zip(heard).enumerate() {
        let speaker = id_of(&run.speaker);
        let first = words.len() as u32;
        let text = said
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let judged = said.iter().filter(|w| w.agreed.is_some()).count();
        let agreed = said.iter().filter(|w| w.agreed == Some(true)).count();
        for word in said {
            words.push(Word {
                index: words.len() as u32,
                text: word.text,
                start_s: round_s(word.start_s),
                end_s: round_s(word.end_s),
                agreed: word.agreed,
                speaker: speaker.clone(),
            });
        }
        let past = words.len() as u32;
        let (start_s, end_s) = (round_s(run.start_s), round_s(run.end_s));
        segments.push(Segment {
            index: index as u32,
            speaker,
            start_s,
            end_s,
            start_tc: timecode(start_s),
            end_tc: timecode(end_s),
            duration_s: round_s(end_s - start_s),
            gap_s: gap_before(runs, index).map(round_s),
            overlap_s: round_s(overlap_of(runs, index)),
            confidence: (judged > 0).then(|| {
                (agreed as f64 / judged as f64 * CONFIDENCE_SCALE).round() / CONFIDENCE_SCALE
            }),
            text,
            text_repaired: None,
            first_word: (past > first).then_some(first),
            last_word: (past > first).then(|| past - 1),
            voice: None,
            emotion: None,
            sentiment: None,
        });
    }

    let speakers = labels
        .iter()
        .enumerate()
        .map(|(at, label)| {
            let id = format!("S{}", at + 1);
            let own = || segments.iter().filter(|s| s.speaker == id);
            Speaker {
                word_count: words.iter().filter(|w| w.speaker == id).count() as u32,
                segment_count: own().count() as u32,
                talk_time_s: round_s(own().map(|s| s.duration_s).sum()),
                first_start_s: runs
                    .iter()
                    .find(|r| r.speaker == *label)
                    .map_or(0.0, |r| round_s(r.start_s)),
                voice: None,
                emotion: None,
                sentiment: None,
                id,
            }
        })
        .collect();

    Transcript {
        text: segments
            .iter()
            .map(|s| s.text.as_str())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        languages,
        duration_s: round_s(duration_s),
        speakers,
        segments,
        words,
        affect_skipped_segments: 0,
        repair: None,
    }
}

/// The floor transfer offset before a run: its start minus the end of the run that was last to end
/// among those begun before it, when that one is somebody else's. Positive is a silence, negative an
/// overlap; `None` when the same speaker goes on or nobody has spoken yet.
// doi:10.1016/j.wocn.2010.08.002
fn gap_before(runs: &[Run], index: usize) -> Option<f64> {
    let run = &runs[index];
    let last = runs[..index]
        .iter()
        .max_by(|a, b| a.end_s.total_cmp(&b.end_s))?;
    (last.speaker != run.speaker).then_some(run.start_s - last.end_s)
}

/// Seconds of a run during which somebody else speaks too.
fn overlap_of(runs: &[Run], index: usize) -> f64 {
    let run = &runs[index];
    let mut covered = 0.0;
    let mut upto = run.start_s;
    for other in runs.iter().filter(|r| r.speaker != run.speaker) {
        if other.start_s >= run.end_s {
            break;
        }
        let from = other.start_s.max(upto);
        let to = other.end_s.min(run.end_s);
        if to > from {
            covered += to - from;
            upto = to;
        }
    }
    covered
}
