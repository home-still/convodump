//! One job: ffprobe -> ffmpeg decode -> diarize -> each turn recognized -> [`ConvoDump`].

use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use tokio::process::Command;

use crate::affect::run_affect;
use crate::align::{alone, timed, Heard};
use crate::config::EngineConfig;
use crate::diarize::run_diarize;
use crate::error::{stderr_tail, ConvodumpError, Result};
use crate::listener::listen;
use crate::models::{ConvoDump, EngineInfo, Source, Timing, ENGINE_NAME, SCHEMA_VERSION};
use crate::pcm::{Pcm, SAMPLE_RATE_HZ};
use crate::probe::parse_ffprobe;
use crate::recognize::recognize;
use crate::repair::run_repair;
use crate::runs::{cut_long, join_turns};
use crate::segments::build_transcript;
use crate::voice;

const AUDIO_CHANNELS: &str = "1";

struct Output {
    status_ok: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

async fn run(mut cmd: Command) -> Result<Output> {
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
    Ok(Output {
        status_ok: out.status.success(),
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

/// `job_dir` contains the uploaded file as `input`; the decoded audio, the RTTM and what was heard in
/// each turn are written there.
pub async fn run_job(
    cfg: &EngineConfig,
    engine_version: &str,
    job_dir: &Path,
    source: Source,
    language: &str,
) -> Result<ConvoDump> {
    let total = Instant::now();
    let input = job_dir.join("input");
    let wav = job_dir.join("audio.wav");

    // 1. probe
    let t = Instant::now();
    let mut cmd = Command::new(&cfg.ffprobe_bin);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-show_chapters",
    ])
    .arg(&input);
    let out = run(cmd).await?;
    if !out.status_ok {
        return Err(ConvodumpError::UnreadableMedia {
            stderr_tail: stderr_tail(&out.stderr),
        });
    }
    let media = parse_ffprobe(&String::from_utf8_lossy(&out.stdout))?;
    let probe_ms = t.elapsed().as_millis() as u64;

    // 2. decode
    let t = Instant::now();
    let mut cmd = Command::new(&cfg.ffmpeg_bin);
    cmd.args(["-nostdin", "-v", "error", "-i"])
        .arg(&input)
        .arg("-map")
        .arg(format!("0:{}", media.transcribed_stream_index))
        .args([
            "-ac",
            AUDIO_CHANNELS,
            "-ar",
            &SAMPLE_RATE_HZ.to_string(),
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&wav);
    let out = run(cmd).await?;
    if !out.status_ok {
        return Err(ConvodumpError::Decode {
            stderr_tail: stderr_tail(&out.stderr),
        });
    }
    let decode_ms = t.elapsed().as_millis() as u64;
    let mut pcm = Pcm::open(&wav)?;

    // 3. diarize: who spoke when, and so the stretches that are recognized one by one
    let t = Instant::now();
    let turns = run_diarize(cfg, &wav, &job_dir.join("diar.rttm")).await?;
    let runs = cut_long(join_turns(&turns, cfg.turn_gap_s), cfg.turn_max_s, &mut pcm)?;
    let diarize_ms = t.elapsed().as_millis() as u64;

    // 4. recognize each stretch, once by the engine and once more by the second listener
    let t = Instant::now();
    let engine_heard = recognize(cfg, language, &runs, &mut pcm, job_dir).await?;
    let engine_ms = t.elapsed().as_millis() as u64;
    let mut languages: Vec<String> = Vec::new();
    for language in engine_heard.iter().flat_map(|e| &e.languages) {
        if !languages.contains(language) {
            languages.push(language.clone());
        }
    }
    let t = Instant::now();
    let heard: Vec<Vec<Heard>> = if cfg.listener.url.is_empty() {
        engine_heard
            .iter()
            .zip(&runs)
            .map(|(engine, run)| alone(&engine.words, run.start_s, run.end_s))
            .collect()
    } else {
        listen(cfg, &runs, &mut pcm)
            .await?
            .iter()
            .zip(&engine_heard)
            .zip(&runs)
            .map(|((text, engine), run)| timed(text, &engine.words, run.start_s, run.end_s))
            .collect()
    };
    let listen_ms = t.elapsed().as_millis() as u64;

    let mut transcript = build_transcript(&runs, heard, languages, pcm.seconds());

    let t = Instant::now();
    voice::measure(&mut pcm, &mut transcript.segments, &mut transcript.speakers)?;
    let voice_ms = t.elapsed().as_millis() as u64;

    // 5. affect: per-turn voice emotion and text sentiment. A failure here is not a job failure.
    let (affect, affect_skipped) = match run_affect(
        cfg,
        &wav,
        &mut transcript.segments,
        &mut transcript.speakers,
        job_dir,
    )
    .await
    {
        Ok((models, skipped)) => (models, skipped),
        Err(e) => {
            eprintln!("affect stage skipped: {e}");
            (None, 0)
        }
    };
    transcript.affect_skipped_segments = affect_skipped;

    // 6. repair: ASR errors fixed by a language model. `text` is untouched; a failure is not a job failure.
    match run_repair(cfg, &mut transcript.segments, job_dir).await {
        Ok(models) => transcript.repair = models,
        Err(e) => eprintln!("repair stage skipped: {e}"),
    }

    Ok(ConvoDump {
        schema_version: SCHEMA_VERSION,
        convodump_version: env!("CARGO_PKG_VERSION").into(),
        source,
        media,
        engine: EngineInfo {
            name: ENGINE_NAME.into(),
            version: engine_version.into(),
            asr_model: cfg.asr_model.clone(),
            diarization_model: cfg.diarization_model.clone(),
            diarization_preset: cfg.diarization_preset.clone(),
            listener_model: (!cfg.listener.url.is_empty()).then(|| cfg.listener.model.clone()),
            language_requested: language.into(),
            affect,
        },
        transcript,
        timing: Timing {
            probe_ms,
            decode_ms,
            diarize_ms,
            engine_ms,
            listen_ms,
            voice_ms,
            total_ms: total.elapsed().as_millis() as u64,
        },
    })
}
