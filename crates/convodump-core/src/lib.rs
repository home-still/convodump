//! ConvoDump core: the output schema and the pure logic behind it.
//!
//! Pipeline: `ffprobe` -> `ffmpeg` decode -> `nemo-speech` diarize -> [`runs`], one voice each ->
//! recognized one by one -> an optional second [`listener`] -> [`segments::build_transcript`] ->
//! [`voice`] -> optional [`affect`] labels and [`repair`].

pub mod affect;
pub mod align;
pub mod config;
pub mod diarize;
pub mod engine;
pub mod error;
pub mod listener;
pub mod models;
pub mod pcm;
pub mod pipeline;
pub mod probe;
pub mod recognize;
pub mod repair;
pub mod runs;
pub mod segments;
pub mod timecode;
pub mod voice;

pub use error::{ConvodumpError, Result};
