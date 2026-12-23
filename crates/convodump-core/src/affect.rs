//! Voice emotion and text sentiment per turn, from a stage program.
//!
//! ConvoDump's own engine carries neither model, so the stage is an external program named by
//! `engine.affect_bin`. It is handed the decoded 16 kHz mono wav and a plan of the turns, and it
//! answers one record per turn:
//!
//! ```json
//! { "emotion_model": "...", "sentiment_model": "...",
//!   "turns": [ { "index": 0,
//!                "emotion":   { "top": "sad", "scores": { "sad": 0.79, ... } },
//!                "sentiment": [ { "label": "annoyance", "score": 0.39 } ] } ] }
//! ```
//!
//! A turn the classifier cannot score returns `null` for its emotion and is counted in
//! `transcript.affect_skipped_segments`. The stage failing is not the job failing: when the program
//! is missing or exits non-zero the document is still written, with `engine.affect` absent and a
//! warning in `timing`, because a transcript is worth more than the affect labels.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::config::EngineConfig;
use crate::error::{stderr_tail, ConvodumpError, Result};
use crate::models::{AffectModels, Distribution, Labeled, Segment, Speaker};

/// What the stage is asked to score: one entry per turn, in document order.
#[derive(Debug, Serialize)]
struct Plan<'a> {
    min_seconds: f64,
    turns: Vec<PlanTurn<'a>>,
}

#[derive(Debug, Serialize)]
struct PlanTurn<'a> {
    index: u32,
    start_s: f64,
    end_s: f64,
    text: &'a str,
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    emotion_model: Option<String>,
    #[serde(default)]
    sentiment_model: Option<String>,
    #[serde(default)]
    turns: Vec<AnswerTurn>,
}

#[derive(Debug, Deserialize)]
struct AnswerTurn {
    index: u32,
    #[serde(default)]
    emotion: Option<Distribution>,
    #[serde(default)]
    sentiment: Option<Vec<Labeled>>,
}

/// What a segment carries: the top label only. The full distribution is kept per speaker.
fn top_label(distribution: Option<Distribution>) -> Option<Labeled> {
    distribution.and_then(|d| {
        d.scores.get(&d.top).map(|score| Labeled {
            label: d.top,
            score: *score,
        })
    })
}

/// A turn with no recognized word has no utterance to read emotion from, however long the silence
/// inside it is; scoring it would label the gap between two things said.
fn has_words(value: &Segment) -> bool {
    value.first_word.is_some()
}

/// Runs the stage and writes its labels onto `segments`, then summarises per speaker.
/// Returns the models that produced them, plus how many turns were left unscored.
pub async fn run_affect(
    cfg: &EngineConfig,
    wav: &Path,
    segments: &mut [Segment],
    speakers: &mut [Speaker],
    job_dir: &Path,
) -> Result<(Option<AffectModels>, u32)> {
    if !cfg.affect {
        return Ok((None, 0));
    }
    let plan_path = job_dir.join("affect-plan.json");
    let out_path = job_dir.join("affect.json");
    let plan = Plan {
        min_seconds: crate::models::MIN_AFFECT_SECONDS,
        turns: segments
            .iter()
            .filter(|s| has_words(s))
            .map(|s| PlanTurn {
                index: s.index,
                start_s: s.start_s,
                end_s: s.end_s,
                text: &s.text,
            })
            .collect(),
    };
    let plan_json = serde_json::to_vec(&plan)
        .map_err(|e| ConvodumpError::EngineOutput(format!("affect plan: {e}")))?;
    tokio::fs::write(&plan_path, plan_json).await?;

    let mut cmd = match cfg.affect_wrapper.split_first() {
        Some((program, rest)) => {
            let mut c = Command::new(program);
            c.args(rest).arg(&cfg.affect_bin);
            c
        }
        None => Command::new(&cfg.affect_bin),
    };
    cmd.arg("--wav")
        .arg(wav)
        .arg("--plan")
        .arg(&plan_path)
        .arg("--out")
        .arg(&out_path)
        .args(["--emotion-model", &cfg.emotion_model])
        .args(["--sentiment-model", &cfg.sentiment_model]);
    let out = cmd
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| {
            ConvodumpError::Io(std::io::Error::new(
                e.kind(),
                format!("cannot run {:?}: {e}", cmd.as_std().get_program()),
            ))
        })?;
    if !out.status.success() {
        return Err(ConvodumpError::Engine {
            stderr_tail: stderr_tail(&out.stderr),
        });
    }
    let raw = tokio::fs::read_to_string(&out_path).await?;
    let answer: Answer = serde_json::from_str(&raw)
        .map_err(|e| ConvodumpError::EngineOutput(format!("affect stage: {e}")))?;

    let mut by_index: BTreeMap<u32, AnswerTurn> =
        answer.turns.into_iter().map(|t| (t.index, t)).collect();
    let mut skipped = 0u32;
    // The per-speaker summary needs the full distribution; the segment keeps only its top label.
    let mut full: BTreeMap<String, Vec<(f64, Distribution)>> = BTreeMap::new();
    let mut sentiments: BTreeMap<String, Vec<(f64, Vec<Labeled>)>> = BTreeMap::new();
    for segment in segments.iter_mut() {
        let Some(turn) = by_index.remove(&segment.index) else {
            truncated(segment, &mut skipped);
            continue;
        };
        if turn.emotion.is_none() {
            skipped += 1;
        }
        if let Some(dist) = turn.emotion.clone() {
            full.entry(segment.speaker.clone())
                .or_default()
                .push((segment.end_s - segment.start_s, dist));
        }
        if let Some(items) = turn.sentiment.clone() {
            sentiments
                .entry(segment.speaker.clone())
                .or_default()
                .push((segment.end_s - segment.start_s, items));
        }
        segment.emotion = top_label(turn.emotion);
        segment.sentiment = turn.sentiment;
    }

    apply_speaker_means(&full, &sentiments, speakers);

    Ok((
        Some(AffectModels {
            emotion_model: answer.emotion_model,
            sentiment_model: answer.sentiment_model,
        }),
        skipped,
    ))
}

fn truncated(segment: &mut Segment, skipped: &mut u32) {
    // A turn the stage did not answer keeps no label; it is counted only when it was scorable.
    if segment.end_s - segment.start_s >= crate::models::MIN_AFFECT_SECONDS {
        *skipped += 1;
    }
    segment.emotion = None;
    segment.sentiment = None;
}

/// Duration-weighted mean emotion, and rank-summed sentiment, over each speaker's scored turns.
fn apply_speaker_means(
    full: &BTreeMap<String, Vec<(f64, Distribution)>>,
    sentiments: &BTreeMap<String, Vec<(f64, Vec<Labeled>)>>,
    speakers: &mut [Speaker],
) {
    for speaker in speakers.iter_mut() {
        if let Some(weighted) = full.get(&speaker.id) {
            let total: f64 = weighted.iter().map(|(d, _)| d).sum();
            if total > 0.0 {
                let mut scores: BTreeMap<String, f64> = BTreeMap::new();
                for (duration, dist) in weighted {
                    for (label, score) in &dist.scores {
                        *scores.entry(label.clone()).or_insert(0.0) += duration / total * score;
                    }
                }
                let top = scores
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .map(|(l, _)| l.clone())
                    .unwrap_or_default();
                speaker.emotion = Some(Distribution { top, scores });
            }
        }
        if let Some(weighted) = sentiments.get(&speaker.id) {
            let total: f64 = weighted.iter().map(|(d, _)| d).sum();
            if total > 0.0 {
                let mut totals: BTreeMap<String, f64> = BTreeMap::new();
                for (duration, items) in weighted {
                    for item in items {
                        *totals.entry(item.label.clone()).or_insert(0.0) +=
                            duration / total * item.score;
                    }
                }
                let mut ranked: Vec<Labeled> = totals
                    .into_iter()
                    .map(|(label, score)| Labeled { label, score })
                    .collect();
                ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
                ranked.truncate(3);
                let sum: f64 = ranked.iter().map(|r| r.score).sum();
                if sum > 0.0 {
                    for r in ranked.iter_mut() {
                        r.score = (r.score / sum * 1000.0).round() / 1000.0;
                    }
                }
                speaker.sentiment = Some(ranked);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(index: u32, speaker: &str, start: f64, end: f64) -> Segment {
        Segment {
            index,
            speaker: speaker.into(),
            start_s: start,
            end_s: end,
            start_tc: String::new(),
            end_tc: String::new(),
            duration_s: end - start,
            gap_s: None,
            overlap_s: 0.0,
            confidence: None,
            text: String::new(),
            text_repaired: None,
            first_word: None,
            last_word: None,
            voice: None,
            emotion: None,
            sentiment: None,
        }
    }

    fn dist(top: &str, score: f64) -> Distribution {
        let mut scores = BTreeMap::new();
        scores.insert(top.to_string(), score);
        Distribution {
            top: top.into(),
            scores,
        }
    }

    #[test]
    fn speaker_emotion_is_duration_weighted() {
        let _ = seg(0, "S1", 0.0, 1.0);
        let mut full: BTreeMap<String, Vec<(f64, Distribution)>> = BTreeMap::new();
        full.insert(
            "S1".into(),
            vec![(1.0, dist("calm", 1.0)), (3.0, dist("angry", 1.0))],
        );
        let sentiments = BTreeMap::new();
        let mut speakers = vec![Speaker {
            id: "S1".into(),
            word_count: 2,
            segment_count: 2,
            talk_time_s: 4.0,
            first_start_s: 0.0,
            voice: None,
            emotion: None,
            sentiment: None,
        }];
        apply_speaker_means(&full, &sentiments, &mut speakers);
        let emotion = speakers[0].emotion.as_ref().expect("summary");
        assert_eq!(emotion.top, "angry");
        assert!((emotion.scores["calm"] - 0.25).abs() < 1e-9);
        assert!((emotion.scores["angry"] - 0.75).abs() < 1e-9);
    }

    #[test]
    fn sentiment_is_a_weighted_mean_truncated_to_three() {
        let _ = seg(0, "S2", 0.0, 1.0);
        let full = BTreeMap::new();
        let mut sentiments: BTreeMap<String, Vec<(f64, Vec<Labeled>)>> = BTreeMap::new();
        sentiments.insert(
            "S2".into(),
            vec![(
                1.0,
                vec![
                    Labeled {
                        label: "anger".into(),
                        score: 0.5,
                    },
                    Labeled {
                        label: "sadness".into(),
                        score: 0.4,
                    },
                    Labeled {
                        label: "joy".into(),
                        score: 0.3,
                    },
                    Labeled {
                        label: "fear".into(),
                        score: 0.2,
                    },
                ],
            )],
        );
        let mut speakers = vec![Speaker {
            id: "S2".into(),
            word_count: 1,
            segment_count: 1,
            talk_time_s: 1.0,
            first_start_s: 0.0,
            voice: None,
            emotion: None,
            sentiment: None,
        }];
        apply_speaker_means(&full, &sentiments, &mut speakers);
        let ranked = speakers[0].sentiment.as_ref().expect("summary");
        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].label, "anger");
        // A mean, not a sum: the three kept labels are renormalised to 1 between them.
        let total: f64 = ranked.iter().map(|r| r.score).sum();
        assert!(
            (total - 1.0).abs() < 1e-3,
            "scores should sum to 1, got {total}"
        );
    }

    #[test]
    fn an_unanswered_turn_is_counted_when_it_was_scorable() {
        let mut short = seg(0, "S1", 0.0, 0.2);
        let mut long = seg(1, "S1", 1.0, 3.0);
        let mut skipped = 0;
        truncated(&mut short, &mut skipped);
        truncated(&mut long, &mut skipped);
        assert_eq!(skipped, 1);
        assert!(short.emotion.is_none() && long.emotion.is_none());
    }
}
