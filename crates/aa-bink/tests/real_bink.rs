//! Real-media integration tests (automatically skipped if local game media is absent).

use aa_bink::{AudioCodec, BinkStream, BinkVersion};
use std::path::PathBuf;

fn original_video_dir() -> Option<PathBuf> {
    let check = |base: PathBuf| -> Option<PathBuf> {
        let nested = base.join("reconstruction/assets/original/Video/Video");
        if nested.is_dir() {
            return Some(nested);
        }
        let flat = base.join("reconstruction/assets/original/Video");
        flat.is_dir().then_some(flat)
    };
    if let Some(root) = std::env::var_os("AA_GAME_ROOT")
        && let Some(p) = check(PathBuf::from(root))
    {
        return Some(p);
    }
    check(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

#[test]
fn decodes_real_campaign_and_intro_bink_video_and_audio() {
    let Some(video_dir) = original_video_dir() else {
        eprintln!("skipping real_bink test: no local extracted Video directory");
        return;
    };

    // Campaign cutscenes exceed the old 8 MB / 600-frame cap; Atari.bik exceeds 512x384!
    let cases = [
        ("Campaign/AlliesIntro.bik", 512, 384, true),
        ("Campaign/AlliesBerlin.bik", 512, 384, true),
        ("Campaign/AxisIntro.bik", 512, 384, true),
        ("Intro/Atari.bik", 640, 512, true),
        ("MainMenu/USAIntroMovie.bik", 512, 384, true),
    ];

    for (rel, exp_w, exp_h, expect_audio) in cases {
        let path = video_dir.join(rel);
        if !path.is_file() {
            eprintln!("skipping missing {rel}");
            continue;
        }
        let mut stream = BinkStream::open(&path).unwrap_or_else(|e| panic!("{rel}: {e}"));
        let hdr = stream.header().clone();
        assert_eq!(hdr.version, BinkVersion::Biki, "{rel}");
        assert_eq!((hdr.width, hdr.height), (exp_w, exp_h), "{rel}");
        assert!(hdr.frame_count > 10, "{rel}: expected multi-frame video");

        // Decode multiple frames (including past frame 60) with zero buffering of all frames.
        let mut rgba = Vec::new();
        let (w0, h0) = stream.decode_frame_at(0, &mut rgba).unwrap();
        assert_eq!((w0, h0), (exp_w, exp_h));
        let frame0 = rgba.clone();

        let sample_idx = (hdr.frame_count as usize / 4).clamp(15, 200);
        let (ws, hs) = stream.decode_frame_at(sample_idx, &mut rgba).unwrap();
        assert_eq!((ws, hs), (exp_w, exp_h));
        assert!(
            rgba.chunks_exact(4).any(|p| p[0] > 16 || p[1] > 16 || p[2] > 16),
            "{rel}: sampled frame {sample_idx} is unexpectedly black"
        );
        assert_ne!(rgba, frame0, "{rel}: frame {sample_idx} did not change from frame 0");

        // Seek back to 0 (looping) and confirm deterministic decode.
        stream.decode_frame_at(0, &mut rgba).unwrap();
        assert_eq!(rgba, frame0, "{rel}: looping back to frame 0 mismatched");

        if expect_audio {
            assert!(!hdr.tracks.is_empty(), "{rel}: expected audio track");
            assert_eq!(hdr.tracks[0].codec, AudioCodec::Dct, "{rel}");
            let audio = stream.decode_audio_track_f32(0).unwrap_or_else(|e| panic!("{rel} audio: {e}"));
            assert!(audio.samples.len() > 10_000, "{rel}: too few audio samples");
            assert!(
                audio.rms() > 1e-4,
                "{rel}: decoded audio appears silent (rms={})",
                audio.rms()
            );
            assert!(
                audio.samples.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)),
                "{rel}: audio contains non-finite or out-of-range sample"
            );
            // Sanity check audio duration vs video duration.
            let vd = stream.duration_secs();
            let ad = audio.duration_secs();
            assert!(
                (ad - vd).abs() < 2.0,
                "{rel}: audio duration ({ad:.2}s) diverged from video duration ({vd:.2}s)"
            );
        }
    }
}

#[test]
fn streaming_av_decodes_campaign_frames_past_600_without_full_buffering() {
    let Some(video_dir) = original_video_dir() else {
        return;
    };
    let path = video_dir.join("Campaign/AlliesDDay.bik");
    if !path.is_file() {
        return;
    }
    let mut stream = BinkStream::open(&path).unwrap();
    assert!(stream.frame_count() > 600);
    let mut rgba = Vec::new();
    let mut audio = Vec::new();
    let mut decoded = 0usize;
    while decoded < 650 {
        let Some((w, h)) = stream.decode_next_av(&mut rgba, &mut audio).unwrap() else {
            break;
        };
        assert_eq!((w, h), (512, 384));
        decoded += 1;
    }
    assert_eq!(decoded, 650);
    assert!(rgba.chunks_exact(4).any(|p| p[0] > 16 || p[1] > 16 || p[2] > 16));
    assert!(audio.len() > 100_000);
}
