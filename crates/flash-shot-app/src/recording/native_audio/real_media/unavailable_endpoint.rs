//! Opt-in actual Core Audio lookup rejection and healthy synthetic retry.
use super::*;
use flash_shot_infra_windows::audio_endpoint::discover_render_endpoints;

pub(super) const UNAVAILABLE_EVIDENCE_ENV: &str = "FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_ROOT";
const EXISTING: &[u8] = b"preserve existing destination";

fn reject_unavailable_endpoint(
    caps: &FfmpegCapabilities,
    endpoint: &str,
    output: &Path,
    existing: bool,
) -> serde_json::Value {
    let mut request = fixture_request(output.to_owned());
    request.audio = Some(AudioSource::SystemAudio {
        device: endpoint.to_owned(),
    });
    let start = Instant::now();
    // Use the public, explicitly authorized production API. No synthetic
    // preparation error, mock COM object, or fallback endpoint is provided.
    let mut control = start_native_loopback_recording(caps.clone(), request, true).unwrap();
    let result = control
        .wait_for_completion(Duration::from_secs(25))
        .unwrap();
    let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap();
    let RecordingCompletion::Abandoned {
        message,
        staging,
        staging_removed,
        resources_released,
    } = result
    else {
        panic!("unavailable endpoint was published: {result:?}");
    };
    // A COM initialization or unrelated child failure is not a passing lookup
    // rejection. The terminal capture error must retain actual GetDevice context.
    assert!(
        message.contains("WASAPI GetDevice failed (HRESULT 0x"),
        "{message}"
    );
    assert!(staging_removed && resources_released);
    assert_eq!(staging.parent(), output.parent());
    assert!(!staging.exists());
    assert!(control.worker.lock().unwrap().is_none());
    assert!(control.native_audio_evidence().unwrap().is_none());
    let rx = control.events();
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    // No Started/Progress/Finished (or duplicate Failed) may escape.
    assert_eq!(
        events,
        [RecordingEvent::Failed {
            message: message.clone()
        }]
    );
    if existing {
        assert_eq!(fs::read(output).unwrap(), EXISTING);
    } else {
        assert!(!output.exists());
    }
    serde_json::json!({
        "existing_destination": existing,
        "destination_preserved": true,
        "staging_removed": staging_removed,
        "resources_released": resources_released,
        "worker_joined": true,
        "only_failed_event": true,
        "native_evidence_absent": true,
        "failure_message": message,
        "elapsed_ms": elapsed_ms,
    })
}

#[test]
fn s2c_real_unavailable_endpoint_and_retry_when_requested() {
    let Some(root) = std::env::var_os(UNAVAILABLE_EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    fs::create_dir(&root).unwrap();
    let caps = discover().unwrap();

    // Fresh GUID in the render endpoint-ID shape. Verify against the actual
    // read-only inventory before deliberately asking Core Audio to resolve it.
    // No real device identity is selected or recorded in the report.
    let endpoint = format!("{{0.0.0.00000000}}.{{{}}}", uuid::Uuid::now_v7());
    let inventory = discover_render_endpoints().unwrap();
    assert!(
        inventory
            .active_ids()
            .iter()
            .all(|id| !id.eq_ignore_ascii_case(&endpoint))
    );
    assert!(
        inventory
            .default_multimedia_id()
            .is_none_or(|id| !id.eq_ignore_ascii_case(&endpoint))
    );

    let output = root.join("retry.mp4");
    let existing = root.join("existing.mp4");
    fs::write(&existing, EXISTING).unwrap();
    let absent_case = reject_unavailable_endpoint(&caps, &endpoint, &output, false);
    let occupied_case = reject_unavailable_endpoint(&caps, &endpoint, &existing, true);

    // A healthy synthetic input can record to the failed request's original
    // absent destination. This is not recovery of a physical endpoint.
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
    assert_eq!(fs::read(&existing).unwrap(), EXISTING);
    let mut names: Vec<_> = root
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [OsString::from("existing.mp4"), OsString::from("retry.mp4")]
    );

    let report = serde_json::json!({
        "schema_version": 1,
        "source": "actual_core_audio_get_device_rejection_and_synthetic_retry",
        "physical_capture_performed": false,
        "endpoint_absent_from_active_inventory": true,
        "active_render_endpoint_count": inventory.active_ids().len(),
        "default_multimedia_present": inventory.default_multimedia_id().is_some(),
        "absent_destination": absent_case,
        "occupied_destination": occupied_case,
        "retry_same_destination": true,
        "retry_source": "synthetic_pcm",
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
        "existing_destination_unchanged": true,
        "staging_absent": true,
    });
    fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!(
        "S2C_UNAVAILABLE_ENDPOINT_RETRY_PASS actual_get_device=true cases=2 cleanup=true synthetic_retry=true physical_capture=false"
    );
}
