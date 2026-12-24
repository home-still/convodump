# ConvoDump

One job: take an audio or video file, return one document (YAML or JSON) with the media
metadata, a speaker-diarized transcript, segment and word time codes.

```
media file ──upload──▶ convodump server
                          ├─ ffprobe ─ media metadata
                          ├─ ffmpeg 16 kHz mono ─ nemo-speech diarize ─ who spoke when
                          ├─ nemo-speech transcribe ─ each speaker's turn heard on its own
                          ├─ listener ─ the same turns heard by a second recognizer (opt-in)
                          ├─ voice   ─ pitch and level of each turn against that speaker's usual
                          ├─ affect  ─ per-turn emotion and sentiment (opt-in)
                          └─ repair  ─ per-turn repaired text (opt-in)
                                       ─▶ one JSON or YAML document
```

* ASR: [`nvidia/parakeet-tdt-0.6b-v3`](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)
* Diarization: [`nvidia/Nemotron-3-Diarization`](https://huggingface.co/nvidia/Nemotron-3-Diarization)
* Engine: [NeMo-Speech.cpp](https://github.com/NVIDIA/NeMo-Speech.cpp) 0.3.0 (`nemo-speech`): Metal on macOS, CUDA on Linux, same output on both.

There is exactly one inference path: `convodump server run` does the work, and every machine
(the server's own included) uses `convodump media run <file>`, which uploads to the configured
server. Switching servers is a config change; there is no automatic failover.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/home-still/convodump/main/docs/install.sh | sh
```

Supported: macOS arm64 and Linux x86_64. The binary lands in `~/.local/bin/convodump`.

### The engine (server machines only)

```sh
curl -fsSL https://github.com/NVIDIA/NeMo-Speech.cpp/raw/main/scripts/install.sh | sh -s -- --version 0.3.0
nemo-speech pull nvidia/parakeet-tdt-0.6b-v3
nemo-speech pull nvidia/Nemotron-3-Diarization
```

`ffmpeg` and `ffprobe` must be installed as well.

## Use

```sh
convodump media run talk.m4a                       # the YAML document on stdout (default)
convodump media run talk.m4a --format text         # speaker turns, one per line
convodump media run talk.m4a --output json         # the full document, one compact line
convodump media run a.mp4 b.wav --out-dir out      # out/a.convodump.yaml, out/b.convodump.yaml
convodump media run a.mp4 --out-dir out --format both
                                                   # out/a.convodump.json and .yaml, one transcription
convodump server status                            # health of the configured server
```

`--format` is `yaml` (default), `json`, `text` or `both`; `both` writes the JSON and the YAML
from one transcription and needs `--out-dir`. With `--out-dir` the file takes the format's
suffix (`.convodump.yaml`, `.convodump.json`, `.convodump.txt`). The global `--output json|ndjson`
still wins for machines: it prints the compact JSON document regardless of `--format`.

```
talk.m4a  duration 00:00:07.000  speakers 2  language en
[00:00:00.000 → 00:00:01.400] S1: alpha bravo charlie
[00:00:05.000 → 00:00:05.900] S2: echo foxtrot
```

Exit codes: `0` success, `1` general error, `2` usage or configuration error, `3` server
unreachable, `4` partial success (some files failed).

## Output schema (`schema_version` 4)

```json
{
  "schema_version": 4,
  "convodump_version": "0.3.1",
  "source": { "file_name": "talk.m4a", "size_bytes": 123456, "sha256": "…" },
  "media": {
    "format_name": "mov,mp4,m4a,3gp,3g2,mj2", "format_long_name": "QuickTime / MOV",
    "duration_s": 7.0, "size_bytes": 123456, "bit_rate": 80000,
    "tags": { "title": "Sample" },
    "streams": [ { "index": 0, "codec_type": "audio", "…": "raw ffprobe stream" } ],
    "chapters": [],
    "transcribed_stream_index": 0
  },
  "engine": { "name": "nemo-speech", "version": "…", "asr_model": "…", "diarization_model": "…",
              "diarization_preset": "v3-offline", "listener_model": "…",
              "language_requested": "auto",
              "affect": { "emotion_model": "…", "sentiment_model": "…" } },
  "transcript": {
    "text": "alpha bravo charlie echo foxtrot",
    "languages": ["en"], "duration_s": 7.0,
    "speakers": [ { "id": "S1", "word_count": 3, "segment_count": 1, "talk_time_s": 1.4, "first_start_s": 0.0,
                    "voice": { "pitch_hz": 118.4, "voiced_s": 61.2 },
                    "emotion": { "top": "neutral", "scores": { "neutral": 0.8, "…": 0.0 } } } ],
    "segments": [ { "index": 1, "speaker": "S2", "start_s": 1.2, "end_s": 2.4, "start_tc": "00:00:01.200", "end_tc": "00:00:02.400",
                    "duration_s": 1.2, "gap_s": -0.2, "overlap_s": 0.2, "confidence": 1.0,
                    "text": "echo foxtrot", "text_repaired": "echo foxtrot",
                    "voice": { "pitch_st": 1.8, "range_st": 5.2, "level_db": 3.0 },
                    "first_word": 3, "last_word": 4 } ],
    "words": [ { "index": 0, "text": "alpha", "start_s": 0.0, "end_s": 0.4, "speaker": "S1", "agreed": true } ],
    "repair": { "model": "…", "unchanged": 0 }
  },
  "timing": { "probe_ms": 40, "decode_ms": 300, "diarize_ms": 2400, "engine_ms": 2100, "listen_ms": 900, "voice_ms": 60, "total_ms": 5900 }
}
```

* Speaker ids (`S1`, `S2`, …) are anonymous labels; the tool never names anyone.
* A segment is one speaker's turn: the diarizer's turns of one voice, joined across pauses of up to
  `engine.turn_gap_s` when nobody else has taken the floor meanwhile, and cut at a quiet moment when longer
  than `engine.turn_max_s`. Each segment is recognized on its own, so no word falls between two turns.
  Where two people speak at once both segments hold that sound, and a loud speaker's words can stand in the
  other's segment too; `overlap_s` marks such segments.
* A segment with an empty `text` is a voice without a word: a laugh, a sigh, a murmur.
* `gap_s` is the silence between the other speaker's last words and this turn; a negative gap is an
  overlap. It is absent when the same speaker goes on. `overlap_s` is how long anybody else speaks
  during the turn.
* `voice` compares a turn with that speaker's own usual voice in the same recording: `pitch_st` in
  semitones above or below their median pitch, `range_st` the spread of the pitch in the turn,
  `level_db` louder or quieter than their median. It is measured where one person speaks alone. A turn with
  less than 0.3 s of voiced sound of its own has none, and so has every turn of a speaker with less than
  10 s in all, or whose pitch wanders too far to be one voice (a quarter of it over half an octave from the
  median: somebody far from the microphone, mostly). It says how something was said, never what was felt.
* `talk_time_s` is the length of a speaker's turns.
* `emotion` and `sentiment` are there only with `engine.affect`. Take them as hints: such models learn from
  acted and podcast speech, and a strong one that treats men and women alike still misreads some speakers
  throughout ([doi:10.1109/TPAMI.2023.3263585](https://doi.org/10.1109/TPAMI.2023.3263585)).
* A transcript with text but no word timings is an error, not a degraded result.
* `text` is what was heard and is the source of record. `text_repaired` is the same words with ASR
  errors repaired by `engine.repair_bin` (opt-in, `engine.repair: true`); it is absent when that stage
  did not run or declined the turn. `transcript.repair` names the model and counts the turns it
  returned unchanged.

### How sure a word is

The engine's own word confidences are 1.0 for every word, so they are not in the document. With a
second listener (`engine.listener`), each turn is heard twice by recognizers that know nothing of each
other: the listener's words are the text, the engine's give the times, and a word both heard has
`agreed: true`. A turn's `confidence` is the share of its words both heard. On three home
conversations of the Santa Barbara Corpus (8,177 words, checked against the corpus's hand transcripts) a
word both heard was right 94 times in 100, a word only the listener heard 44 times.

### How good it is

Ten home conversations between two people from the
[Santa Barbara Corpus of Spoken American English](https://www.linguistics.ucsb.edu/research/santa-barbara-corpus)
(four hours, one table microphone, couples, sisters and friends who interrupt and talk over each other),
scored against the hand transcripts. cpWER counts a word as right only when it is also on the right speaker.

| Talk | cpWER 0.2.0 | cpWER 0.3.0 |
| --- | --- | --- |
| SBC005 | 0.233 | 0.181 |
| SBC006 | 0.279 | 0.212 |
| SBC007 | 0.261 | 0.158 |
| SBC017 | 0.263 | 0.191 |
| SBC024 | 0.367 | 0.254 |
| SBC034 | 0.496 | 0.357 |
| SBC043 | 0.344 | 0.242 |
| SBC044 | 0.176 | 0.106 |
| SBC045 | 0.317 | 0.195 |
| SBC047 | 0.248 | 0.188 |
| **mean** | **0.298** | **0.208** |

A strong listener takes the hardest two further (SBC034 to 0.320 and SBC005 to 0.140) and leaves the easy
ones as they are. The pitch in `voice` was checked against Praat's method frame by frame on SBC005: 97 % of
the frames both call voiced are within one semitone, and fewer than 1 % are an octave off.

## Configuration

`~/.home-still/convodump/config.yaml` (or `$HOME_STILL_CONFIG_DIR/convodump/config.yaml`), then
`HOME_STILL_CONVODUMP_<SECTION>__<KEY>` environment variables, then CLI flags. Every key and its
default is in [`config/default.yaml`](config/default.yaml). Unknown keys are an error.

```yaml
client:
  server_url: http://127.0.0.1:7450
  token: "<token>"
server:
  bind: 127.0.0.1:7450
  token: "<token>"
engine:
  affect: false         # opt-in: per-turn emotion and sentiment labels, needs engine.affect_bin
  repair: false         # opt-in: needs a reachable model endpoint
  listener:             # opt-in: a second recognizer, for better words and a real confidence
    url: http://127.0.0.1:7491/v1/audio/transcriptions
    model: <its model>
```

The server refuses to start without `server.token`; clients refuse to upload without
`client.token`.

### GPU schedulers

`engine.wrapper` is an argv prefix placed before the `nemo-speech` command. A host that
schedules its GPU through a lease command sets it to that command, so every job runs
under the lease:

```yaml
engine:
  wrapper: ["<scheduler>", "run", "--"]
```

### A second listener

`engine.listener.url` takes one WAV per turn as
`{"model": …, "input_audio": {"data": <base64>, "format": "wav"}}` and answers `{"text": …}`, the shape
of OpenRouter's transcription endpoint. A listener that fails fails the job; the engine's words are
never put in its place. `engine.listener.gate` is a program run before every request that returns when
the listener is free, for a recognizer that also serves something live.

## HTTP API

| Method | Path | Notes |
| --- | --- | --- |
| `GET` | `/v1/health` | No auth. `{status, convodump_version, engine{…}, busy}` |
| `POST` | `/v1/media` | `Authorization: Bearer <server.token>`; multipart `file` (required), `language` (optional). Returns the document. |

Errors: `{"error": {"code", "message", "cause", "fix"}}` with `400 missing_file`,
`401 unauthorized`, `413 too_large`, `422 no_audio_stream` / `unreadable_media`,
`502 engine_failed` / `listener_failed`, `500 internal`. One job runs at a time; later requests queue.

## Run the server as a service

* macOS: render `deploy/com.home-still.convodump.plist` (replace `@HOME@`), put it in
  `~/Library/LaunchAgents/`, then `launchctl bootstrap gui/$(id -u) <plist>`.
* Linux: copy `deploy/convodump.service` to `~/.config/systemd/user/`, then
  `systemctl --user enable --now convodump`.

## Privacy

* The server keeps nothing: each job lives in a temp directory that is deleted when the job
  ends, on success or failure. Logs hold the job id, size, timings and outcome only, never a
  file name or any transcript text.
* The repo is guarded by [`scripts/privacy-scan.sh`](scripts/privacy-scan.sh), run by the
  `pre-commit` and `pre-push` hooks (`git config core.hooksPath .githooks`) and by CI. It
  rejects media files, private IP addresses, home-directory paths, email addresses (other than
  GitHub no-reply), large files, secrets (gitleaks) and anything on a local denylist kept
  outside the repo at `~/.config/convodump/privacy-denylist.txt` (one case-insensitive string
  per line).

## Licenses

ConvoDump is MIT-licensed. The models have licenses of their own; see the model cards linked above.
