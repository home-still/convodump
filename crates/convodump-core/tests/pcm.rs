use convodump_core::error::ConvodumpError;
use convodump_core::pcm::{wav_bytes, write_wav, Pcm, SAMPLE_RATE_HZ};
use convodump_core::runs::{cut_long, Run};

fn at(seconds: f64) -> usize {
    (seconds * f64::from(SAMPLE_RATE_HZ)) as usize
}

fn written(samples: &[i16]) -> (tempfile::TempDir, Pcm) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.wav");
    write_wav(&path, samples).unwrap();
    let pcm = Pcm::open(&path).unwrap();
    (dir, pcm)
}

#[test]
fn a_stretch_is_read_back_and_cut_to_what_there_is() {
    let samples: Vec<i16> = (0..at(2.0)).map(|i| (i % 1000) as i16).collect();
    let (_dir, mut pcm) = written(&samples);
    assert_eq!(pcm.seconds(), 2.0);
    assert_eq!(
        pcm.stretch(0.5, 1.0).unwrap(),
        samples[at(0.5)..at(1.0)].to_vec()
    );
    assert_eq!(pcm.stretch(-1.0, 0.1).unwrap(), samples[..at(0.1)].to_vec());
    assert_eq!(pcm.stretch(1.9, 9.0).unwrap().len(), at(0.1));
    assert!(pcm.stretch(3.0, 4.0).unwrap().is_empty());
    assert!(pcm.stretch(1.0, 1.0).unwrap().is_empty());
}

/// ffmpeg writes a LIST chunk between the format and the samples.
#[test]
fn chunks_before_the_samples_are_skipped() {
    let plain = wav_bytes(&[1, 2, 3]);
    let mut listed = plain[..36].to_vec();
    listed.extend_from_slice(b"LIST\x03\x00\x00\x00abc\x00");
    listed.extend_from_slice(&plain[36..]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.wav");
    std::fs::write(&path, listed).unwrap();
    let mut pcm = Pcm::open(&path).unwrap();
    assert_eq!(pcm.stretch(0.0, 1.0).unwrap(), vec![1, 2, 3]);
}

#[test]
fn what_is_not_a_wav_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        ("empty", &b""[..]),
        ("text", &b"not a recording at all"[..]),
        ("no samples", &wav_bytes(&[])[..36]),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        assert!(
            matches!(Pcm::open(&path), Err(ConvodumpError::Decode { .. })),
            "{name}"
        );
    }
}

#[test]
fn a_long_run_is_cut_where_it_is_quiet() {
    // 60 s of speech with a silence at 24.0 to 24.5 s and one at 49 to 49.5 s.
    let quiet = |t: f64| (24.0..24.5).contains(&t) || (49.0..49.5).contains(&t);
    let samples: Vec<i16> = (0..at(60.0))
        .map(|i| {
            if quiet(i as f64 / f64::from(SAMPLE_RATE_HZ)) {
                0
            } else if i % 2 == 0 {
                9000
            } else {
                -9000
            }
        })
        .collect();
    let (_dir, mut pcm) = written(&samples);
    let whole = Run {
        start_s: 0.0,
        end_s: 60.0,
        speaker: "a".into(),
    };
    let pieces = cut_long(vec![whole], 28.0, &mut pcm).unwrap();
    assert_eq!(pieces.len(), 3);
    assert!(
        quiet(pieces[0].end_s) && quiet(pieces[1].end_s),
        "{pieces:?}"
    );
    assert!(pieces.windows(2).all(|p| p[0].end_s == p[1].start_s));
    assert!(pieces.iter().all(|p| p.end_s - p.start_s <= 28.0));
    assert_eq!((pieces[0].start_s, pieces[2].end_s), (0.0, 60.0));
}

#[test]
fn the_pieces_of_a_long_run_stand_among_the_others_in_time() {
    let (_dir, mut pcm) = written(&vec![0; at(60.0)]);
    let run = |start_s: f64, end_s: f64, speaker: &str| Run {
        start_s,
        end_s,
        speaker: speaker.into(),
    };
    let pieces = cut_long(
        vec![run(0.0, 60.0, "a"), run(2.0, 3.0, "b")],
        28.0,
        &mut pcm,
    )
    .unwrap();
    assert!(
        pieces.windows(2).all(|p| p[0].start_s <= p[1].start_s),
        "{pieces:?}"
    );
    assert_eq!(pieces[1], run(2.0, 3.0, "b"));
}

#[test]
fn a_run_within_the_limit_is_left_alone() {
    let (_dir, mut pcm) = written(&vec![0; at(1.0)]);
    let short = Run {
        start_s: 0.0,
        end_s: 1.0,
        speaker: "a".into(),
    };
    assert_eq!(
        cut_long(vec![short.clone()], 28.0, &mut pcm).unwrap(),
        vec![short]
    );
}
