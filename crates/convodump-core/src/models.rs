//! The ConvoDump output document (schema version 4).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 4;
pub const ENGINE_NAME: &str = "nemo-speech";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConvoDump {
    pub schema_version: u32,
    pub convodump_version: String,
    pub source: Source,
    pub media: Media,
    pub engine: EngineInfo,
    pub transcript: Transcript,
    pub timing: Timing,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    /// Basename only; never a path.
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Media {
    pub format_name: String,
    pub format_long_name: Option<String>,
    pub duration_s: Option<f64>,
    pub size_bytes: Option<u64>,
    pub bit_rate: Option<u64>,
    pub tags: BTreeMap<String, String>,
    pub streams: Vec<serde_json::Value>,
    pub chapters: Vec<serde_json::Value>,
    pub transcribed_stream_index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EngineInfo {
    pub name: String,
    pub version: String,
    pub asr_model: String,
    pub diarization_model: String,
    /// Preset the diarizer ran with; empty when the engine's own default applied.
    pub diarization_preset: String,
    /// The second recognizer, whose words are the text; absent when the engine listened alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listener_model: Option<String>,
    pub language_requested: String,
    /// Voice-emotion and text-sentiment models, present only when that stage ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affect: Option<AffectModels>,
}

/// The two affect models, named so a document says which one produced its scores.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AffectModels {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emotion_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentiment_model: Option<String>,
}

/// The model that repaired ASR errors, named so a document says which one produced `text_repaired`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RepairModels {
    pub model: String,
    /// Turns the model returned unchanged, counted so a run that repaired nothing is visible.
    pub unchanged: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub languages: Vec<String>,
    pub duration_s: f64,
    pub speakers: Vec<Speaker>,
    pub segments: Vec<Segment>,
    /// In the order of their segments, so `first_word..=last_word` of a segment is all it holds.
    pub words: Vec<Word>,
    /// Turns too short for the emotion classifier. Zero when the affect stage did not run.
    #[serde(default)]
    pub affect_skipped_segments: u32,
    /// Named model that produced `text_repaired`; absent when the stage did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<RepairModels>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Speaker {
    /// Anonymous id, `S1`, `S2`, ...
    pub id: String,
    pub word_count: u32,
    pub segment_count: u32,
    /// How long this voice spoke: the length of its turns, not of its recognized words.
    pub talk_time_s: f64,
    pub first_start_s: f64,
    /// This speaker's usual voice in this recording, against which each turn's is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<UsualVoice>,
    /// Duration-weighted mean over this speaker's scored turns; absent when the affect stage did not
    /// run. The scores sum to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emotion: Option<Distribution>,
    /// Duration-weighted mean over the same turns, on the same labels, so it also sums to 1 rather
    /// than growing with the number of turns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentiment: Option<Vec<Labeled>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    pub index: u32,
    pub speaker: String,
    pub start_s: f64,
    pub end_s: f64,
    pub start_tc: String,
    pub end_tc: String,
    /// `end_s - start_s`, rounded to the millisecond like the other times, so it agrees exactly with
    /// what a reader computes from the two fields.
    pub duration_s: f64,
    /// Silence since the other speaker stopped, negative when this turn began before that; `None` when
    /// the same speaker goes on. A turn that begins and ends inside the other's has a gap shorter than
    /// minus its own length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_s: Option<f64>,
    /// Seconds of the turn during which somebody else speaks too.
    pub overlap_s: f64,
    /// The share of the turn's words that both recognizers heard; `None` without a second listener or
    /// without words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    pub text: String,
    /// The same words with ASR errors repaired. Never the source of record: `text` is what the
    /// engine returned. `None` when the repair stage did not run or declined this turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_repaired: Option<String>,
    /// `None` when the turn carries no recognized word; the turn still marks the speech timeline.
    pub first_word: Option<u32>,
    pub last_word: Option<u32>,
    /// How the turn was said, against this speaker's own usual voice; `None` when too little of it is
    /// voiced or nobody else is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<TurnVoice>,
    /// Voice emotion for this turn; `None` when the affect stage did not run, the turn was too
    /// short for the classifier (see [`MIN_AFFECT_SECONDS`]), or the turn carries no recognized
    /// word — a silent turn has a voice but no utterance, and scoring it would label the silence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emotion: Option<Labeled>,
    /// Text sentiment for this turn's words, top labels first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentiment: Option<Vec<Labeled>>,
}

/// A speaker's usual voice in one recording.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsualVoice {
    /// Median fundamental frequency over all of the speaker's voiced speech that nobody spoke over.
    pub pitch_hz: f64,
    /// The seconds of voiced speech it was measured on.
    pub voiced_s: f64,
}

/// How one turn was said, against the same speaker's [`UsualVoice`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TurnVoice {
    /// The turn's median pitch, in semitones above (or, negative, below) the speaker's usual.
    pub pitch_st: f64,
    /// The 10th to the 90th percentile of the turn's pitch, in semitones: how much the voice moves.
    pub range_st: f64,
    /// The level of the voiced speech, in decibels above (or below) the speaker's usual.
    pub level_db: f64,
}

/// One label with its probability.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Labeled {
    pub label: String,
    pub score: f64,
}

/// A full label -> probability map, for emotion where every class is reported.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Distribution {
    /// Highest-scoring label.
    pub top: String,
    pub scores: BTreeMap<String, f64>,
}

/// A turn shorter than this cannot be classified by the emotion model; it keeps `None` and the
/// document records the count in `transcript.affect_skipped_segments` rather than inventing a score.
pub const MIN_AFFECT_SECONDS: f64 = 0.4;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Word {
    pub index: u32,
    pub text: String,
    pub start_s: f64,
    pub end_s: f64,
    /// Whether both recognizers heard this word; `None` when there was only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed: Option<bool>,
    pub speaker: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Timing {
    pub probe_ms: u64,
    pub decode_ms: u64,
    /// Separate diarization pass.
    pub diarize_ms: u64,
    /// Recognition by the engine, all turns.
    pub engine_ms: u64,
    /// Recognition by the second listener, waiting at its gate included.
    pub listen_ms: u64,
    pub voice_ms: u64,
    pub total_ms: u64,
}
