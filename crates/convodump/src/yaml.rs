//! The YAML rendering: one flat record per turn.
//!
//! The JSON document is the machine-readable record; this view exists so a human (or a diff) reads a
//! turn as one block — times, duration, text, repair, confidence, emotion and sentiment together —
//! instead of joining `segments`, `speakers` and `words` by index. It borrows from the document
//! rather than cloning it, and omits every absent value instead of writing `null`.
//!
//! The emitter is hand-written for this fixed schema, not `serde_yaml`. serde quotes a scalar by
//! YAML 1.2 rules, which treat `yes`/`no`/`on`/`off` as plain strings; a YAML 1.1 reader (PyYAML,
//! the usual consumer) reads those as booleans, so a turn whose text is exactly `yes` would arrive
//! as `True`. [`scalar`] quotes anything either spec could read as another type, and the document
//! is valid for both.

use std::fmt::Write as _;

use convodump_core::models::{ConvoDump, Labeled};

/// How many sentiment labels a turn shows; the full distribution stays in the JSON.
const TURN_SENTIMENT_LABELS: usize = 2;

/// Scalars YAML 1.1 reads as booleans but YAML 1.2 reads as strings; quoted so neither can.
/// Matched case-insensitively, which also covers the `TRUE`/`False` spellings both specs accept.
const AMBIGUOUS_BOOLEANS: [&str; 12] = [
    "y", "yes", "n", "no", "on", "off", "true", "false", "~", "", "null", "nil",
];

/// Characters that make a scalar need quoting wherever they appear. A single quote does so only at the
/// start, where it would open a quoted scalar.
const RESERVED: [char; 10] = [':', '#', '\n', '\r', '\t', '"', '\\', '[', ']', '{'];

fn is_null_word(value: &str) -> bool {
    value.eq_ignore_ascii_case("null")
}

fn is_number(value: &str) -> bool {
    value.parse::<i64>().is_ok()
        || value.parse::<u64>().is_ok()
        || value.parse::<f64>().is_ok()
        || matches!(
            value,
            ".inf" | ".Inf" | ".INF" | "-.inf" | ".nan" | ".NaN" | ".NAN"
        )
}

/// A string as a YAML scalar no reader can mistake for a boolean, number or null.
fn scalar(value: &str) -> String {
    let plain = !value.is_empty()
        && value.trim() == value
        && !value.chars().any(|c| c.is_control())
        && !value.chars().any(|c| RESERVED.contains(&c))
        && !value.starts_with([
            '-', '?', ',', '&', '*', '!', '|', '>', '%', '@', '`', '\'', '}',
        ])
        && !AMBIGUOUS_BOOLEANS
            .iter()
            .any(|w| value.eq_ignore_ascii_case(w))
        && !is_null_word(value)
        && !is_number(value);
    if plain {
        return value.to_owned();
    }
    if value.chars().any(|c| c.is_control()) {
        // A control character (a newline in a repaired sentence) needs escapes, which only the
        // double-quoted style has.
        let escaped: String = value
            .chars()
            .flat_map(|c| match c {
                '\n' => "\\n".chars().collect::<Vec<_>>(),
                '\r' => "\\r".chars().collect(),
                '\t' => "\\t".chars().collect(),
                '"' => "\\\"".chars().collect(),
                '\\' => "\\\\".chars().collect(),
                other => vec![other],
            })
            .collect();
        return format!("\"{escaped}\"");
    }
    // Single-quoted: only the quote itself is escaped, by doubling it.
    format!("'{}'", value.replace('\'', "''"))
}

/// A float with a decimal point, so a reader keeps the schema's `f64` type for `1.0`.
fn float(value: f64) -> String {
    let text = format!("{value}");
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// `"label 0.60"`.
fn label_score(label: &str, score: f64) -> String {
    format!("{label} {score:.2}")
}

fn turn_emotion(doc: &ConvoDump, index: usize) -> Option<String> {
    let e = doc.transcript.segments.get(index)?.emotion.as_ref()?;
    Some(label_score(&e.label, e.score))
}

fn turn_sentiment(doc: &ConvoDump, index: usize) -> Option<String> {
    let items: &Vec<Labeled> = doc.transcript.segments.get(index)?.sentiment.as_ref()?;
    let ranked: Vec<String> = items
        .iter()
        .take(TURN_SENTIMENT_LABELS)
        .map(|l| label_score(&l.label, l.score))
        .collect();
    (!ranked.is_empty()).then(|| ranked.join(", "))
}

/// Renders the document as one flat record per turn; absent values omit their key entirely.
pub fn render_yaml(doc: &ConvoDump) -> String {
    let t = &doc.transcript;
    let affect = doc.engine.affect.as_ref();
    let mut out = String::new();

    let _ = writeln!(out, "schema_version: {}", doc.schema_version);
    let _ = writeln!(out, "source:");
    let _ = writeln!(out, "  file_name: {}", scalar(&doc.source.file_name));
    let _ = writeln!(out, "  size_bytes: {}", doc.source.size_bytes);
    let _ = writeln!(out, "  sha256: {}", scalar(&doc.source.sha256));

    let _ = writeln!(out, "media:");
    let _ = writeln!(out, "  format_name: {}", scalar(&doc.media.format_name));
    if let Some(duration_s) = doc.media.duration_s {
        let _ = writeln!(out, "  duration_s: {}", float(duration_s));
    }
    if let Some(bit_rate) = doc.media.bit_rate {
        let _ = writeln!(out, "  bit_rate: {bit_rate}");
    }

    let _ = writeln!(out, "engine:");
    let _ = writeln!(out, "  asr_model: {}", scalar(&doc.engine.asr_model));
    let _ = writeln!(
        out,
        "  diarization_model: {}",
        scalar(&doc.engine.diarization_model)
    );
    let _ = writeln!(
        out,
        "  diarization_preset: {}",
        scalar(&doc.engine.diarization_preset)
    );
    if let Some(model) = &doc.engine.listener_model {
        let _ = writeln!(out, "  listener_model: {}", scalar(model));
    }
    let _ = writeln!(
        out,
        "  language_requested: {}",
        scalar(&doc.engine.language_requested)
    );
    if let Some(model) = affect.and_then(|a| a.emotion_model.as_deref()) {
        let _ = writeln!(out, "  emotion_model: {}", scalar(model));
    }
    if let Some(model) = affect.and_then(|a| a.sentiment_model.as_deref()) {
        let _ = writeln!(out, "  sentiment_model: {}", scalar(model));
    }
    if let Some(repair) = &t.repair {
        let _ = writeln!(out, "  repair_model: {}", scalar(&repair.model));
    }

    // An empty block would parse as null; a list is what the schema says it is.
    let _ = if t.speakers.is_empty() {
        writeln!(out, "speakers: []")
    } else {
        writeln!(out, "speakers:")
    };
    for s in &t.speakers {
        let _ = writeln!(out, "  - id: {}", scalar(&s.id));
        let _ = writeln!(out, "    word_count: {}", s.word_count);
        let _ = writeln!(out, "    talk_time_s: {}", float(s.talk_time_s));
        if let Some(voice) = &s.voice {
            let _ = writeln!(out, "    usual_pitch_hz: {}", float(voice.pitch_hz));
        }
        // The label only: every score of the summarised distribution is in the JSON.
        if let Some(emotion) = &s.emotion {
            let _ = writeln!(out, "    emotion_top: {}", scalar(&emotion.top));
        }
        if let Some(sentiment) = s.sentiment.as_ref().and_then(|v| v.first()) {
            let _ = writeln!(out, "    sentiment_top: {}", scalar(&sentiment.label));
        }
    }

    let _ = if t.segments.is_empty() {
        writeln!(out, "turns: []")
    } else {
        writeln!(out, "turns:")
    };
    for (i, s) in t.segments.iter().enumerate() {
        let _ = writeln!(out, "  - index: {}", s.index);
        let _ = writeln!(out, "    speaker: {}", scalar(&s.speaker));
        let _ = writeln!(out, "    start_tc: {}", scalar(&s.start_tc));
        let _ = writeln!(out, "    end_tc: {}", scalar(&s.end_tc));
        let _ = writeln!(out, "    start_s: {}", float(s.start_s));
        let _ = writeln!(out, "    end_s: {}", float(s.end_s));
        // Copied, never recomputed: the renderer cannot disagree with the document.
        let _ = writeln!(out, "    duration_s: {}", float(s.duration_s));
        if let Some(gap_s) = s.gap_s {
            let _ = writeln!(out, "    gap_s: {}", float(gap_s));
        }
        if s.overlap_s > 0.0 {
            let _ = writeln!(out, "    overlap_s: {}", float(s.overlap_s));
        }
        // Empty for a turn in which a voice was heard and no word: a laugh, a sigh, a murmur.
        let _ = writeln!(out, "    text: {}", scalar(&s.text));
        if let Some(repaired) = s.text_repaired.as_deref() {
            let _ = writeln!(out, "    text_repaired: {}", scalar(repaired));
        }
        if let Some(confidence) = s.confidence {
            let _ = writeln!(out, "    confidence: {}", float(confidence));
        }
        if let Some(voice) = &s.voice {
            let _ = writeln!(
                out,
                "    voice: {{pitch_st: {}, range_st: {}, level_db: {}}}",
                float(voice.pitch_st),
                float(voice.range_st),
                float(voice.level_db)
            );
        }
        if let Some(emotion) = turn_emotion(doc, i) {
            let _ = writeln!(out, "    emotion: {}", scalar(&emotion));
        }
        if let Some(sentiment) = turn_sentiment(doc, i) {
            let _ = writeln!(out, "    sentiment: {}", scalar(&sentiment));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use convodump_core::models::{
        AffectModels, Distribution, EngineInfo, Media, RepairModels, Segment, Source, Speaker,
        Timing, Transcript, TurnVoice,
    };

    fn segment(index: u32, start_s: f64, end_s: f64, text: &str) -> Segment {
        Segment {
            index,
            speaker: "S1".into(),
            start_s,
            end_s,
            start_tc: convodump_core::timecode::timecode(start_s),
            end_tc: convodump_core::timecode::timecode(end_s),
            duration_s: convodump_core::timecode::round_s(end_s - start_s),
            gap_s: None,
            overlap_s: 0.0,
            confidence: Some(0.94),
            text: text.into(),
            text_repaired: Some(format!("{text}.")),
            first_word: Some(0),
            last_word: Some(0),
            voice: None,
            emotion: Some(Labeled {
                label: "sad".into(),
                score: 0.6,
            }),
            sentiment: Some(vec![
                Labeled {
                    label: "neutral".into(),
                    score: 0.97,
                },
                Labeled {
                    label: "approval".into(),
                    score: 0.02,
                },
                Labeled {
                    label: "joy".into(),
                    score: 0.01,
                },
            ]),
        }
    }

    fn document(segments: Vec<Segment>, affect: bool, repair: bool) -> ConvoDump {
        ConvoDump {
            schema_version: 4,
            convodump_version: "0.3.0".into(),
            source: Source {
                file_name: "vm.m4a".into(),
                size_bytes: 55_762_149,
                sha256: "eb95".into(),
            },
            media: Media {
                format_name: "mov,mp4,m4a,3gp,3g2,mj2".into(),
                format_long_name: None,
                duration_s: Some(2527.607),
                size_bytes: None,
                bit_rate: Some(176_489),
                tags: Default::default(),
                streams: vec![],
                chapters: vec![],
                transcribed_stream_index: 0,
            },
            engine: EngineInfo {
                name: "nemo-speech".into(),
                version: "0.3.0".into(),
                asr_model: "asr".into(),
                diarization_model: "diar".into(),
                diarization_preset: "v3-offline".into(),
                listener_model: None,
                language_requested: "en".into(),
                affect: affect.then(|| AffectModels {
                    emotion_model: Some("w2v".into()),
                    sentiment_model: Some("goemo".into()),
                }),
            },
            transcript: Transcript {
                text: String::new(),
                languages: vec!["en".into()],
                duration_s: 2527.607,
                speakers: vec![Speaker {
                    id: "S1".into(),
                    word_count: 1155,
                    segment_count: 2,
                    talk_time_s: 615.4,
                    first_start_s: 64.401,
                    voice: None,
                    emotion: affect.then(|| Distribution {
                        top: "calm".into(),
                        scores: Default::default(),
                    }),
                    sentiment: affect.then(|| {
                        vec![Labeled {
                            label: "neutral".into(),
                            score: 0.9,
                        }]
                    }),
                }],
                segments,
                words: vec![],
                affect_skipped_segments: 0,
                repair: repair.then(|| RepairModels {
                    model: "hermes-4-14b".into(),
                    unchanged: 3,
                }),
            },
            timing: Timing {
                probe_ms: 0,
                decode_ms: 0,
                diarize_ms: 0,
                engine_ms: 0,
                listen_ms: 0,
                voice_ms: 0,
                total_ms: 0,
            },
        }
    }

    #[test]
    fn render_yaml_has_one_flat_record_per_turn() {
        let doc = document(
            vec![
                segment(0, 64.401, 66.421, "Everything after"),
                segment(1, 70.0, 71.5, "no idea what i said"),
            ],
            true,
            true,
        );
        assert_eq!(
            render_yaml(&doc),
            "schema_version: 4\n\
             source:\n\
             \x20 file_name: vm.m4a\n\
             \x20 size_bytes: 55762149\n\
             \x20 sha256: eb95\n\
             media:\n\
             \x20 format_name: mov,mp4,m4a,3gp,3g2,mj2\n\
             \x20 duration_s: 2527.607\n\
             \x20 bit_rate: 176489\n\
             engine:\n\
             \x20 asr_model: asr\n\
             \x20 diarization_model: diar\n\
             \x20 diarization_preset: v3-offline\n\
             \x20 language_requested: en\n\
             \x20 emotion_model: w2v\n\
             \x20 sentiment_model: goemo\n\
             \x20 repair_model: hermes-4-14b\n\
             speakers:\n\
             \x20 - id: S1\n\
             \x20\x20  word_count: 1155\n\
             \x20\x20  talk_time_s: 615.4\n\
             \x20\x20  emotion_top: calm\n\
             \x20\x20  sentiment_top: neutral\n\
             turns:\n\
             \x20 - index: 0\n\
             \x20\x20  speaker: S1\n\
             \x20\x20  start_tc: '00:01:04.401'\n\
             \x20\x20  end_tc: '00:01:06.421'\n\
             \x20\x20  start_s: 64.401\n\
             \x20\x20  end_s: 66.421\n\
             \x20\x20  duration_s: 2.02\n\
             \x20\x20  text: Everything after\n\
             \x20\x20  text_repaired: Everything after.\n\
             \x20\x20  confidence: 0.94\n\
             \x20\x20  emotion: sad 0.60\n\
             \x20\x20  sentiment: neutral 0.97, approval 0.02\n\
             \x20 - index: 1\n\
             \x20\x20  speaker: S1\n\
             \x20\x20  start_tc: '00:01:10.000'\n\
             \x20\x20  end_tc: '00:01:11.500'\n\
             \x20\x20  start_s: 70.0\n\
             \x20\x20  end_s: 71.5\n\
             \x20\x20  duration_s: 1.5\n\
             \x20\x20  text: no idea what i said\n\
             \x20\x20  text_repaired: no idea what i said.\n\
             \x20\x20  confidence: 0.94\n\
             \x20\x20  emotion: sad 0.60\n\
             \x20\x20  sentiment: neutral 0.97, approval 0.02\n"
        );
    }

    #[test]
    fn render_yaml_omits_affect_when_absent() {
        let mut only = segment(0, 0.0, 1.0, "hello there");
        only.emotion = None;
        only.sentiment = None;
        only.confidence = None;
        only.text_repaired = None;
        let yaml = render_yaml(&document(vec![only], false, false));
        assert!(!yaml.contains("emotion"), "{yaml}");
        assert!(!yaml.contains("sentiment"), "{yaml}");
        assert!(!yaml.contains("confidence:"), "{yaml}");
        assert!(!yaml.contains("text_repaired:"), "{yaml}");
        assert!(!yaml.contains("repair_model:"), "{yaml}");
        assert!(!yaml.contains("emotion_model:"), "{yaml}");
        assert!(yaml.contains("text: hello there"), "{yaml}");
    }

    /// A laugh or a sigh in answer is part of how two people talk, so the turn is shown without words.
    #[test]
    fn a_wordless_turn_is_shown_with_an_empty_text() {
        let mut silent = segment(1, 2.0, 3.0, "");
        silent.text_repaired = None;
        let yaml = render_yaml(&document(
            vec![segment(0, 0.0, 1.0, "hi"), silent],
            false,
            false,
        ));
        assert_eq!(yaml.matches("  - index:").count(), 2, "{yaml}");
        assert!(yaml.contains("    text: ''\n"), "{yaml}");
    }

    #[test]
    fn a_turns_timing_and_voice_are_shown_when_they_were_measured() {
        let mut turn = segment(0, 0.0, 1.0, "hi");
        turn.gap_s = Some(-0.2);
        turn.overlap_s = 0.2;
        turn.voice = Some(TurnVoice {
            pitch_st: 3.1,
            range_st: 6.0,
            level_db: -2.0,
        });
        let yaml = render_yaml(&document(vec![turn], false, false));
        assert!(
            yaml.contains("    gap_s: -0.2\n    overlap_s: 0.2\n    text: hi\n"),
            "{yaml}"
        );
        assert!(
            yaml.contains("    voice: {pitch_st: 3.1, range_st: 6.0, level_db: -2.0}\n"),
            "{yaml}"
        );
    }

    /// PyYAML (a YAML 1.1 reader) turns an unquoted `yes`/`no`/`on`/`off` into a boolean; a turn
    /// whose whole text is one of those must still arrive as a string.
    #[test]
    fn text_that_a_yaml_11_reader_would_call_a_boolean_is_quoted() {
        for word in [
            "yes", "no", "on", "off", "y", "N", "Yes", "TRUE", "null", "~",
        ] {
            assert_eq!(scalar(word), format!("'{word}'"), "{word} must be quoted");
        }
        // Numbers and timecodes are quoted too, so a reader never returns an integer for text.
        assert_eq!(scalar("42"), "'42'");
        assert_eq!(scalar("00:01:04.401"), "'00:01:04.401'");
        assert_eq!(scalar("it's fine"), "it's fine");
        assert_eq!(scalar("don't"), "don't");
        assert_eq!(scalar("say 'yes' now"), "say 'yes' now");
        assert_eq!(scalar("a: b"), "'a: b'");
        assert_eq!(scalar("two words"), "two words");
        assert_eq!(scalar("line\nbreak"), "\"line\\nbreak\"");
    }

    #[test]
    fn a_text_that_opens_with_an_apostrophe_is_quoted() {
        assert_eq!(scalar("'Cause we went"), "'''Cause we went'");
        assert_eq!(scalar("we didn't"), "we didn't");
        assert_eq!(scalar("} odd"), "'} odd'");
    }

    #[test]
    fn a_turn_text_of_yes_survives_as_a_string() {
        let mut yes = segment(0, 0.0, 1.0, "yes");
        yes.text_repaired = None;
        let yaml = render_yaml(&document(vec![yes], false, false));
        assert!(yaml.contains("text: 'yes'"), "{yaml}");
    }

    /// An empty block (`speakers:` with nothing under it) parses as null, so an empty list must be
    /// written as one.
    #[test]
    fn empty_speakers_and_turns_are_lists_not_null() {
        let mut doc = document(vec![], false, false);
        doc.transcript.speakers.clear();
        let yaml = render_yaml(&doc);
        assert!(yaml.contains("speakers: []\n"), "{yaml}");
        assert!(yaml.contains("turns: []\n"), "{yaml}");
    }

    #[test]
    fn floats_keep_a_decimal_point() {
        assert_eq!(float(1.0), "1.0");
        assert_eq!(float(0.0), "0.0");
        assert_eq!(float(2.02), "2.02");
        assert_eq!(float(2527.607), "2527.607");
    }
}
