//! Explicitly gated actual FFmpeg media test. Synthetic sources only.
use super::*;
use crate::dev_tools::{decode_audio_video, probe_audio_media};
use flash_shot_infra_windows::audio_session::audio_pipeline::AudioPipeline;
use std::fs;

const EVIDENCE_ENV: &str = "FLASH_SHOT_S2B_NATIVE_MEDIA_ROOT";

/// Keep the bounded FFmpeg stderr in the synthetic test log on failure.
/// The final FFmpeg line often discards the option/input-specific cause.
pub(super) fn log_fixture_diagnostics(process: &RecordingProcess) {
    if std::env::var_os(EVIDENCE_ENV).is_some() {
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

fn wait_for_video(control: &mut RecordingControl) -> io::Result<()> {
    let events = control.events();
    let deadline = Instant::now() + Duration::from_secs(16);
    let mut started = false;
    let result = loop {
        match events.try_recv() {
            Ok(RecordingEvent::Started) => started = true,
            Ok(RecordingEvent::Progress(p)) if started && p.frame.is_some_and(|n| n >= 15) => {
                break Ok(());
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
    wait_for_video(&mut control).unwrap();
    let receipt = control.stop_and_wait(Duration::from_secs(25)).unwrap();
    assert_eq!(
        receipt,
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert!(control.worker.lock().unwrap().is_none());
    let metadata = probe_audio_media(caps.executable(), &output).unwrap();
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
    assert!(root.read_dir().unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".part-")
    }));
    let report = serde_json::json!({
        "schema_version": 1, "source": "synthetic_pcm_capture_worker_windows_named_pipe_lavfi",
        "physical_capture_performed": false, "av_sync_verified": false, "gain_verified": false,
        "full_decode": true, "worker_joined": true, "staging_absent": true,
        "early_failure_rejected": true, "failure_resources_released": true,
        "ffmpeg_version": caps.version(), "video_codec": metadata.video.codec_name,
        "width": metadata.video.width, "height": metadata.video.height,
        "video_duration_seconds": metadata.video.duration_seconds,
        "audio_codec": "aac", "audio_sample_rate": metadata.sample_rate, "audio_channels": metadata.channels,
        "audio_duration_seconds": metadata.audio_duration_seconds, "decoded_samples": samples,
        "decoded_rms": rms, "decoded_peak": peak, "media_bytes": fs::metadata(&output).unwrap().len(),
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
