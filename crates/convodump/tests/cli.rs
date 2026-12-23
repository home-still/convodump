use std::process::Command;

use convodump::output::render_text;
use convodump_core::align::Heard;
use convodump_core::models::{ConvoDump, EngineInfo, Media, Source, Timing};
use convodump_core::runs::Run;
use convodump_core::segments::build_transcript;

fn heard(speaker: &str, start_s: f64, end_s: f64, text: &str) -> (Run, Vec<Heard>) {
    let words = text
        .split_whitespace()
        .map(|word| Heard {
            text: word.into(),
            start_s,
            end_s,
            agreed: None,
        })
        .collect();
    let run = Run {
        start_s,
        end_s,
        speaker: speaker.into(),
    };
    (run, words)
}

#[test]
fn render_text_lists_header_and_segments() {
    let (runs, words): (Vec<Run>, Vec<Vec<Heard>>) = [
        heard("a", 0.0, 1.4, "alpha bravo charlie"),
        heard("a", 3.9, 4.3, "delta"),
        heard("b", 5.0, 5.9, "echo foxtrot"),
    ]
    .into_iter()
    .unzip();
    let doc = ConvoDump {
        schema_version: 4,
        convodump_version: "0.3.0".into(),
        source: Source {
            file_name: "clip.m4a".into(),
            size_bytes: 1,
            sha256: "0".repeat(64),
        },
        media: Media {
            format_name: "mov".into(),
            format_long_name: None,
            duration_s: Some(7.0),
            size_bytes: None,
            bit_rate: None,
            tags: Default::default(),
            streams: vec![],
            chapters: vec![],
            transcribed_stream_index: 0,
        },
        engine: EngineInfo {
            name: "nemo-speech".into(),
            version: "x".into(),
            asr_model: "a".into(),
            diarization_model: "d".into(),
            diarization_preset: String::new(),
            listener_model: None,
            language_requested: "auto".into(),
            affect: None,
        },
        transcript: build_transcript(&runs, words, vec!["en".into()], 7.0),
        timing: Timing {
            probe_ms: 0,
            decode_ms: 0,
            diarize_ms: 0,
            engine_ms: 0,
            listen_ms: 0,
            voice_ms: 0,
            total_ms: 0,
        },
    };
    assert_eq!(
        render_text(&doc),
        "clip.m4a  duration 00:00:07.000  speakers 2  language en\n\
         [00:00:00.000 → 00:00:01.400] S1: alpha bravo charlie\n\
         [00:00:03.900 → 00:00:04.300] S1: delta\n\
         [00:00:05.000 → 00:00:05.900] S2: echo foxtrot\n"
    );
}

fn convodump(config_dir: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_convodump"));
    cmd.env("HOME_STILL_CONFIG_DIR", config_dir)
        .env_remove("HOME_STILL_CONVODUMP_CLIENT__SERVER_URL")
        .env_remove("HOME_STILL_CONVODUMP_CLIENT__TOKEN");
    cmd
}

#[test]
fn closed_port_exits_3() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.m4a");
    std::fs::write(&file, b"x").unwrap();
    let out = convodump(dir.path())
        .env(
            "HOME_STILL_CONVODUMP_CLIENT__SERVER_URL",
            "http://127.0.0.1:1",
        )
        .env("HOME_STILL_CONVODUMP_CLIENT__TOKEN", "t")
        .args(["media", "run"])
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr)
        .contains("cannot reach convodump server at http://127.0.0.1:1"));
}

#[test]
fn missing_token_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.m4a");
    std::fs::write(&file, b"x").unwrap();
    let out = convodump(dir.path())
        .args(["media", "run"])
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn missing_input_file_exits_1() {
    let dir = tempfile::tempdir().unwrap();
    let out = convodump(dir.path())
        .env("HOME_STILL_CONVODUMP_CLIENT__TOKEN", "t")
        .args(["media", "run"])
        .arg(dir.path().join("nonexistent.m4a"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}
