use convodump_core::engine::parse_nemo_json;
use convodump_core::error::ConvodumpError;
use convodump_core::probe::parse_ffprobe;
use convodump_core::timecode::timecode;

const FFPROBE_MP4: &str = include_str!("fixtures/ffprobe_mp4.json");
const FFPROBE_NOAUDIO: &str = include_str!("fixtures/ffprobe_noaudio.json");

#[test]
fn text_without_words_is_rejected() {
    let json = r#"{"text":"alpha","confidence":0.9,"duration":1.0,"languages":["en"],"words":[]}"#;
    assert!(matches!(
        parse_nemo_json(json),
        Err(ConvodumpError::EngineOutput(_))
    ));
}

#[test]
fn negative_start_is_rejected() {
    let json =
        r#"{"text":"alpha","duration":1.0,"words":[{"word":"alpha","start":-0.1,"end":0.4}]}"#;
    assert!(matches!(
        parse_nemo_json(json),
        Err(ConvodumpError::EngineOutput(_))
    ));
}

#[test]
fn end_before_start_is_rejected() {
    let json =
        r#"{"text":"alpha","duration":1.0,"words":[{"word":"alpha","start":0.5,"end":0.4}]}"#;
    assert!(matches!(
        parse_nemo_json(json),
        Err(ConvodumpError::EngineOutput(_))
    ));
}

#[test]
fn ffprobe_mp4_picks_audio_stream_and_drops_filename() {
    let m = parse_ffprobe(FFPROBE_MP4).unwrap();
    assert_eq!(m.transcribed_stream_index, 1);
    assert_eq!(m.duration_s, Some(12.345));
    assert_eq!(m.size_bytes, Some(123456));
    assert_eq!(m.bit_rate, Some(80000));
    assert_eq!(m.tags.get("title").map(String::as_str), Some("Sample"));
    let json = serde_json::to_string(&m).unwrap();
    assert!(!json.contains("filename") && !json.contains("job-1234"));
}

#[test]
fn ffprobe_without_audio_is_rejected() {
    assert!(matches!(
        parse_ffprobe(FFPROBE_NOAUDIO),
        Err(ConvodumpError::NoAudioStream)
    ));
}

#[test]
fn timecode_format() {
    assert_eq!(timecode(3661.0005), "01:01:01.001");
    assert_eq!(timecode(0.0), "00:00:00.000");
    assert_eq!(timecode(360000.5), "100:00:00.500");
}
