//! The runs recognized by `nemo-speech`, all of them behind one load of the model.

use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use crate::config::EngineConfig;
use crate::engine::{parse_nemo_json, EngineTranscript};
use crate::error::{stderr_tail, ConvodumpError, Result};
use crate::pcm::{write_wav, Pcm};
use crate::runs::Run;

fn stem(index: usize) -> String {
    format!("{index:06}")
}

/// What was heard in each run, its words timed from the start of the recording.
pub async fn recognize(
    cfg: &EngineConfig,
    language: &str,
    runs: &[Run],
    pcm: &mut Pcm,
    job_dir: &Path,
) -> Result<Vec<EngineTranscript>> {
    if runs.is_empty() {
        return Ok(Vec::new());
    }
    let (cut, heard) = (job_dir.join("runs"), job_dir.join("heard"));
    std::fs::create_dir(&cut)?;
    for (index, run) in runs.iter().enumerate() {
        let samples = pcm.stretch(run.start_s - cfg.turn_pad_s, run.end_s + cfg.turn_pad_s)?;
        write_wav(&cut.join(format!("{}.wav", stem(index))), &samples)?;
    }

    let mut cmd = match cfg.wrapper.split_first() {
        Some((program, rest)) => {
            let mut c = Command::new(program);
            c.args(rest).arg(&cfg.nemo_speech_bin);
            c
        }
        None => Command::new(&cfg.nemo_speech_bin),
    };
    cmd.arg("transcribe")
        .arg(&cut)
        .args(["--model", &cfg.asr_model])
        .args(["--language", language])
        .args(["--format", "json", "--word-times", "--output-dir"])
        .arg(&heard)
        .args(["--concurrency", &cfg.asr_concurrency.to_string()]);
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

    let mut transcripts = Vec::with_capacity(runs.len());
    for (index, run) in runs.iter().enumerate() {
        let path = heard.join(format!("{}.json", stem(index)));
        let text = std::fs::read_to_string(&path).map_err(|e| {
            ConvodumpError::EngineOutput(format!("no transcript of run {index}: {e}"))
        })?;
        let mut transcript = parse_nemo_json(&text)?;
        let offset_s = (run.start_s - cfg.turn_pad_s).max(0.0);
        for word in &mut transcript.words {
            word.start += offset_s;
            word.end += offset_s;
        }
        transcripts.push(transcript);
    }
    Ok(transcripts)
}
