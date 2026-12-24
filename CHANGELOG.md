# Changelog

## [Unreleased]

## [0.3.2] - 2026-12-24

The first published release with the fix below: 0.3.1 was tagged, and its release was stopped by the
repository's own privacy check.

## [0.3.1] - 2026-12-24

### Fixed
- A server that was killed in the middle of a job left the job's folder in `server.work_dir`, with the
  sound and every word heard in it. The next start deletes such folders (`job-*`), and does not start
  when it cannot.

## [0.3.0] - 2026-12-23

### Changed
- Every speaker's turn is now recognized on its own instead of the whole recording in long chunks. The
  recognizer stamped words up to half a second late, so the last words of a turn fell into the pause
  after it or onto the next speaker: over 79 recordings (196,034 words) 4.2 % of all words belonged to no
  turn and 15 % of turns had no words. On ten hand-transcribed home conversations the words that are
  wrong, missing or on the wrong speaker fell from 29.8 % to 20.8 % (README, "How good it is").
- The default recognizer is `parakeet-tdt-0.6b-v3`, whose word times are right to within a few hundredths
  of a second. Pull it once: `nemo-speech pull nvidia/parakeet-tdt-0.6b-v3`.
- Schema version 4. Every segment and word has a speaker. `talk_time_s` is the length of a speaker's
  turns; it was the sum of their words' lengths. A segment without words (a laugh, a sigh) is shown in the
  YAML view with an empty text.
- `--format yaml` renders the document as a flat, per-turn YAML view and is the default for
  `convodump media run`, on stdout and in `--out-dir`. `--format json|text` and `--format both` (JSON and
  YAML from one transcription, needs `--out-dir`) accompany it. `--output json|ndjson` keeps printing the
  compact JSON document.

### Added
- `engine.listener`: a second recognizer asked for every turn over HTTP, with an optional gate program
  that holds a request back while the recognizer serves something live. Its words are the text.
- `confidence` on every turn: the share of its words both recognizers heard; absent with one. The engine's
  own confidence was 1.0 for every word and is gone from the document.
- `gap_s` and `overlap_s` on every turn: how it met the other speaker's last one; and `duration_s`.
- `voice` on every turn and speaker: pitch and level against that speaker's own usual, by Boersma's
  autocorrelation method.
- `engine.turn_gap_s`, `turn_max_s`, `turn_pad_s` and `asr_concurrency`.
- Voice emotion and text sentiment labels per turn and speaker (`engine.affect`, `engine.affect_bin`),
  opt-in: they need a program of their own, and such labels are least reliable where they are most
  wanted, in natural talk at home.
- A repair stage (`engine.repair`, `engine.repair_bin`, `engine.repair_batch`), opt-in, that rewrites
  recognition errors through a language model into `text_repaired`. `text` stays the source of record; a
  turn the model declines has no `text_repaired`, and `transcript.repair` counts the turns it left alone.

### Removed
- `engine.offline_chunk_max_s`, `engine.recognition_mode`, `transcript.confidence`,
  `transcript.unattributed_word_count` and the words' `confidence`.

### Fixed
- A turn whose text opens with an apostrophe made the YAML view unreadable.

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
