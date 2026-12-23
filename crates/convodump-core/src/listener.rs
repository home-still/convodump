//! The second listener: a stronger recognizer behind an HTTP endpoint, asked for each run.
//!
//! The engine's word confidences are 1.0 for every word, which says nothing. Two recognizers that
//! know nothing of each other do say something: on ten home conversations of the Santa Barbara Corpus
//! a word both heard was right far more often than one only the listener heard (README, "How sure a
//! word is"). The listener's words are the text; the engine's give them their times.
//!
//! The request is the one OpenRouter's transcription endpoint takes, one WAV at a time:
//! `{"model": …, "input_audio": {"data": <base64>, "format": "wav"}}` → `{"text": …}`.

use std::process::Stdio;
use std::time::Duration;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::json;
use tokio::process::Command;

use crate::config::{EngineConfig, ListenerConfig};
use crate::error::{stderr_tail, ConvodumpError, Result};
use crate::pcm::{wav_bytes, Pcm};
use crate::runs::Run;

const ERROR_BODY_CHARS: usize = 300;

#[derive(Deserialize)]
struct Answer {
    text: String,
}

fn failed(why: impl std::fmt::Display) -> ConvodumpError {
    ConvodumpError::Listener(why.to_string())
}

/// reqwest's own words end at "error sending request"; the reason stands behind it.
fn unreached(error: reqwest::Error) -> ConvodumpError {
    let mut why = error.to_string();
    let mut behind = std::error::Error::source(&error);
    while let Some(cause) = behind {
        why = format!("{why}: {cause}");
        behind = cause.source();
    }
    failed(why)
}

/// Runs the gate program, which returns when the listener may be used: a listener that also serves
/// something live is asked only while that is quiet.
async fn wait_at_the_gate(gate: &[String]) -> Result<()> {
    let Some((program, args)) = gate.split_first() else {
        return Ok(());
    };
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| failed(format!("cannot run the gate {program}: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    Err(failed(format!(
        "the gate {program} closed: {}",
        stderr_tail(&out.stderr)
    )))
}

async fn ask(http: &reqwest::Client, cfg: &ListenerConfig, wav: &[u8]) -> Result<String> {
    let body = json!({
        "model": cfg.model,
        "input_audio": {
            "data": base64::engine::general_purpose::STANDARD.encode(wav),
            "format": "wav",
        },
    });
    let response = http
        .post(&cfg.url)
        .json(&body)
        .send()
        .await
        .map_err(unreached)?;
    let status = response.status();
    let text = response.text().await.map_err(unreached)?;
    if !status.is_success() {
        let shown: String = text.chars().take(ERROR_BODY_CHARS).collect();
        return Err(failed(format!("HTTP {status}: {shown}")));
    }
    serde_json::from_str::<Answer>(&text)
        .map(|a| a.text)
        .map_err(|e| failed(format!("answered without a text: {e}")))
}

/// What the listener heard in each run.
pub async fn listen(cfg: &EngineConfig, runs: &[Run], pcm: &mut Pcm) -> Result<Vec<String>> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(cfg.listener.timeout_secs))
        .build()
        .map_err(failed)?;
    let mut heard = Vec::with_capacity(runs.len());
    for run in runs {
        wait_at_the_gate(&cfg.listener.gate).await?;
        let samples = pcm.stretch(run.start_s - cfg.turn_pad_s, run.end_s + cfg.turn_pad_s)?;
        heard.push(ask(&http, &cfg.listener, &wav_bytes(&samples)).await?);
    }
    Ok(heard)
}
