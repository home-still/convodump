# Changelog

## [Unreleased]

## [0.3.0] - 2026-12-23

### Changed
- Every speaker's turn is now recognized on its own instead of the whole recording in long chunks. The
  recognizer stamped words up to half a second late, so the last words of a turn fell into the pause
  after it or onto the next speaker: over 79 recordings (196,034 words) 4.2 % of all words belonged to no
  turn and 15 % of turns had no words. On
  ten hand-transcribed home conversations the words that are wrong, missing or on the wrong speaker fell
  from 29.8 % to 20.8 % (README, "How good it is").
- The default recognizer is `parakeet-tdt-0.6b-v3`, whose word times are right to within a few hundredths
  of a second. Pull it once: `nemo-speech pull nvidia/parakeet-tdt-0.6b-v3`.
- Schema version 4. `talk_time_s` is the length of a speaker's turns; it was the sum of their words'
  lengths. `confidence` is the share of a turn's words two recognizers both heard, and is absent with
  one; the engine's own was 1.0 for every word. Every segment and word has a speaker.
- A turn without words (a laugh, a sigh) is shown in the YAML view with an empty text.

### Added
- `engine.listener`: a second recognizer asked for every turn over HTTP, with an optional gate program
  that holds a request back while the recognizer serves something live.
- `gap_s` and `overlap_s` on every turn: how it met the other speaker's last one.
- `voice` on every turn and speaker: pitch and level against that speaker's own usual, by Boersma's
  autocorrelation method.
- `engine.turn_gap_s`, `turn_max_s`, `turn_pad_s` and `asr_concurrency`.

### Removed
- `engine.offline_chunk_max_s`, `engine.recognition_mode`, `transcript.confidence`,
  `transcript.unattributed_word_count` and the words' `confidence`.

### Added since 0.2.0
- Schema version 3: every turn carries `duration_s` and `confidence` (the mean of its word
  confidences), and `text_repaired` beside the verbatim `text`. `transcript.repair` names the
  model that wrote it and counts the turns it left unchanged.
- Per-turn voice emotion and text sentiment from the new affect stage (`engine.affect`, on by
  default; `engine.affect_bin`), with speaker-level duration-weighted averages.
- A repair stage (`engine.repair`, off by default; `engine.repair_bin`,
  `engine.repair_batch`) that rewrites ASR errors through a language model. `text` stays the
  source of record; a turn the model declines has no `text_repaired`.
- `--format yaml` renders the document as a flat, per-turn YAML view; it is now the default for
  `convodump media run`, both on stdout and in `--out-dir`. `--format json|text` and
  `--format both` (JSON and YAML from one transcription, needs `--out-dir`) accompany it.
  `--output json|ndjson` keeps printing the compact JSON document.

## [0.2.0] - 2026-11-18

### Changed
- Recognition now runs in offline (full-attention) chunks of at most `engine.offline_chunk_max_s`
  (390 s, the engine's own cutoff) instead of one cache-aware streaming pass over long audio, which
  measured 0.1269 -> 0.118 WER on the reference memo.
- Diarization runs as its own `nemo-speech diarize` pass (`engine.diarization_preset`, default
  `v3-offline`); its turns are the transcript's segments and its word-to-turn overlap assigns
  speakers, instead of relying on recognizer word spans. Measured 0.273 -> 0.118 DER on the memo and
  0.233 -> 0.133 on AMI ES2015b, and it removed a spurious extra speaker.
- Schema version 2: `timing.diarize_ms`, `engine.diarization_preset`, `engine.recognition_mode`.

## [0.1.0] - 2026-11-18

### Added
- `convodump media run`: upload audio or video files to a ConvoDump server and print a
  diarized, time-coded transcript or write `<stem>.convodump.json` (schema version 1:
  media metadata, speakers, segments, words).
- `convodump server run` / `server status`: HTTP API (`/v1/health`, `/v1/media`) over
  ffprobe, ffmpeg and NeMo-Speech.cpp 0.3.0 (`nemotron-3.5-asr-streaming-0.6b`,
  `Nemotron-3-Diarization`); one job at a time, bearer-token auth, nothing kept after a job.
- `engine.wrapper` argv prefix for GPU schedulers.
- `scripts/privacy-scan.sh` with pre-commit / pre-push hooks and a CI job.
- Verified on a one-hour file: 3600 s transcribed in about 7.3 minutes with a peak engine
  resident set of about 2.3 GiB, so `--stream` is not used.
