//! Actual child and named-pipe cleanup when the prepared synthetic source fails Start.
use super::*;

pub(super) const START_FAILURE_EVIDENCE_ENV: &str = "FLASH_SHOT_S2C_START_FAILURE_ROOT";

#[test]
fn s2c_real_native_start_failure_and_retry_when_requested() {
    let Some(root) = std::env::var_os(START_FAILURE_EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    fs::create_dir(&root).unwrap();
    let caps = discover().unwrap();
    let output = root.join("retry.mp4");
    let sentinel = root.join("unrelated.txt");
    fs::write(&sentinel, b"preserve unrelated file").unwrap();

    // The production session requests Start only after actual pipe preparation
    // and successful tracked FFmpeg spawn. Inject the error in PreparedSource
    // Start, not in the command builder or an audio-pipeline mock.
    let start = Instant::now();
    let mut failed = launch_native_worker(
        caps.clone(),
        fixture_request(output.clone()),
        AudioPipeline::spawn_synthetic_media_fixture_with_start_failure,
        |caps, request, input| fixture_command(caps, request, input, false),
    )
    .unwrap();
    let receipt = failed.wait_for_completion(Duration::from_secs(25)).unwrap();
    let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap();
    let RecordingCompletion::Abandoned {
        message,
        staging,
        staging_removed,
        resources_released,
    } = receipt
    else {
        panic!("failed source Start was published: {receipt:?}");
    };
    assert!(
        message.contains("synthetic injected PCM start failure"),
        "{message}"
    );
    assert!(staging_removed && resources_released);
    assert!(!staging.exists() && !output.exists());
    assert!(failed.worker.lock().unwrap().is_none());
    assert!(failed.native_audio_evidence().unwrap().is_none());
    let rx = failed.events();
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(
        events,
        [RecordingEvent::Failed {
            message: message.clone()
        }]
    );
    assert_eq!(fs::read(&sentinel).unwrap(), b"preserve unrelated file");

    // An existing destination must remain byte-identical when the prepared
    // source fails Start. The failure owns only its staging path.
    let existing = root.join("existing.mp4");
    let existing_bytes = b"pre-existing destination bytes";
    fs::write(&existing, existing_bytes).unwrap();
    let mut existing_failed = launch_native_worker(
        caps.clone(),
        fixture_request(existing.clone()),
        AudioPipeline::spawn_synthetic_media_fixture_with_start_failure,
        |caps, request, input| fixture_command(caps, request, input, false),
    )
    .unwrap();
    let existing_receipt = existing_failed
        .wait_for_completion(Duration::from_secs(25))
        .unwrap();
    let RecordingCompletion::Abandoned {
        message: existing_message,
        staging: existing_staging,
        staging_removed: existing_staging_removed,
        resources_released: existing_resources_released,
    } = existing_receipt
    else {
        panic!(
            "failed source Start was published over an existing destination: {existing_receipt:?}"
        );
    };
    assert!(
        existing_message.contains("synthetic injected PCM start failure"),
        "{existing_message}"
    );
    assert!(existing_staging_removed && existing_resources_released);
    assert!(!existing_staging.exists());
    assert_eq!(fs::read(&existing).unwrap(), existing_bytes);
    assert!(existing_failed.worker.lock().unwrap().is_none());
    assert!(existing_failed.native_audio_evidence().unwrap().is_none());
    let rx = existing_failed.events();
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(
        events,
        [RecordingEvent::Failed {
            message: existing_message.clone()
        }]
    );

    // Actual healthy pipeline and child must be reusable after the failed Start.
    let mut retry = launch_native_worker(
        caps.clone(),
        fixture_request(output.clone()),
        AudioPipeline::spawn_synthetic_media_fixture,
        |caps, request, input| fixture_command(caps, request, input, false),
    )
    .unwrap();
    let before = wait_for_video(&mut retry).unwrap();
    assert!(!before.finished && before.frame.is_some_and(|n| n >= 15));
    assert_eq!(
        retry.stop_and_wait(Duration::from_secs(25)).unwrap(),
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert!(retry.worker.lock().unwrap().is_none());
    let evidence = retry.native_audio_evidence().unwrap().unwrap();
    assert!(phase_order_is_valid(evidence.phase_timing));
    assert!(evidence.final_progress.finished);
    assert!((1..=1200).contains(&evidence.pcm_packets));
    assert_eq!(evidence.pcm_frames, 480 * evidence.pcm_packets);
    assert_eq!(evidence.pcm_bytes, 2 * evidence.pcm_frames);
    let rx = retry.events();
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, RecordingEvent::Finished { output: p } if p == &output))
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, RecordingEvent::Failed { .. }))
    );
    let (metadata, timing) = probe_audio_media_with_timing(caps.executable(), &output).unwrap();
    assert_eq!((metadata.video.width, metadata.video.height), (160, 120));
    assert_eq!(metadata.video.codec_name, "h264");
    assert_eq!((metadata.sample_rate, metadata.channels), (48000, 1));
    let audio_seconds = timing.audio.duration_seconds();
    let video_seconds = timing.video.duration_seconds();
    let aac_frame_seconds = 1024.0 / 48000.0;
    assert!(
        (evidence.pcm_frames as f64 / 48000.0 - audio_seconds).abs() <= aac_frame_seconds + 1e-9
    );
    assert!((video_seconds - audio_seconds).abs() <= 1.0 / 15.0 + aac_frame_seconds + 1e-9);
    decode_audio_video(caps.executable(), &output).unwrap();
    assert_eq!(fs::read(&sentinel).unwrap(), b"preserve unrelated file");
    let mut names: Vec<_> = root
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            OsString::from("existing.mp4"),
            OsString::from("retry.mp4"),
            OsString::from("unrelated.txt"),
        ]
    );

    let report = serde_json::json!({
        "schema_version": 1,
        "source": "synthetic_pcm_start_failure_after_actual_tracked_ffmpeg_spawn",
        "physical_capture_performed": false,
        "failure_message": message,
        "failure_elapsed_ms": elapsed_ms,
        "failure_staging_removed": staging_removed,
        "failure_resources_released": resources_released,
        "failure_worker_joined": true,
        "failure_output_absent": true,
        "failure_only_failed_event": true,
        "failure_native_evidence_absent": true,
        "existing_destination_preserved": true,
        "existing_destination_bytes": existing_bytes.len(),
        "existing_failure_message": existing_message,
        "retry_same_destination": true,
        "retry_worker_joined": true,
        "retry_finished_event_confirmed": true,
        "retry_full_decode": true,
        "retry_pcm_packets": evidence.pcm_packets,
        "retry_pcm_frames": evidence.pcm_frames,
        "retry_pcm_bytes": evidence.pcm_bytes,
        "retry_audio_duration_seconds": audio_seconds,
        "retry_video_duration_seconds": video_seconds,
        "retry_encoded_stream_timing": timing,
        "retry_media_bytes": fs::metadata(&output).unwrap().len(),
        "staging_absent": true,
        "unrelated_file_unchanged": true,
    });
    fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!(
        "S2C_NATIVE_START_FAILURE_RETRY_PASS synthetic=true failed_after_spawn=true cleanup=true retry=true physical_capture=false"
    );
}
