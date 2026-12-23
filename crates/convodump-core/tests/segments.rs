//! Turns -> runs -> segments: who said what, and when against the other.

use convodump_core::align::Heard;
use convodump_core::diarize::Turn;
use convodump_core::runs::{join_turns, Run};
use convodump_core::segments::build_transcript;

fn turn(start_s: f64, end_s: f64, speaker: &str) -> Turn {
    Turn {
        start_s,
        end_s,
        speaker: speaker.into(),
    }
}

fn run(start_s: f64, end_s: f64, speaker: &str) -> Run {
    Run {
        start_s,
        end_s,
        speaker: speaker.into(),
    }
}

fn said(text: &str, start_s: f64, agreed: Option<bool>) -> Heard {
    Heard {
        text: text.into(),
        start_s,
        end_s: start_s + 0.2,
        agreed,
    }
}

const GAP_S: f64 = 0.6;

#[test]
fn turns_of_one_voice_join_across_a_short_pause_and_not_across_the_other() {
    let turns = [
        turn(0.0, 1.0, "a"),
        turn(1.5, 2.0, "a"),
        turn(2.1, 2.4, "b"),
        turn(2.5, 3.0, "a"),
        turn(4.0, 5.0, "a"),
    ];
    assert_eq!(
        join_turns(&turns, GAP_S),
        vec![
            run(0.0, 2.0, "a"),
            run(2.1, 2.4, "b"),
            run(2.5, 3.0, "a"),
            run(4.0, 5.0, "a"),
        ]
    );
    assert!(join_turns(&[], GAP_S).is_empty());
}

#[test]
fn a_murmur_inside_a_turn_does_not_break_it_and_an_answer_does() {
    let murmur = [
        turn(0.0, 10.0, "a"),
        turn(2.0, 3.0, "b"),
        turn(10.2, 15.0, "a"),
    ];
    assert_eq!(
        join_turns(&murmur, GAP_S),
        vec![run(0.0, 15.0, "a"), run(2.0, 3.0, "b")]
    );
    let answer = [
        turn(0.0, 10.0, "a"),
        turn(9.8, 10.1, "b"),
        turn(10.2, 15.0, "a"),
    ];
    assert_eq!(join_turns(&answer, GAP_S).len(), 3);
}

#[test]
fn every_word_of_a_run_is_its_speakers_and_none_is_lost() {
    // The second speaker begins while the first still speaks: the words stay where they were heard.
    let runs = [
        run(0.0, 3.0, "speaker_2"),
        run(2.5, 4.0, "speaker_1"),
        run(5.0, 6.0, "speaker_2"),
    ];
    let t = build_transcript(
        &runs,
        vec![
            vec![said("that", 1.0, None), said("work.", 2.8, None)],
            vec![said("Well,", 2.6, None)],
            vec![],
        ],
        vec!["en".into()],
        10.0,
    );
    assert_eq!(
        t.segments
            .iter()
            .map(|s| (s.speaker.as_str(), s.text.as_str()))
            .collect::<Vec<_>>(),
        vec![("S1", "that work."), ("S2", "Well,"), ("S1", "")]
    );
    assert_eq!(t.text, "that work. Well,");
    for s in &t.segments {
        let (Some(first), Some(last)) = (s.first_word, s.last_word) else {
            assert!(s.text.is_empty());
            continue;
        };
        let words = &t.words[first as usize..=last as usize];
        assert_eq!(
            words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            s.text
        );
        assert!(words.iter().all(|w| w.speaker == s.speaker));
    }
    let held: u32 = t.speakers.iter().map(|s| s.word_count).sum();
    assert_eq!(held as usize, t.words.len());
}

#[test]
fn talk_time_is_the_length_of_the_turns() {
    let t = build_transcript(
        &[run(0.0, 3.0, "a"), run(3.5, 4.0, "b"), run(5.0, 7.0, "a")],
        vec![vec![said("one", 0.1, None)], vec![], vec![]],
        vec![],
        8.0,
    );
    assert_eq!(
        t.speakers
            .iter()
            .map(|s| (s.id.as_str(), s.talk_time_s, s.segment_count, s.word_count))
            .collect::<Vec<_>>(),
        vec![("S1", 5.0, 2, 1), ("S2", 0.5, 1, 0)]
    );
}

#[test]
fn gap_and_overlap_say_how_each_turn_met_the_last() {
    let runs = [
        run(0.0, 10.0, "a"),  // opens
        run(4.0, 4.5, "b"),   // inside a's turn
        run(10.4, 12.0, "a"), // a goes on: its own last turn ended last
        run(12.8, 14.0, "b"), // answers after a silence
        run(13.5, 15.0, "a"), // comes in over b
    ];
    let t = build_transcript(&runs, vec![vec![]; 5], vec![], 15.0);
    assert_eq!(
        t.segments
            .iter()
            .map(|s| (s.gap_s, s.overlap_s))
            .collect::<Vec<_>>(),
        vec![
            (None, 0.5),
            (Some(-6.0), 0.5),
            (None, 0.0),
            (Some(0.8), 0.5),
            (Some(-0.5), 0.5),
        ]
    );
}

#[test]
fn confidence_is_the_share_both_recognizers_heard() {
    let t = build_transcript(
        &[run(0.0, 2.0, "a"), run(2.0, 3.0, "b"), run(3.0, 4.0, "a")],
        vec![
            vec![
                said("we", 0.0, Some(true)),
                said("are", 0.3, Some(true)),
                said("clothed", 0.6, Some(false)),
            ],
            vec![],
            vec![said("alone", 3.1, None)],
        ],
        vec![],
        4.0,
    );
    assert_eq!(
        t.segments.iter().map(|s| s.confidence).collect::<Vec<_>>(),
        vec![Some(0.67), None, None]
    );
}

#[test]
fn a_silent_recording_is_an_empty_transcript() {
    let t = build_transcript(&[], vec![], vec![], 3.0);
    assert!(t.segments.is_empty() && t.speakers.is_empty() && t.words.is_empty());
    assert_eq!((t.text.as_str(), t.duration_s), ("", 3.0));
}
