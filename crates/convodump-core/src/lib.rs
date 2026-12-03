//! ConvoDump core: the output schema and the pure logic behind it.
//!
//! Pipeline: `ffprobe` -> `ffmpeg` decode -> `nemo-speech` diarize + recognize ->
//! [`segments::build_transcript`] -> optional [`affect`] labels.

pub mod affect;
pub mod chunk;
pub mod config;
pub mod diarize;
pub mod engine;
pub mod error;
pub mod models;
pub mod pipeline;
pub mod probe;
pub mod repair;
pub mod segments;
pub mod timecode;

pub use error::{ConvodumpError, Result};
