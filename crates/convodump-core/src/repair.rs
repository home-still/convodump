//! ASR repair: run-together or misheard sentences rewritten by a language model.
//!
//! The verbatim transcript is the document's record, so the stage never touches `text`; it writes
//! `text_repaired` beside it and names the model in `transcript.repair`. The stage is an external
//! program named by `engine.repair_bin`, handed a plan of the word-bearing turns:
//!
//! ```json
//! { "turns": [ { "index": 0, "text": "everything after" } ] }
//! ```
//!
//! and it answers one record per turn it repaired:
//!
//! ```json
//! { "model": "hermes-4-14b", "turns": [ { "index": 0, "text": "Everything after." } ] }
//! ```
//!
//! A turn the answer omits keeps `text_repaired: None` — the stage never invents a sentence. The
//! stage failing is not the job failing: a missing program or a bad answer leaves `text_repaired`
//! absent and the transcript intact.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::config::EngineConfig;
use crate::error::{stderr_tail, ConvodumpError, Result};
use crate::models::{RepairModels, Segment};

/// What the stage is asked to repair: one entry per word-bearing turn, in document order.
#[derive(Debug, Serialize)]
struct Plan<'a> {
    turns: Vec<PlanTurn<'a>>,
}

#[derive(Debug, Serialize)]
struct PlanTurn<'a> {
    index: u32,
    text: &'a str,
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    turns: Vec<AnswerTurn>,
}

#[derive(Debug, Deserialize)]
struct AnswerTurn {
    index: u32,
    text: String,
}

/// A turn with no recognized word has nothing to repair, and an empty one has no sentence either.
fn is_repairable(segment: &Segment) -> bool {
    segment.first_word.is_some() && !segment.text.trim().is_empty()
}

/// Runs the stage and writes repairs onto `segments`. Returns the model and how many answers were
/// identical to the original, or `None` when the stage is switched off.
pub async fn run_repair(
    cfg: &EngineConfig,
    segments: &mut [Segment],
    job_dir: &Path,
) -> Result<Option<RepairModels>> {
    if !cfg.repair {
        return Ok(None);
    }
    let plan_path = job_dir.join("repair-plan.json");
    let out_path = job_dir.join("repair.json");
    let plan = Plan {
        turns: segments
            .iter()
            .filter(|s| is_repairable(s))
            .map(|s| PlanTurn {
                index: s.index,
                text: &s.text,
            })
            .collect(),
    };
    let plan_json = serde_json::to_vec(&plan)
        .map_err(|e| ConvodumpError::EngineOutput(format!("repair plan: {e}")))?;
    tokio::fs::write(&plan_path, plan_json).await?;

    let mut cmd = match cfg.repair_wrapper.split_first() {
        Some((program, rest)) => {
            let mut c = Command::new(program);
            c.args(rest).arg(&cfg.repair_bin);
            c
        }
        None => Command::new(&cfg.repair_bin),
    };
    cmd.arg("--plan")
        .arg(&plan_path)
        .arg("--out")
        .arg(&out_path);
    if cfg.repair_batch > 0 {
        cmd.args(["--batch", &cfg.repair_batch.to_string()]);
    }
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
    // The stage reports dropped batches on stderr and still exits 0; carry that into the log so a
    // partial repair is visible instead of looking like a model that found nothing to fix.
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !stderr.trim().is_empty() {
        eprintln!("repair stage: {}", stderr.trim());
    }
    let raw = tokio::fs::read_to_string(&out_path).await?;
    let answer: Answer = serde_json::from_str(&raw)
        .map_err(|e| ConvodumpError::EngineOutput(format!("repair stage: {e}")))?;
    let model = answer.model.ok_or_else(|| {
        ConvodumpError::EngineOutput("repair stage: answer names no model".into())
    })?;

    let mut by_index: BTreeMap<u32, String> = answer
        .turns
        .into_iter()
        .map(|t| (t.index, t.text))
        .collect();
    let mut unchanged = 0u32;
    for segment in segments.iter_mut() {
        if !is_repairable(segment) {
            continue;
        }
        let Some(repaired) = by_index.remove(&segment.index) else {
            continue;
        };
        let repaired = repaired.trim();
        if repaired.is_empty() || repaired == segment.text.trim() {
            unchanged += 1;
            continue;
        }
        segment.text_repaired = Some(repaired.to_owned());
    }

    Ok(Some(RepairModels { model, unchanged }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EngineConfig;
    use std::os::unix::fs::PermissionsExt;

    fn seg(index: u32, text: &str) -> Segment {
        Segment {
            index,
            speaker: "S1".into(),
            start_s: 0.0,
            end_s: 1.0,
            start_tc: String::new(),
            end_tc: String::new(),
            duration_s: 1.0,
            gap_s: None,
            overlap_s: 0.0,
            confidence: None,
            text: text.into(),
            text_repaired: None,
            first_word: Some(0),
            last_word: Some(0),
            voice: None,
            emotion: None,
            sentiment: None,
        }
    }

    /// A stub stage that copies the plan's turns into an answer, applying `body` to each text.
    fn stub(dir: &Path, body: &str) {
        let path = dir.join("repair-stub.sh");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in --plan) p=$2; shift 2;; \
                 --out) o=$2; shift 2;; *) shift;; esac; done\npython3 - \"$p\" \"$o\" <<'PY'\n\
                 import json,sys\n\
                 plan=json.load(open(sys.argv[1]))\n\
                 turns=[{{'index':t['index'],'text':(lambda s: {body})(t['text'])}} for t in plan['turns']]\n\
                 json.dump({{'model':'stub','turns':turns}},open(sys.argv[2],'w'))\n\
                 PY\n"
            ),
        )
        .expect("write stub");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub");
    }

    fn cfg(dir: &Path) -> EngineConfig {
        EngineConfig {
            repair: true,
            repair_bin: dir.join("repair-stub.sh").display().to_string(),
            ..EngineConfig::default()
        }
    }

    #[tokio::test]
    async fn a_turn_the_model_left_alone_is_counted_unchanged() {
        let dir = tempfile::tempdir().expect("tempdir");
        stub(dir.path(), "s.strip()");
        let mut segments = vec![seg(0, "everything after")];
        let models = run_repair(&cfg(dir.path()), &mut segments, dir.path())
            .await
            .expect("stage runs")
            .expect("stage answers");
        assert_eq!(models.model, "stub");
        assert_eq!(models.unchanged, 1);
        assert!(segments[0].text_repaired.is_none());
        assert_eq!(segments[0].text, "everything after");
    }

    #[tokio::test]
    async fn an_unanswered_turn_stays_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        stub(dir.path(), "s.strip()+'.'");
        let mut segments = vec![seg(0, "everything after"), seg(1, "")];
        // The empty turn is not in the plan, so the stub cannot answer it.
        let models = run_repair(&cfg(dir.path()), &mut segments, dir.path())
            .await
            .expect("stage runs")
            .expect("stage answers");
        assert_eq!(models.unchanged, 0);
        assert_eq!(
            segments[0].text_repaired.as_deref(),
            Some("everything after.")
        );
        assert_eq!(segments[0].text, "everything after");
        assert!(segments[1].text_repaired.is_none());
    }

    #[tokio::test]
    async fn a_switched_off_stage_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut cfg = cfg(dir.path());
        cfg.repair = false;
        let mut segments = vec![seg(0, "everything after")];
        let models = run_repair(&cfg, &mut segments, dir.path())
            .await
            .expect("no stage");
        assert!(models.is_none());
        assert!(segments[0].text_repaired.is_none());
    }
}
