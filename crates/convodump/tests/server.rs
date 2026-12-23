//! In-process server tests: auth, health, and a full job with stub engine binaries.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use convodump::server::{router, AppState};
use convodump_core::config::ConvodumpConfig;
use convodump_core::models::{ConvoDump, EngineInfo};
use convodump_core::pcm::{write_wav, SAMPLE_RATE_HZ};

const TOKEN: &str = "test-token";
const FFPROBE_FIXTURE: &str = include_str!("../../convodump-core/tests/fixtures/ffprobe_mp4.json");
const FFPROBE_NOAUDIO_FIXTURE: &str =
    include_str!("../../convodump-core/tests/fixtures/ffprobe_noaudio.json");
const RTTM_FIXTURE: &str =
    include_str!("../../convodump-core/tests/fixtures/diar_two_speakers.rttm");

fn engine_info() -> EngineInfo {
    EngineInfo {
        name: "nemo-speech".into(),
        version: "9.9.9-test".into(),
        asr_model: "asr-test".into(),
        diarization_model: "diar-test".into(),
        diarization_preset: "v3-offline".into(),
        listener_model: None,
        language_requested: "auto".into(),
        affect: None,
    }
}

async fn spawn(cfg: ConvodumpConfig, work_dir: &Path) -> String {
    let state = AppState::new(cfg, engine_info(), work_dir.to_path_buf());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    format!("http://{addr}")
}

fn base_config() -> ConvodumpConfig {
    let mut cfg = ConvodumpConfig::default();
    cfg.server.token = TOKEN.into();
    cfg
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// What the stub engine hears in the fixture's three turns; the times are from the start of each.
const HEARD: [&str; 3] = [
    r#"{"text":"alpha bravo","duration":1.7,"languages":["en"],"words":[
        {"word":"alpha","start":0.1,"end":0.5},{"word":"bravo","start":0.9,"end":1.4}]}"#,
    r#"{"text":"delta","duration":0.9,"languages":["en"],"words":[{"word":"delta","start":0.2,"end":0.6}]}"#,
    r#"{"text":"echo golf","duration":1.8,"languages":["en"],"words":[
        {"word":"echo","start":0.2,"end":0.6},{"word":"golf","start":1.2,"end":1.6}]}"#,
];
const RECORDING_S: u32 = 7;

/// Stub ffprobe / ffmpeg / nemo-speech. ffmpeg "decodes" to a real WAV of silence, and nemo-speech
/// answers one transcript per WAV it is handed, by the order of the turns.
fn stub_engine(dir: &Path, ffprobe_json: &str, nemo_exit: i32) -> ConvodumpConfig {
    std::fs::write(dir.join("probe.json"), ffprobe_json).unwrap();
    std::fs::write(dir.join("diar.rttm"), RTTM_FIXTURE).unwrap();
    for (index, heard) in HEARD.iter().enumerate() {
        std::fs::write(dir.join(format!("heard-{index:06}.json")), heard).unwrap();
    }
    write_wav(
        &dir.join("decoded.wav"),
        &vec![0i16; (RECORDING_S * SAMPLE_RATE_HZ) as usize],
    )
    .unwrap();
    write_script(
        &dir.join("ffprobe"),
        &format!("cat {}/probe.json", dir.display()),
    );
    // The last argument is the output wav.
    write_script(
        &dir.join("ffmpeg"),
        &format!(
            "for a; do last=$a; done; cp {}/decoded.wav \"$last\"",
            dir.display()
        ),
    );
    write_script(
        &dir.join("nemo-speech"),
        &format!(
            "if [ {nemo_exit} -ne 0 ]; then echo boom >&2; exit {nemo_exit}; fi\n\
             cmd=$1; input=$2; shift\n\
             while [ $# -gt 0 ]; do case \"$1\" in --output|--output-dir) out=$2;; esac; shift; done\n\
             if [ \"$cmd\" = diarize ]; then cp {d}/diar.rttm \"$out\"; exit; fi\n\
             mkdir -p \"$out\"\n\
             for w in \"$input\"/*.wav; do n=$(basename \"$w\" .wav); cp {d}/heard-$n.json \"$out/$n.json\"; done",
            d = dir.display()
        ),
    );
    let mut cfg = base_config();
    cfg.engine.ffprobe_bin = dir.join("ffprobe").display().to_string();
    cfg.engine.ffmpeg_bin = dir.join("ffmpeg").display().to_string();
    cfg.engine.nemo_speech_bin = dir.join("nemo-speech").display().to_string();
    cfg.engine.affect = false;
    cfg
}

async fn send(url: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{url}/v1/media"))
        .bearer_auth(TOKEN)
        .multipart(upload_form())
        .send()
        .await
        .unwrap()
}

fn spoken(doc: &ConvoDump) -> Vec<(&str, &str, f64, f64)> {
    doc.transcript
        .segments
        .iter()
        .map(|s| (s.speaker.as_str(), s.text.as_str(), s.start_s, s.end_s))
        .collect()
}

fn upload_form() -> reqwest::multipart::Form {
    let part = reqwest::multipart::Part::bytes(b"not really media".to_vec())
        .file_name("../nested/clip.m4a");
    reqwest::multipart::Form::new().part("file", part)
}

#[tokio::test]
async fn health_is_open_and_reports_engine() {
    let work = tempfile::tempdir().unwrap();
    let url = spawn(base_config(), work.path()).await;
    let resp = reqwest::get(format!("{url}/v1/health")).await.unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["engine"]["version"], "9.9.9-test");
    assert_eq!(body["engine"]["language"], "auto");
    assert_eq!(body["busy"], false);
}

#[tokio::test]
async fn media_requires_the_right_token() {
    let work = tempfile::tempdir().unwrap();
    let url = spawn(base_config(), work.path()).await;
    let client = reqwest::Client::new();

    let no_token = client
        .post(format!("{url}/v1/media"))
        .multipart(upload_form())
        .send()
        .await
        .unwrap();
    assert_eq!(no_token.status(), 401);
    let body: serde_json::Value = no_token.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");

    let wrong = client
        .post(format!("{url}/v1/media"))
        .bearer_auth("wrong-token")
        .multipart(upload_form())
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);
}

#[tokio::test]
async fn missing_file_field_is_a_400() {
    let work = tempfile::tempdir().unwrap();
    let url = spawn(base_config(), work.path()).await;
    let form = reqwest::multipart::Form::new().text("language", "en");
    let resp = reqwest::Client::new()
        .post(format!("{url}/v1/media"))
        .bearer_auth(TOKEN)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], "missing_file");
}

#[tokio::test]
async fn full_job_returns_document_and_leaves_nothing_behind() {
    let work = tempfile::tempdir().unwrap();
    let stubs = tempfile::tempdir().unwrap();
    let url = spawn(stub_engine(stubs.path(), FFPROBE_FIXTURE, 0), work.path()).await;

    let resp = reqwest::Client::new()
        .post(format!("{url}/v1/media"))
        .bearer_auth(TOKEN)
        .multipart(upload_form().text("language", "en"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let doc: ConvoDump = resp.json().await.unwrap();

    assert_eq!(doc.schema_version, 4);
    assert_eq!(doc.source.file_name, "clip.m4a");
    assert_eq!(doc.source.size_bytes, 16);
    assert_eq!(doc.source.sha256.len(), 64);
    assert_eq!(doc.media.transcribed_stream_index, 1);
    assert_eq!(doc.engine.version, "9.9.9-test");
    assert_eq!(doc.engine.language_requested, "en");
    assert_eq!(doc.engine.diarization_preset, "v3-offline");
    assert_eq!(doc.engine.listener_model, None);
    assert_eq!(doc.transcript.languages, vec!["en"]);
    assert_eq!(doc.transcript.duration_s, 7.0);
    assert_eq!(
        spoken(&doc),
        vec![
            ("S1", "alpha bravo", 0.0, 1.5),
            ("S1", "delta", 3.8, 4.5),
            ("S2", "echo golf", 4.9, 6.5),
        ]
    );
    // A turn is heard with 0.1 s before it, so `delta` at 0.2 s of its piece is at 3.9 s.
    let delta = &doc.transcript.words[2];
    assert_eq!(
        (delta.text.as_str(), delta.start_s, delta.end_s),
        ("delta", 3.9, 4.3)
    );
    assert_eq!(delta.agreed, None);
    assert_eq!(doc.transcript.segments[2].gap_s, Some(0.4));
    // A stubbed second of silence has no voice to measure.
    assert_eq!(doc.transcript.segments[0].voice, None);
    assert_eq!(
        std::fs::read_dir(work.path()).unwrap().count(),
        0,
        "job dir must be removed"
    );
}

/// A second listener that answers each request in turn, and what it was asked.
async fn listener(
    answers: Vec<(u16, &'static str)>,
) -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
) {
    use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>;
    let seen: Seen = Default::default();
    async fn answer(
        State((answers, seen)): State<(Vec<(u16, &'static str)>, Seen)>,
        Json(body): Json<serde_json::Value>,
    ) -> (StatusCode, String) {
        let mut seen = seen.lock().unwrap();
        let (status, text) = answers[seen.len() % answers.len()];
        seen.push(body);
        (StatusCode::from_u16(status).unwrap(), text.to_owned())
    }
    let app = Router::new()
        .route("/hear", post(answer))
        .with_state((answers, seen.clone()));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hear", socket.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    (url, seen)
}

#[tokio::test]
async fn a_second_listener_gives_the_words_and_the_confidence() {
    let work = tempfile::tempdir().unwrap();
    let stubs = tempfile::tempdir().unwrap();
    let (at, seen) = listener(vec![
        (200, r#"{"text":"Alpha, bravo!"}"#),
        (200, r#"{"text":"Delta."}"#),
        (200, r#"{"text":"Echo foxtrot golf."}"#),
    ])
    .await;
    let mut cfg = stub_engine(stubs.path(), FFPROBE_FIXTURE, 0);
    cfg.engine.listener.url = at;
    cfg.engine.listener.model = "ears-test".into();
    // The gate is passed once before every request.
    write_script(
        &stubs.path().join("gate"),
        &format!("echo open >> {}/passed", stubs.path().display()),
    );
    cfg.engine.listener.gate = vec![stubs.path().join("gate").display().to_string()];
    let url = spawn(cfg, work.path()).await;

    let resp = send(&url).await;
    assert_eq!(resp.status(), 200);
    let doc: ConvoDump = resp.json().await.unwrap();
    assert_eq!(doc.engine.listener_model.as_deref(), Some("ears-test"));
    assert_eq!(
        doc.transcript
            .segments
            .iter()
            .map(|s| (s.text.as_str(), s.confidence))
            .collect::<Vec<_>>(),
        vec![
            ("Alpha, bravo!", Some(1.0)),
            ("Delta.", Some(1.0)),
            ("Echo foxtrot golf.", Some(0.67)),
        ]
    );
    let foxtrot = &doc.transcript.words[4];
    assert_eq!(foxtrot.agreed, Some(false));
    // It stands between the two words the engine timed: echo ends at 5.4 s, golf starts at 6.0 s.
    assert_eq!((foxtrot.start_s, foxtrot.end_s), (5.4, 6.0));

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0]["model"], "ears-test");
    assert_eq!(seen[0]["input_audio"]["format"], "wav");
    assert!(seen[0]["input_audio"]["data"]
        .as_str()
        .unwrap()
        .starts_with("UklGR"));
    assert_eq!(
        seen[0].as_object().unwrap().len(),
        2,
        "no other field is sent"
    );
    let passed = std::fs::read_to_string(stubs.path().join("passed")).unwrap();
    assert_eq!(passed.lines().count(), 3);
}

#[tokio::test]
async fn a_listener_nobody_answers_for_is_named_with_its_reason() {
    let work = tempfile::tempdir().unwrap();
    let stubs = tempfile::tempdir().unwrap();
    let mut cfg = stub_engine(stubs.path(), FFPROBE_FIXTURE, 0);
    cfg.engine.listener.url = "http://127.0.0.1:9/hear".into();
    let url = spawn(cfg, work.path()).await;
    let resp = send(&url).await;
    assert_eq!(resp.status(), 502);
    let body: serde_json::Value = resp.json().await.unwrap();
    let told = body["error"]["cause"].as_str().unwrap();
    assert!(told.contains("refused"), "{told}");
}

/// There is one way through a job: a listener that fails is not replaced by the engine's own words.
#[tokio::test]
async fn a_listener_that_fails_fails_the_job() {
    for (answer, gate, cause) in [
        ((503, "ears are warming up"), "true", "ears are warming up"),
        ((200, r#"{"words":[]}"#), "true", "without a text"),
        (
            (200, r#"{"text":"x"}"#),
            "echo in a talk >&2; exit 1",
            "in a talk",
        ),
    ] {
        let work = tempfile::tempdir().unwrap();
        let stubs = tempfile::tempdir().unwrap();
        let (at, _) = listener(vec![answer]).await;
        let mut cfg = stub_engine(stubs.path(), FFPROBE_FIXTURE, 0);
        cfg.engine.listener.url = at;
        write_script(&stubs.path().join("gate"), gate);
        cfg.engine.listener.gate = vec![stubs.path().join("gate").display().to_string()];
        let url = spawn(cfg, work.path()).await;
        let resp = send(&url).await;
        assert_eq!(resp.status(), 502);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["error"]["code"], "listener_failed");
        let told = body["error"]["cause"].as_str().unwrap();
        assert!(told.contains(cause), "{told}");
        assert_eq!(std::fs::read_dir(work.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn media_without_audio_is_422() {
    let work = tempfile::tempdir().unwrap();
    let stubs = tempfile::tempdir().unwrap();
    let url = spawn(
        stub_engine(stubs.path(), FFPROBE_NOAUDIO_FIXTURE, 0),
        work.path(),
    )
    .await;
    let resp = reqwest::Client::new()
        .post(format!("{url}/v1/media"))
        .bearer_auth(TOKEN)
        .multipart(upload_form())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 422);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], "no_audio_stream");
}

#[tokio::test]
async fn engine_failure_is_502_with_stderr_cause() {
    let work = tempfile::tempdir().unwrap();
    let stubs = tempfile::tempdir().unwrap();
    let url = spawn(stub_engine(stubs.path(), FFPROBE_FIXTURE, 3), work.path()).await;
    let resp = reqwest::Client::new()
        .post(format!("{url}/v1/media"))
        .bearer_auth(TOKEN)
        .multipart(upload_form())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 502);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], "engine_failed");
    assert_eq!(body["error"]["cause"], "boom");
    assert_eq!(std::fs::read_dir(work.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn oversize_upload_is_413() {
    let work = tempfile::tempdir().unwrap();
    let mut cfg = base_config();
    cfg.server.max_upload_mb = 1;
    let url = spawn(cfg, work.path()).await;
    let part = reqwest::multipart::Part::bytes(vec![0u8; 2 * 1024 * 1024]).file_name("big.wav");
    let resp = reqwest::Client::new()
        .post(format!("{url}/v1/media"))
        .bearer_auth(TOKEN)
        .multipart(reqwest::multipart::Form::new().part("file", part))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 413);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], "too_large");
}
