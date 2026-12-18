//! Actual tracked FFmpeg early exit after native pipe preparation.
use super::*;

pub(super) const EVIDENCE_ENV: &str = "FLASH_SHOT_S2C_FFMPEG_EARLY_EXIT_ROOT";

#[test]
fn s2c_real_native_ffmpeg_early_exit_and_retry_when_requested() {
    let Some(root) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    fs::create_dir(&root).unwrap();
    let caps = discover().unwrap();
    let old = b"pre-existing destination bytes";
    let sentinel = root.join("unrelated.txt");
    fs::write(&sentinel, b"preserve unrelated file").unwrap();
    let mut cases = Vec::new();
    for (name, nonzero, existing) in [
        ("zero-absent", false, false),
        ("zero-existing", false, true),
        ("nonzero-absent", true, false),
        ("nonzero-existing", true, true),
    ] {
        let output = root.join(format!("{name}.mp4"));
        if existing {
            fs::write(&output, old).unwrap();
        }
        let start = Instant::now();
        let mut control = launch_native_worker(
            caps.clone(),
            fixture_request(output.clone()),
            AudioPipeline::spawn_synthetic_media_fixture,
            move |caps, request, input| {
                let mut command = fixture_command(caps, request, input, nonzero)?;
                if !nonzero {
                    // Same tracked executable; exits successfully without
                    // producing video or connecting the prepared audio pipe.
                    command.arguments = vec![OsString::from("-version")];
                }
                Ok(command)
            },
        )
        .unwrap();
        let receipt = control
            .wait_for_completion(Duration::from_secs(25))
            .unwrap();
        let RecordingCompletion::Abandoned {
            message,
            staging,
            staging_removed,
            resources_released,
        } = receipt
        else {
            panic!("{name}: early FFmpeg exit published: {receipt:?}");
        };
        let expected = if nonzero {
            "FFmpeg exited with"
        } else {
            "FFmpeg exited before confirmed audio drain"
        };
        assert!(message.contains(expected), "{name}: {message}");
        assert!(staging_removed && resources_released && !staging.exists());
        assert!(control.worker.lock().unwrap().is_none());
        assert!(control.native_audio_evidence().unwrap().is_none());
        let events = control.events();
        let events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event,
            RecordingEvent::Failed { message: m } if m == &message))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, RecordingEvent::Failed { .. }))
                .count(),
            1
        );
        assert!(!events.iter().any(|event| matches!(
            event,
            RecordingEvent::Finished { .. }
                | RecordingEvent::Progress(RecordingProgress {
                    frame: Some(1..),
                    ..
                })
        )));
        if existing {
            assert_eq!(fs::read(&output).unwrap(), old);
        } else {
            assert!(!output.exists());
        }
        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap();
        // Retry only absent destinations: existing files must never be overwritten.
        let retry_media_bytes = if existing {
            None
        } else {
            let mut retry = launch_native_worker(
                caps.clone(),
                fixture_request(output.clone()),
                AudioPipeline::spawn_synthetic_media_fixture,
                |caps, request, input| fixture_command(caps, request, input, false),
            )
            .unwrap();
            wait_for_video(&mut retry).unwrap();
            assert_eq!(
                retry.stop_and_wait(Duration::from_secs(25)).unwrap(),
                RecordingCompletion::Published {
                    output: output.clone()
                }
            );
            assert!(retry.worker.lock().unwrap().is_none());
            assert!(retry.native_audio_evidence().unwrap().is_some());
            let events = retry.events();
            let events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event,
                RecordingEvent::Finished { output: p } if p == &output))
                    .count(),
                1
            );
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, RecordingEvent::Failed { .. }))
            );
            let (metadata, timing) =
                probe_audio_media_with_timing(caps.executable(), &output).unwrap();
            assert_eq!((metadata.video.width, metadata.video.height), (160, 120));
            assert_eq!(metadata.video.codec_name, "h264");
            assert_eq!((metadata.sample_rate, metadata.channels), (48000, 1));
            assert!(timing.video.duration_seconds() > 0.0 && timing.audio.duration_seconds() > 0.0);
            decode_audio_video(caps.executable(), &output).unwrap();
            Some(fs::metadata(&output).unwrap().len())
        };
        cases.push(serde_json::json!({
            "name": name, "nonzero_exit": nonzero, "existing_destination": existing,
            "message": message, "elapsed_ms": elapsed_ms, "cleanup_confirmed": true,
            "destination_preserved": true, "single_failure": true,
            "retry_media_bytes": retry_media_bytes,
        }));
    }
    assert_eq!(fs::read(&sentinel).unwrap(), b"preserve unrelated file");
    let mut names: Vec<_> = root
        .read_dir()
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "nonzero-absent.mp4",
            "nonzero-existing.mp4",
            "unrelated.txt",
            "zero-absent.mp4",
            "zero-existing.mp4"
        ]
        .map(OsString::from)
    );
    fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema_version": 1, "physical_capture_performed": false,
            "cases": cases, "staging_absent": true,
        }))
        .unwrap(),
    )
    .unwrap();
    println!(
        "S2C_NATIVE_FFMPEG_EARLY_EXIT_RETRY_PASS synthetic=true cases=4 physical_capture=false"
    );
}
