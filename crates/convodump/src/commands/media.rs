use std::path::{Path, PathBuf};
use std::sync::Arc;

use convodump_core::config::{self, CliOverrides};
use hs_common::exit_codes::{GENERAL_ERROR, PARTIAL_SUCCESS, SUCCESS};
use hs_common::global_args::{GlobalArgs, OutputFormat};
use hs_common::reporter::Reporter;

use crate::cli::{Format, MediaRunArgs};
use crate::client;
use crate::exit::ExitError;
use crate::output::render_text;
use crate::yaml::render_yaml;

const OUTPUT_SUFFIX_JSON: &str = ".convodump.json";
const OUTPUT_SUFFIX_YAML: &str = ".convodump.yaml";
const OUTPUT_SUFFIX_TEXT: &str = ".convodump.txt";

fn output_path(dir: &Path, input: &Path, suffix: &str) -> PathBuf {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".into());
    dir.join(format!("{stem}{suffix}"))
}

/// The suffixes one run writes; `Both` is two files from one transcription.
fn suffixes_for(format: Format) -> &'static [&'static str] {
    match format {
        Format::Yaml => &[OUTPUT_SUFFIX_YAML],
        Format::Json => &[OUTPUT_SUFFIX_JSON],
        Format::Text => &[OUTPUT_SUFFIX_TEXT],
        Format::Both => &[OUTPUT_SUFFIX_JSON, OUTPUT_SUFFIX_YAML],
    }
}

pub async fn run(args: MediaRunArgs, global: &GlobalArgs, reporter: Arc<dyn Reporter>) -> u8 {
    let cfg = match config::load(CliOverrides {
        server_url: args.server_url.clone(),
        bind: None,
    }) {
        Ok(cfg) => cfg,
        Err(e) => {
            ExitError::usage(e.to_string()).report(&reporter);
            return hs_common::exit_codes::USAGE_ERROR;
        }
    };
    if cfg.client.token.is_empty() {
        ExitError::usage("client.token is empty")
            .fix("set client.token in ~/.home-still/convodump/config.yaml")
            .report(&reporter);
        return hs_common::exit_codes::USAGE_ERROR;
    }
    let json_mode = matches!(global.output, OutputFormat::Json | OutputFormat::Ndjson);

    if matches!(args.format, Format::Both) && args.out_dir.is_none() {
        ExitError::usage("--format both needs --out-dir")
            .fix("pass --out-dir DIR so the JSON and YAML are written to files")
            .report(&reporter);
        return hs_common::exit_codes::USAGE_ERROR;
    }

    if let Some(dir) = &args.out_dir {
        if let Err(e) = std::fs::create_dir_all(dir) {
            ExitError::general(format!("cannot create {}", dir.display()))
                .why(e.to_string())
                .report(&reporter);
            return GENERAL_ERROR;
        }
    }

    let mut succeeded = 0usize;
    let mut first_failure: Option<u8> = None;
    for path in &args.files {
        match run_one(&args, &cfg.client, path, json_mode, &reporter).await {
            Ok(()) => succeeded += 1,
            Err(err) => {
                err.report(&reporter);
                first_failure.get_or_insert(err.code);
            }
        }
    }
    match (succeeded, first_failure) {
        (_, None) => SUCCESS,
        (0, Some(code)) => code,
        (_, Some(_)) => PARTIAL_SUCCESS,
    }
}

async fn run_one(
    args: &MediaRunArgs,
    client_cfg: &convodump_core::config::ClientConfig,
    path: &Path,
    json_mode: bool,
    reporter: &Arc<dyn Reporter>,
) -> Result<(), ExitError> {
    let meta = std::fs::metadata(path).map_err(|e| {
        ExitError::general(format!("cannot read {}", path.display())).why(e.to_string())
    })?;
    if !meta.is_file() {
        return Err(ExitError::general(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    let suffixes = suffixes_for(args.format);
    let targets: Vec<PathBuf> = match args.out_dir.as_deref() {
        Some(dir) => suffixes.iter().map(|s| output_path(dir, path, s)).collect(),
        None => Vec::new(),
    };
    // Before transcribing: a refusal must cost no engine time.
    for target in &targets {
        if target.exists() && !args.force {
            return Err(
                ExitError::general(format!("{} already exists", target.display()))
                    .fix("pass --force to overwrite it"),
            );
        }
    }

    let doc = client::transcribe(client_cfg, path, args.language.as_deref(), reporter).await?;

    if !targets.is_empty() {
        for target in &targets {
            let (rendered, format_name, ending) = match target.extension().and_then(|e| e.to_str())
            {
                Some("yaml") => (render_yaml(&doc), "yaml", "\n"),
                Some("txt") => (render_text(&doc), "text", ""),
                _ => (
                    serde_json::to_string_pretty(&doc).map_err(|e| {
                        ExitError::general("cannot serialize the result").why(e.to_string())
                    })?,
                    "json",
                    "\n",
                ),
            };
            std::fs::write(target, rendered + ending).map_err(|e| {
                ExitError::general(format!("cannot write {}", target.display())).why(e.to_string())
            })?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "result",
                        "input": doc.source.file_name,
                        "output": target.display().to_string(),
                        "format": format_name,
                    })
                );
            } else {
                println!("{}", target.display());
            }
        }
    } else if json_mode {
        let line = serde_json::to_string(&doc)
            .map_err(|e| ExitError::general("cannot serialize the result").why(e.to_string()))?;
        println!("{line}");
    } else {
        match args.format {
            Format::Yaml => print!("{}", render_yaml(&doc)),
            Format::Json => println!(
                "{}",
                serde_json::to_string_pretty(&doc).map_err(|e| {
                    ExitError::general("cannot serialize the result").why(e.to_string())
                })?
            ),
            Format::Text => print!("{}", render_text(&doc)),
            Format::Both => unreachable!("--format both is refused without --out-dir above"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_path_uses_the_format_suffix() {
        let dir = Path::new("/tmp/out");
        let input = Path::new("/mem/vm-20261202.m4a");
        assert_eq!(
            output_path(dir, input, OUTPUT_SUFFIX_JSON),
            PathBuf::from("/tmp/out/vm-20261202.convodump.json")
        );
        assert_eq!(
            output_path(dir, input, OUTPUT_SUFFIX_YAML),
            PathBuf::from("/tmp/out/vm-20261202.convodump.yaml")
        );
    }

    #[test]
    fn both_writes_one_of_each_and_yaml_is_the_default() {
        assert_eq!(Format::default(), Format::Yaml);
        assert_eq!(
            suffixes_for(Format::Both),
            &[OUTPUT_SUFFIX_JSON, OUTPUT_SUFFIX_YAML]
        );
        assert_eq!(suffixes_for(Format::default()), &[OUTPUT_SUFFIX_YAML]);
        assert_eq!(suffixes_for(Format::Json), &[OUTPUT_SUFFIX_JSON]);
        assert_eq!(suffixes_for(Format::Text), &[OUTPUT_SUFFIX_TEXT]);
    }
}
