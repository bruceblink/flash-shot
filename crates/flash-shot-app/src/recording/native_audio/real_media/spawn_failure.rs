//! Actual FFmpeg process-creation failure after native pipe preparation.
use super::*;

pub(super) const SPAWN_FAILURE_EVIDENCE_ENV: &str = "FLASH_SHOT_S2C_FFMPEG_SPAWN_FAILURE_ROOT";

#[test]
fn s2c_real_native_ffmpeg_spawn_failure_and_retry_when_requested() {
    let Some(root) = std::env::var_os(SPAWN_FAILURE_EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    fs::create_dir(&root).unwrap();
    let caps = discover().unwrap();
    let output = root.join("retry.mp4");
    let sentinel = root.join("unrelated.txt");
    fs::write(&sentinel, b"preserve unrelated file").unwrap();

    let missing = root.join("missing-ffmpeg.exe");
    assert!(!missing.exists());
    let command_built = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let command_built_for_spawn = std::sync::Arc::clone(&command_built);
    let missing_for_first = missing.clone();
    let start = Instant::now();
    let mut failed = launch_native_worker(
        caps.clone(),
        fixture_request(output.clone()),
        AudioPipeline::spawn_synthetic_media_fixture,
        move |caps, request, input| {
            // The input is produced only after the production audio pipe has
            // been prepared. Keep the real command builder and replace only
            // the executable so child creation fails before any child exists.
            command_built_for_spawn.store(true, std::sync::atomic::Ordering::SeqCst);
            let mut command = fixture_command(caps, request, input, false)?;
            command.executable = missing_for_first.clone();
            Ok(command)
        },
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
        panic!("missing FFmpeg executable was published: {receipt:?}");
    };
    assert!(command_built.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!message.is_empty());
    assert!(staging_removed && resources_released);
    assert!(!staging.exists());
    assert_eq!(fs::read(&output).unwrap(), existing_bytes);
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

    let existing = root.join("existing.mp4");
    let existing_bytes = b"pre-existing destination bytes";
    fs::write(&existing, existing_bytes).unwrap();
    let missing_for_existing = missing.clone();
    let mut existing_failed = launch_native_worker(
        caps.clone(),
        fixture_request(existing.clone()),
        AudioPipeline::spawn_synthetic_media_fixture,
        move |caps, request, input| {
            let mut command = fixture_command(caps, request, input, false)?;
            command.executable = missing_for_existing.clone();
            Ok(command)
        },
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
            "missing FFmpeg executable was published over an existing destination: {existing_receipt:?}"
        );
    };
    assert!(!existing_message.is_empty());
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
    assert!(retry.native_audio_evidence().unwrap().is_some());
    let (metadata, timing) = probe_audio_media_with_timing(caps.executable(), &output).unwrap();
    assert_eq!((metadata.video.width, metadata.video.height), (160, 120));
    assert_eq!(metadata.video.codec_name, "h264");
    assert_eq!((metadata.sample_rate, metadata.channels), (48000, 1));
    assert!(timing.video.duration_seconds() > 0.0);
    assert!(timing.audio.duration_seconds() > 0.0);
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
            OsString::from("report.json"),
            OsString::from("retry.mp4"),
            OsString::from("unrelated.txt"),
        ]
    );

    let report = serde_json::json!({
        "schema_version": 1,
        "source": "synthetic_pcm_ffmpeg_spawn_failure_after_pipe_prepare",
        "physical_capture_performed": false,
        "pipe_prepared_before_spawn_attempt": command_built.load(std::sync::atomic::Ordering::SeqCst),
        "child_created": false,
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
        "staging_absent": true,
        "unrelated_file_unchanged": true,
        "retry_media_bytes": fs::metadata(&output).unwrap().len(),
        "retry_audio_duration_seconds": timing.audio.duration_seconds(),
        "retry_video_duration_seconds": timing.video.duration_seconds(),
    });
    fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!(
        "S2C_NATIVE_FFMPEG_SPAWN_FAILURE_RETRY_PASS synthetic=true pipe_prepared=true child_created=false cleanup=true retry=true physical_capture=false"
    );
}
