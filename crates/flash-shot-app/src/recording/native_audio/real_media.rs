//! Explicitly gated actual FFmpeg media tests; no physical capture.
use super::*;
use crate::dev_tools::{decode_audio_video, probe_audio_media_with_timing};
use flash_shot_infra_windows::audio_session::audio_pipeline::AudioPipeline;
use std::fs;

#[path = "real_media/early_exit.rs"]
mod early_exit;
#[path = "real_media/spawn_failure.rs"]
mod spawn_failure;
#[path = "real_media/start_failure.rs"]
mod start_failure;
#[path = "real_media/unavailable_endpoint.rs"]
mod unavailable_endpoint;

const EVIDENCE_ENV: &str = "FLASH_SHOT_S2B_NATIVE_MEDIA_ROOT";
const FAILURE_EVIDENCE_ENV: &str = "FLASH_SHOT_S2C_NATIVE_FAILURE_ROOT";

/// Keep the bounded FFmpeg stderr in the synthetic test log on failure.
/// The final FFmpeg line often discards the option/input-specific cause.
pub(super) fn log_fixture_diagnostics(process: &RecordingProcess) {
    if std::env::var_os(EVIDENCE_ENV).is_some()
        || std::env::var_os(FAILURE_EVIDENCE_ENV).is_some()
        || std::env::var_os(unavailable_endpoint::UNAVAILABLE_EVIDENCE_ENV).is_some()
        || std::env::var_os(start_failure::START_FAILURE_EVIDENCE_ENV).is_some()
        || std::env::var_os(spawn_failure::SPAWN_FAILURE_EVIDENCE_ENV).is_some()
        || std::env::var_os(early_exit::EVIDENCE_ENV).is_some()
    {
        eprintln!(
            "S2B_NATIVE_MEDIA_FFMPEG_DIAGNOSTICS:\n{}",
            String::from_utf8_lossy(&process.diagnostics)
        );
    }
}

fn fixture_request(output: PathBuf) -> RecordingRequest {
    RecordingRequest {
        target: RecordingTarget::Region {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 160,
                bottom: 120,
            },
        },
        audio: Some(AudioSource::SystemAudio {
            device: "synthetic-fixture".into(),
        }),
        audio_gain_db: 0,
        frame_rate: 15,
        output,
    }
}

fn fixture_command(
    caps: &FfmpegCapabilities,
    request: &RecordingRequest,
    input: NativeInput,
    fail: bool,
) -> io::Result<FfmpegCommand> {
    let mut command = build_native_command(caps, request, input)?;
    let RecordingTarget::Region { bounds } = request.target else {
        return Err(io::Error::other("unexpected fixture video target"));
    };
    let desktop = desktop_input(caps, bounds, request.frame_rate)?;
    let start = 5;
    let end = start + desktop.len();
    if command.arguments.get(start..end) != Some(desktop.as_slice()) {
        return Err(io::Error::other("production video input arguments changed"));
    }
    // Substitute only the device input. Media encoding, PCM arguments,
    // explicit maps, progress, staging and lifecycle are production code.
    let video = if fail {
        "flash_shot_nonexistent_filter"
    } else {
        "testsrc2=size=160x120:rate=15"
    };
    command.arguments.splice(
        start..end,
        ["-re", "-f", "lavfi", "-i", video].map(OsString::from),
    );
    Ok(command)
}

fn wait_for_video(control: &mut RecordingControl) -> io::Result<RecordingProgress> {
    let events = control.events();
    let deadline = Instant::now() + Duration::from_secs(16);
    let mut started = false;
    let result = loop {
        match events.try_recv() {
            Ok(RecordingEvent::Started) => started = true,
            Ok(RecordingEvent::Progress(p)) if started && p.frame.is_some_and(|n| n >= 15) => {
                break Ok(p);
            }
            Ok(RecordingEvent::Failed { message }) => break Err(io::Error::other(message)),
            Ok(RecordingEvent::Finished { .. }) => {
                break Err(io::Error::other("unexpected early publication"));
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            break Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "actual FFmpeg fixture progress deadline",
            ));
        }
        thread::sleep(POLL);
    };
    if result.is_err() {
        let _ = control.stop_and_wait(Duration::from_secs(25));
    }
    result
}

fn decoded_pcm_metrics(caps: &FfmpegCapabilities, media: &Path, raw: &Path) -> (usize, f64, i32) {
    let args = [
        "-hide_banner",
        "-n",
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-i",
    ]
    .map(OsString::from)
    .into_iter()
    .chain([media.as_os_str().to_owned()])
    .chain(
        [
            "-map",
            "0:a:0",
            "-t",
            "15",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
        ]
        .map(OsString::from),
    )
    .chain([raw.as_os_str().to_owned()])
    .collect();
    let mut process = RecordingProcess::start(FfmpegCommand {
        executable: caps.executable().to_owned(),
        arguments: args,
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(exit) = process.try_wait_for_exit().unwrap() {
            assert!(exit.success, "PCM decode failed: {}", exit.diagnostic);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "actual FFmpeg PCM decode timeout"
        );
        thread::sleep(POLL);
    }
    let bytes = fs::metadata(raw).unwrap().len();
    assert!((24_000..=1_440_000).contains(&bytes) && bytes.is_multiple_of(2));
    let data = fs::read(raw).unwrap();
    let (mut energy, mut peak) = (0_f64, 0_i32);
    for sample in data.as_chunks::<2>().0 {
        let n = i32::from(i16::from_le_bytes([sample[0], sample[1]]));
        energy += f64::from(n).powi(2);
        peak = peak.max(n.abs());
    }
    let samples = data.len() / 2;
    let rms = (energy / samples as f64).sqrt();
    // A non-silent decoded signal only; this is not a gain accuracy test.
    assert!(
        rms > 2000.0 && rms < 15000.0 && peak > 3000,
        "unexpected decoded tone"
    );
    (samples, rms, peak)
}

#[test]
fn s2b_real_native_audio_media_when_requested() {
    let Some(root) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    fs::create_dir(&root).unwrap();
    let caps = discover().unwrap();
    let output = root.join("synthetic.mp4");
    let raw = root.join("decoded.pcm");
    let mut control = launch_native_worker(
        caps.clone(),
        fixture_request(output.clone()),
        AudioPipeline::spawn_synthetic_media_fixture,
        |caps, request, input| fixture_command(caps, request, input, false),
    )
    .unwrap();
    assert!(control.native_audio_evidence().unwrap().is_none());
    wait_for_video(&mut control).unwrap();
    let receipt = control.stop_and_wait(Duration::from_secs(25)).unwrap();
    assert_eq!(
        receipt,
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert!(control.worker.lock().unwrap().is_none());
    let evidence = control
        .native_audio_evidence()
        .unwrap()
        .expect("published native audio evidence");
    let timeline = evidence.pcm_timeline;
    assert!((1..=1200).contains(&evidence.pcm_packets));
    assert_eq!(evidence.pcm_frames, evidence.pcm_packets * 480);
    assert_eq!(evidence.pcm_bytes, evidence.pcm_frames * 2);
    assert_eq!(timeline.sample_rate_hz, 48_000);
    assert_eq!(
        timeline,
        PcmTimelineEvidence {
            sample_rate_hz: 48_000,
            unpositioned_packets: evidence.pcm_packets,
            ..PcmTimelineEvidence::default()
        }
    );
    assert!(evidence.final_progress.finished);
    assert!(evidence.final_progress.frame.is_some_and(|n| n > 0));
    let phase = evidence.phase_timing;
    assert!(phase_order_is_valid(phase));
    // This fixture explicitly waits for at least 15 frames before requesting
    // stop. Other callers may stop before observing any encoded frame.
    assert!(phase.first_video_progress_observed <= phase.stop_observed);
    assert!(evidence.progress_at_stop.frame.is_some_and(|n| n >= 15));
    assert!(!evidence.progress_at_stop.finished);
    let (metadata, encoded_timing) =
        probe_audio_media_with_timing(caps.executable(), &output).unwrap();
    let video_seconds = encoded_timing.video.duration_seconds();
    let audio_seconds = encoded_timing.audio.duration_seconds();
    let pcm_seconds = evidence.pcm_frames as f64 / f64::from(timeline.sample_rate_hz);
    // The fixture is deterministic PCM, not a physical capture or A/V sync test.
    // One AAC frame allows encoder granularity, not systematic sample loss.
    let aac_frame_seconds = 1024.0 / f64::from(timeline.sample_rate_hz);
    assert!(
        (pcm_seconds - audio_seconds).abs() <= aac_frame_seconds + 1e-9,
        "PCM receipt {pcm_seconds}s differs from encoded audio {audio_seconds}s"
    );
    assert!(
        (video_seconds - audio_seconds).abs() <= 1.0 / 15.0 + aac_frame_seconds + 1e-9,
        "synthetic video {video_seconds}s and audio {audio_seconds}s endpoints differ"
    );
    assert!((metadata.audio_duration_seconds - audio_seconds).abs() <= 1e-6);
    assert!(video_seconds > 0.0 && video_seconds <= 30.0);
    assert_eq!((metadata.video.width, metadata.video.height), (160, 120));
    assert_eq!((metadata.sample_rate, metadata.channels), (48000, 1));
    assert!(metadata.audio_duration_seconds >= 0.25 && metadata.audio_duration_seconds <= 12.5);
    assert!(metadata.video.duration_seconds > 0.0 && metadata.video.duration_seconds <= 30.0);
    decode_audio_video(caps.executable(), &output).unwrap();
    let (samples, rms, peak) = decoded_pcm_metrics(&caps, &output, &raw);

    // Actual FFmpeg failure in the same worker and pipeline, not a shell stub.
    let rejected = root.join("rejected.mp4");
    let mut control = launch_native_worker(
        caps.clone(),
        fixture_request(rejected.clone()),
        AudioPipeline::spawn_synthetic_media_fixture,
        |caps, request, input| fixture_command(caps, request, input, true),
    )
    .unwrap();
    let failure = control
        .wait_for_completion(Duration::from_secs(25))
        .unwrap();
    let RecordingCompletion::Abandoned {
        staging,
        staging_removed,
        resources_released,
        ..
    } = failure
    else {
        panic!("invalid video filter was not rejected: {failure:?}");
    };
    assert!(staging_removed && resources_released && !staging.exists() && !rejected.exists());
    assert!(control.worker.lock().unwrap().is_none());
    assert!(control.native_audio_evidence().unwrap().is_none());
    assert!(root.read_dir().unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".part-")
    }));
    let position_json =
        |position: Option<flash_shot_infra_windows::audio_session::LoopbackPacketPosition>| {
            position.map(|p| {
                serde_json::json!({
                    "device_frames": p.device_frames, "qpc_100ns": p.qpc_100ns,
                })
            })
        };
    let diagnostics_json = serde_json::json!({
            "pcm_accepted_duration_seconds": pcm_seconds,
            "pcm_minus_encoded_audio_duration_seconds": pcm_seconds - audio_seconds,
            "video_minus_audio_duration_seconds": video_seconds - audio_seconds,
            "video_minus_audio_start_seconds": encoded_timing.video.start_seconds() - encoded_timing.audio.start_seconds(),
            "video_minus_audio_end_seconds": encoded_timing.video.end_seconds() - encoded_timing.audio.end_seconds(),
    });
    let pcm_timeline_json = serde_json::json!({
            "packets": evidence.pcm_packets, "frames": evidence.pcm_frames, "bytes": evidence.pcm_bytes,
            "sample_rate_hz": timeline.sample_rate_hz,
            "positioned_packets": timeline.positioned_packets, "unpositioned_packets": timeline.unpositioned_packets,
            "timestamp_error_packets": timeline.timestamp_error_packets, "discontinuity_packets": timeline.discontinuity_packets,
            "position_overflow_packets": timeline.position_overflow_packets,
            "first_position": position_json(timeline.first_position), "last_position": position_json(timeline.last_position),
            "last_end_device_frame": timeline.last_end_device_frame,
            "device_gap_frames": timeline.device_gap_frames, "device_overlap_frames": timeline.device_overlap_frames,
            "qpc_regressions": timeline.qpc_regressions,
    });
    let progress_json = serde_json::json!({
            "frame": evidence.final_progress.frame, "output_time_us": evidence.final_progress.output_time_us,
            "finished": evidence.final_progress.finished,
    });
    let micros =
        |value: Duration| u64::try_from(value.as_micros()).expect("fixture offset fits u64");
    let phase_json = serde_json::json!({
        "clock": "session_monotonic_elapsed",
        "input_prepared_us": micros(phase.input_prepared),
        "child_spawned_us": micros(phase.child_spawned),
        "audio_started_us": micros(phase.audio_started),
        "started_event_sent_us": micros(phase.started_event_sent),
        "first_video_progress_observed_us": micros(phase.first_video_progress_observed),
        "stop_observed_us": micros(phase.stop_observed),
        "audio_stop_request_returned_us": micros(phase.audio_stop_request_returned),
        "audio_join_confirmed_us": micros(phase.audio_join_confirmed),
        "graceful_stop_started_us": phase.graceful_stop_started.map(micros),
        "child_exit_confirmed_us": micros(phase.child_exit_confirmed),
        "final_progress_observed_us": micros(phase.final_progress_observed),
    });
    let stop_progress_json = serde_json::json!({
        "frame": evidence.progress_at_stop.frame,
        "output_time_us": evidence.progress_at_stop.output_time_us,
        "finished": evidence.progress_at_stop.finished,
    });
    let report = serde_json::json!({
        "schema_version": 5, "source": "synthetic_pcm_capture_worker_windows_named_pipe_lavfi",
        "physical_capture_performed": false, "av_sync_verified": false, "gain_verified": false,
        "full_decode": true, "worker_joined": true, "staging_absent": true,
        "early_failure_rejected": true, "failure_resources_released": true,
        "ffmpeg_version": caps.version(), "video_codec": metadata.video.codec_name,
        "width": metadata.video.width, "height": metadata.video.height,
        "video_duration_seconds": video_seconds,
        "container_duration_seconds": metadata.video.duration_seconds,
        "audio_codec": "aac", "audio_sample_rate": metadata.sample_rate, "audio_channels": metadata.channels,
        "audio_duration_seconds": audio_seconds, "decoded_samples": samples,
        "encoded_stream_timing": encoded_timing,
        "timeline_diagnostics": diagnostics_json,
        "decoded_rms": rms, "decoded_peak": peak, "media_bytes": fs::metadata(&output).unwrap().len(),
        "pcm_timeline": pcm_timeline_json,
        "ffmpeg_final_progress": progress_json,
        "phase_timing": phase_json,
        "ffmpeg_progress_at_stop": stop_progress_json,
    });
    fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!(
        "S2B_NATIVE_AUDIO_MEDIA_PASS synthetic=true full_decode=true worker_joined=true early_failure_rejected=true physical_capture=false"
    );
}

/// Use the production capture worker and FFmpeg, observe positive video
/// progress, then inject a read failure rather than request normal Stop.
#[test]
fn s2c_real_native_audio_failure_and_retry_when_requested() {
    let Some(root) = std::env::var_os(FAILURE_EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    fs::create_dir(&root).unwrap();
    let caps = discover().unwrap();
    let output = root.join("retry.mp4");
    let sentinel = root.join("unrelated.txt");
    fs::write(&sentinel, b"preserve unrelated file").unwrap();

    let trigger = Arc::new(AtomicBool::new(false));
    let worker_trigger = Arc::clone(&trigger);
    let mut failed = launch_native_worker(
        caps.clone(),
        fixture_request(output.clone()),
        move || AudioPipeline::spawn_synthetic_media_fixture_with_read_failure(worker_trigger),
        |caps, request, input| fixture_command(caps, request, input, false),
    )
    .unwrap();
    let before = wait_for_video(&mut failed).unwrap();
    assert!(!before.finished && before.frame.is_some_and(|n| n >= 15));
    assert!(failed.native_audio_evidence().unwrap().is_none());
    assert!(!output.exists());
    // No stop request: the injected source failure must itself terminate the session.
    let fault_started = Instant::now();
    trigger.store(true, Ordering::Release);
    let completion = failed.wait_for_completion(Duration::from_secs(25)).unwrap();
    let failure_elapsed = fault_started.elapsed();
    let RecordingCompletion::Abandoned {
        message,
        staging,
        staging_removed,
        resources_released,
    } = completion
    else {
        panic!("failed capture was published: {completion:?}");
    };
    assert!(
        message.contains("synthetic injected PCM read failure"),
        "{message}"
    );
    assert!(staging_removed && resources_released);
    assert!(!staging.exists() && !output.exists());
    assert!(failed.worker.lock().unwrap().is_none());
    assert!(failed.native_audio_evidence().unwrap().is_none());
    let events = failed.events();
    let failed_events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(
        failed_events
            .iter()
            .filter(|event| matches!(event, RecordingEvent::Failed { .. }))
            .count(),
        1
    );
    assert_eq!(
        failed_events
            .iter()
            .filter(|event| matches!(event, RecordingEvent::Failed { message: m } if m == &message))
            .count(),
        1
    );
    assert!(
        !failed_events
            .iter()
            .any(|event| matches!(event, RecordingEvent::Finished { .. }))
    );
    assert_eq!(fs::read(&sentinel).unwrap(), b"preserve unrelated file");

    // A fresh worker must be able to claim the exact same destination after
    // confirmed cleanup. It uses the original healthy synthetic source.
    let mut retry = launch_native_worker(
        caps.clone(),
        fixture_request(output.clone()),
        AudioPipeline::spawn_synthetic_media_fixture,
        |caps, request, input| fixture_command(caps, request, input, false),
    )
    .unwrap();
    let retry_before = wait_for_video(&mut retry).unwrap();
    assert!(!retry_before.finished && retry_before.frame.is_some_and(|n| n >= 15));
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
    assert_eq!(evidence.pcm_frames, evidence.pcm_packets * 480);
    assert_eq!(evidence.pcm_bytes, evidence.pcm_frames * 2);
    let events = retry.events();
    let retry_events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(
        retry_events
            .iter()
            .filter(|event| matches!(event, RecordingEvent::Finished { output: p } if p == &output))
            .count(),
        1
    );
    assert!(
        !retry_events
            .iter()
            .any(|event| matches!(event, RecordingEvent::Failed { .. }))
    );
    let (metadata, timing) = probe_audio_media_with_timing(caps.executable(), &output).unwrap();
    assert_eq!((metadata.video.width, metadata.video.height), (160, 120));
    assert_eq!(metadata.video.codec_name, "h264");
    assert_eq!((metadata.sample_rate, metadata.channels), (48000, 1));
    let pcm_seconds = evidence.pcm_frames as f64 / 48000.0;
    let audio_seconds = timing.audio.duration_seconds();
    let video_seconds = timing.video.duration_seconds();
    let aac_frame_seconds = 1024.0 / 48000.0;
    assert!((pcm_seconds - audio_seconds).abs() <= aac_frame_seconds + 1e-9);
    assert!((video_seconds - audio_seconds).abs() <= 1.0 / 15.0 + aac_frame_seconds + 1e-9);
    decode_audio_video(caps.executable(), &output).unwrap();
    assert_eq!(fs::read(&sentinel).unwrap(), b"preserve unrelated file");
    assert!(root.read_dir().unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".part-")
    }));
    let report = serde_json::json!({
        "schema_version": 1,
        "source": "synthetic_pcm_read_failure_windows_native_recording_worker",
        "physical_capture_performed": false,
        "failure_video_frame": before.frame,
        "failure_message": message,
        "failure_elapsed_ms": u64::try_from(failure_elapsed.as_millis()).unwrap(),
        "failure_staging_removed": true,
        "failure_resources_released": true,
        "failure_worker_joined": true,
        "failure_output_absent": true,
        "failure_event_confirmed": true,
        "failure_native_evidence_absent": true,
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
        "S2C_NATIVE_AUDIO_FAILURE_RETRY_PASS synthetic=true failed_after_video=true cleanup=true retry=true physical_capture=false"
    );
}
