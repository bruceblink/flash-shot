//! Real FFmpeg recording lifecycle probe for Windows acceptance evidence.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use flash_shot::{
    domain::geometry::PhysicalRect,
    platform::display::{DisplayProvider, SystemDisplayProvider},
    platform::window_inspector::SystemWindowInspector,
    recording::{
        AudioSource, MAX_RECORDING_AUDIO_GAIN_DB, MIN_RECORDING_AUDIO_GAIN_DB, RecordingCompletion,
        RecordingControl, RecordingEvent, RecordingRequest, RecordingTarget, discover,
        discover_audio_sources, start_recording,
    },
};
use serde::Serialize;

use super::support::recording_probe;
use recording_probe::probe_media;

const EVENT_TIMEOUT: Duration = Duration::from_secs(20);
const ACTIVE_CAPTURE_DELAY: Duration = Duration::from_millis(900);
const ACTIVE_AUDIO_CAPTURE_DELAY: Duration = Duration::from_secs(3);
const PAUSE_DELAY: Duration = Duration::from_millis(350);

#[derive(Debug)]
struct Options {
    target: TargetOption,
    output: PathBuf,
    report: PathBuf,
    audio: Option<AudioOptions>,
}

#[derive(Debug)]
struct AudioOptions {
    source: AudioSource,
    gain_db: i8,
    evidence_root: PathBuf,
}

#[derive(Debug)]
enum TargetOption {
    Display,
    Region,
    Window(String),
}

impl Options {
    fn parse() -> Result<Self, String> {
        Self::parse_arguments(std::env::args_os().skip(1))
    }

    /// Silent mode is unchanged. Audio is a separate, explicitly authorized form
    /// with a fresh evidence directory, exact backend candidate and bounded gain.
    fn parse_arguments(arguments: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut arguments = arguments.into_iter();
        let first = next_text(&mut arguments)?;
        let (target, output, report, audio) = if first == "--allow-audio-capture" {
            let target = next_text(&mut arguments)?;
            let root = arguments.next().map(PathBuf::from).ok_or_else(usage)?;
            let backend = next_text(&mut arguments)?;
            let device = next_text(&mut arguments)?;
            let gain_db = next_text(&mut arguments)?
                .parse::<i8>()
                .map_err(|_| "audio gain must be an integer between -24 and +24 dB".to_owned())?;
            if !(MIN_RECORDING_AUDIO_GAIN_DB..=MAX_RECORDING_AUDIO_GAIN_DB).contains(&gain_db) {
                return Err("audio gain must be between -24 and +24 dB".to_owned());
            }
            let source = match backend.as_str() {
                "microphone" => AudioSource::Microphone { device },
                "system" => AudioSource::SystemAudio { device },
                _ => return Err("audio backend must be microphone or system".to_owned()),
            };
            let target = parse_target(&target, &mut arguments)?;
            (
                target,
                root.join("recording.mp4"),
                root.join("report.json"),
                Some(AudioOptions {
                    source,
                    gain_db,
                    evidence_root: root,
                }),
            )
        } else {
            let output = arguments.next().map(PathBuf::from).ok_or_else(usage)?;
            let report = arguments.next().map(PathBuf::from).ok_or_else(usage)?;
            let target = parse_target(&first, &mut arguments)?;
            (target, output, report, None)
        };
        if arguments.next().is_some() {
            return Err(usage());
        }
        Ok(Self {
            target,
            output,
            report,
            audio,
        })
    }
}

fn next_text(arguments: &mut impl Iterator<Item = OsString>) -> Result<String, String> {
    arguments
        .next()
        .and_then(|value| value.into_string().ok())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(usage)
}

fn parse_target(
    target: &str,
    arguments: &mut impl Iterator<Item = OsString>,
) -> Result<TargetOption, String> {
    match target {
        "display" => Ok(TargetOption::Display),
        "region" => Ok(TargetOption::Region),
        "window" => Ok(TargetOption::Window(next_text(arguments)?)),
        _ => Err("target must be 'display', 'region', or 'window'".to_owned()),
    }
}

#[derive(Debug, Serialize)]
struct AcceptanceReport {
    schema_version: u32,
    target: &'static str,
    source_bounds: PhysicalRect,
    ffmpeg_version: String,
    output: PathBuf,
    output_bytes: u64,
    codec_name: String,
    width: u32,
    height: u32,
    duration_seconds: f64,
    audio_stream_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<AudioReport>,
    worker_joined: bool,
    pause_observed: bool,
    resume_observed: bool,
    maximum_progress_frame: u64,
}

#[derive(Debug, Serialize)]
struct AudioReport {
    backend: &'static str,
    device: String,
    gain_db: i8,
    codec_name: &'static str,
    sample_rate: u32,
    channels: u32,
    duration_seconds: f64,
    full_decode: bool,
    audio_content_verified: bool,
    gain_verified: bool,
    av_continuity_verified: bool,
}

#[derive(Default)]
struct ObservedEvents {
    pause: bool,
    resume: bool,
    maximum_progress_frame: u64,
}

fn usage() -> String {
    concat!(
        "usage: recording-acceptance <display|region|window> <output.mp4> <report.json> [window title]\n",
        "audio: recording-acceptance --allow-audio-capture <display|region|window> <new evidence directory> <microphone|system> <exact device> <gain dB> [window title]"
    ).to_owned()
}

pub(super) fn entrypoint() {
    if let Err(error) = run() {
        eprintln!("recording acceptance failed: {error}");
        std::process::exit(1);
    }
}

/// Runs the production recording worker through start, pause, resume, and graceful stop.
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let options = Options::parse().map_err(io::Error::other)?;
    let output = std::path::absolute(&options.output)?;
    let report_path = std::path::absolute(&options.report)?;
    if options.audio.is_some() {
        require_audio_environment(
            cfg!(windows),
            std::env::var_os("RUNNER_ENVIRONMENT").as_deref(),
        )?;
    } else {
        create_parent(&output)?;
        create_parent(&report_path)?;
        prepare_reusable_output(&output)?;
    }

    let capabilities = discover()?;
    if !capabilities.supports_display_capture() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "installed FFmpeg cannot capture the Windows desktop",
        )
        .into());
    }
    if let Some(audio) = &options.audio {
        require_audio_candidate(&audio.source, &discover_audio_sources()?)?;
    }
    let (target_name, target) = resolve_target(options.target)?;
    if let Some(audio) = &options.audio {
        // No existing path is removed, even if the caller repeats a run.
        fs::create_dir(std::path::absolute(&audio.evidence_root)?)?;
    }
    let source_bounds = match &target {
        RecordingTarget::Display { bounds }
        | RecordingTarget::Region { bounds }
        | RecordingTarget::Window { bounds, .. } => *bounds,
    };
    let mut control = start_recording(
        capabilities.clone(),
        RecordingRequest {
            target,
            audio: options.audio.as_ref().map(|audio| audio.source.clone()),
            audio_gain_db: options.audio.as_ref().map_or(0, |audio| audio.gain_db),
            frame_rate: 15,
            output: output.clone(),
        },
    )?;
    let active_delay = if options.audio.is_some() {
        ACTIVE_AUDIO_CAPTURE_DELAY
    } else {
        ACTIVE_CAPTURE_DELAY
    };
    let observed = match observe_capture(&mut control, &output, active_delay) {
        Ok(observed) => observed,
        Err(error) => {
            // An error is not proof of cleanup. Request Stop and wait for the
            // independent completion/join before returning to the entrypoint.
            let cleanup = control.stop_and_wait(EVENT_TIMEOUT);
            return Err(io::Error::other(format!(
                "recording acceptance failed: {error}; stop/join outcome: {cleanup:?}"
            ))
            .into());
        }
    };
    let metadata = fs::metadata(&output)?;
    if metadata.len() == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "recorded MP4 is empty").into());
    }
    let (media, audio_report) = if let Some(audio) = options.audio {
        let checked = recording_probe::probe_audio_media(capabilities.executable(), &output)?;
        recording_probe::decode_audio_video(capabilities.executable(), &output)?;
        let (backend, device) = match audio.source {
            AudioSource::Microphone { device } => ("dshow", device),
            AudioSource::SystemAudio { device } => ("wasapi", device),
        };
        (
            checked.video,
            Some(AudioReport {
                backend,
                device,
                gain_db: audio.gain_db,
                codec_name: "aac",
                sample_rate: checked.sample_rate,
                channels: checked.channels,
                duration_seconds: checked.audio_duration_seconds,
                full_decode: true,
                audio_content_verified: false,
                gain_verified: false,
                av_continuity_verified: false,
            }),
        )
    } else {
        (probe_media(capabilities.executable(), &output)?, None)
    };
    if media.codec_name != "h264"
        || media.width != ((source_bounds.width() + 1) & !1)
        || media.height != ((source_bounds.height() + 1) & !1)
    {
        return Err(io::Error::other("recording did not match H.264 target dimensions").into());
    }
    let report = AcceptanceReport {
        schema_version: if audio_report.is_some() { 4 } else { 3 },
        target: target_name,
        source_bounds,
        ffmpeg_version: capabilities.version().to_owned(),
        output,
        output_bytes: metadata.len(),
        codec_name: media.codec_name,
        width: media.width,
        height: media.height,
        duration_seconds: media.duration_seconds,
        audio_stream_count: u32::from(audio_report.is_some()),
        audio: audio_report,
        worker_joined: true,
        pause_observed: observed.pause,
        resume_observed: observed.resume,
        maximum_progress_frame: observed.maximum_progress_frame,
    };
    if report.audio.is_some() {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&report_path)?;
        serde_json::to_writer_pretty(&mut file, &report)?;
        file.sync_all()?;
    } else {
        fs::write(&report_path, serde_json::to_vec_pretty(&report)?)?;
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn require_audio_environment(windows: bool, runner: Option<&OsStr>) -> io::Result<()> {
    if !windows || runner == Some(OsStr::new("github-hosted")) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "audio capture requires an explicitly authorized isolated operator-run Windows desktop; hosted CI is not authorized",
        ));
    }
    Ok(())
}

fn require_audio_candidate(source: &AudioSource, candidates: &[AudioSource]) -> io::Result<()> {
    if !candidates.contains(source) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "requested exact audio candidate is not available; no device opened",
        ));
    }
    Ok(())
}

fn observe_capture(
    control: &mut RecordingControl,
    output: &Path,
    active_delay: Duration,
) -> io::Result<ObservedEvents> {
    let events = control.events();
    let mut observed = ObservedEvents::default();
    wait_for_event(&events, "start", &mut observed, |event| {
        matches!(event, RecordingEvent::Started)
    })?;
    thread::sleep(active_delay);
    control.set_paused(true)?;
    wait_for_event(&events, "pause", &mut observed, |event| {
        matches!(event, RecordingEvent::Paused)
    })?;
    thread::sleep(PAUSE_DELAY);
    control.set_paused(false)?;
    wait_for_event(&events, "resume", &mut observed, |event| {
        matches!(event, RecordingEvent::Resumed)
    })?;
    thread::sleep(active_delay);
    control.request_stop()?;
    wait_for_event(&events, "finish", &mut observed, |event| {
        matches!(event, RecordingEvent::Finished { .. })
    })?;
    match control.wait_for_completion(EVENT_TIMEOUT)? {
        RecordingCompletion::Published { output: published } if published == output => {}
        completion => {
            return Err(io::Error::other(format!(
                "recording did not confirm the expected published output: {completion:?}"
            )));
        }
    }
    if observed.maximum_progress_frame == 0 {
        return Err(io::Error::other(
            "recording never reported positive progress",
        ));
    }
    Ok(observed)
}

fn create_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("acceptance output requires a parent directory"))?;
    fs::create_dir_all(parent)
}

/// Removes only the explicitly named probe artifact so repeated acceptance runs remain reusable.
///
/// Production recordings use FFmpeg's no-overwrite mode. This executable is different: its
/// command-line output path intentionally names disposable test evidence, so replacing that exact
/// artifact preserves the long-standing rerun behavior without weakening product safety.
fn prepare_reusable_output(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Resolves a CLI target into the same physical-pixel request used by the product UI.
fn resolve_target(option: TargetOption) -> io::Result<(&'static str, RecordingTarget)> {
    match option {
        TargetOption::Window(title) => {
            let target =
                SystemWindowInspector::visible_window_with_title(&title)?.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("no visible window matches title '{title}'"),
                    )
                })?;
            Ok((
                "window",
                RecordingTarget::Window {
                    title: target.title,
                    bounds: target.bounds,
                },
            ))
        }
        TargetOption::Display | TargetOption::Region => {
            let display = SystemDisplayProvider
                .displays()?
                .into_iter()
                .find(|display| display.primary)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "primary display missing")
                })?;
            match option {
                TargetOption::Display => Ok((
                    "display",
                    RecordingTarget::Display {
                        bounds: display.physical_bounds,
                    },
                )),
                TargetOption::Region => Ok((
                    "region",
                    RecordingTarget::Region {
                        bounds: centered_region(display.physical_bounds, 640, 360),
                    },
                )),
                TargetOption::Window(_) => unreachable!(),
            }
        }
    }
}

/// Centers an even-sized region inside a display so H.264 yuv420p encoding remains valid.
fn centered_region(
    display: PhysicalRect,
    requested_width: i32,
    requested_height: i32,
) -> PhysicalRect {
    let width = requested_width.min(display.width() as i32).max(2) & !1;
    let height = requested_height.min(display.height() as i32).max(2) & !1;
    let left = display.left + (display.width() as i32 - width) / 2;
    let top = display.top + (display.height() as i32 - height) / 2;
    PhysicalRect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Drains progress while waiting for one lifecycle event, failing fast on worker errors.
fn wait_for_event(
    events: &async_channel::Receiver<RecordingEvent>,
    stage: &str,
    observed: &mut ObservedEvents,
    expected: impl Fn(&RecordingEvent) -> bool,
) -> io::Result<()> {
    let deadline = Instant::now() + EVENT_TIMEOUT;
    loop {
        match events.try_recv() {
            Ok(event) => {
                match &event {
                    RecordingEvent::Paused => observed.pause = true,
                    RecordingEvent::Resumed => observed.resume = true,
                    RecordingEvent::Progress(progress) => {
                        observed.maximum_progress_frame = observed
                            .maximum_progress_frame
                            .max(progress.frame.unwrap_or_default());
                    }
                    RecordingEvent::Failed { message } => {
                        return Err(io::Error::other(message.clone()));
                    }
                    _ => {}
                }
                if expected(&event) {
                    return Ok(());
                }
            }
            Err(async_channel::TryRecvError::Empty) => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("timed out waiting for recording {stage}"),
                    ));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(async_channel::TryRecvError::Closed) => {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    format!("recording worker closed before {stage}"),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::recording_probe::{
        FFPROBE_TIMEOUT, MediaMetadata, parse_media_probe, wait_for_ffprobe_child,
    };
    use super::{
        Options, TargetOption, centered_region, prepare_reusable_output, require_audio_candidate,
        require_audio_environment,
    };
    use flash_shot::domain::geometry::PhysicalRect;
    use flash_shot::recording::AudioSource;
    use std::ffi::{OsStr, OsString};
    use std::{
        process::{Command, Stdio},
        time::Duration,
    };

    #[test]
    fn s2b_audio_acceptance_requires_explicit_authorization_and_exact_configuration() {
        let parse =
            |arguments: &[&str]| Options::parse_arguments(arguments.iter().map(OsString::from));
        assert!(
            parse(&["display", "video.mp4", "report.json"])
                .unwrap()
                .audio
                .is_none()
        );
        let audio = parse(&[
            "--allow-audio-capture",
            "window",
            "new-evidence",
            "microphone",
            "  USB 麦克风  ",
            "-6",
            "Fixture",
        ])
        .unwrap();
        assert!(matches!(audio.target, TargetOption::Window(ref title) if title == "Fixture"));
        assert_eq!(
            audio.output,
            std::path::Path::new("new-evidence/recording.mp4")
        );
        assert_eq!(
            audio.report,
            std::path::Path::new("new-evidence/report.json")
        );
        let audio = audio.audio.unwrap();
        assert_eq!(
            audio.source,
            AudioSource::Microphone {
                device: "  USB 麦克风  ".to_owned()
            }
        );
        assert_eq!(audio.gain_db, -6);
        for args in [
            vec!["display", "a.mp4", "b.json", "microphone", "Mic", "0"],
            vec![
                "--audio",
                "display",
                "new-evidence",
                "microphone",
                "Mic",
                "0",
            ],
            vec![
                "--allow-audio-capture",
                "display",
                "new-evidence",
                "microphone",
                "Mic",
            ],
            vec![
                "--allow-audio-capture",
                "display",
                "new-evidence",
                "microphone",
                " ",
                "0",
            ],
            vec![
                "--allow-audio-capture",
                "display",
                "new-evidence",
                "other",
                "Mic",
                "0",
            ],
            vec![
                "--allow-audio-capture",
                "display",
                "new-evidence",
                "system",
                "default",
                "25",
            ],
            vec![
                "--allow-audio-capture",
                "window",
                "new-evidence",
                "microphone",
                "Mic",
                "-25",
                "Fixture",
            ],
            vec![
                "--allow-audio-capture",
                "window",
                "new-evidence",
                "microphone",
                "Mic",
                "0",
            ],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
        assert!(require_audio_environment(false, None).is_err());
        assert!(require_audio_environment(true, Some(OsStr::new("github-hosted"))).is_err());
        assert!(require_audio_environment(true, None).is_ok());
    }

    #[test]
    fn s2b_audio_acceptance_never_substitutes_a_missing_candidate() {
        let selected = AudioSource::Microphone {
            device: "Exact Mic".to_owned(),
        };
        assert!(require_audio_candidate(&selected, &[]).is_err());
        assert!(
            require_audio_candidate(
                &selected,
                &[AudioSource::Microphone {
                    device: "exact mic".to_owned()
                }]
            )
            .is_err()
        );
        assert!(
            require_audio_candidate(
                &selected,
                &[AudioSource::SystemAudio {
                    device: "Exact Mic".to_owned()
                }]
            )
            .is_err()
        );
        assert!(require_audio_candidate(&selected, std::slice::from_ref(&selected)).is_ok());
    }

    #[test]
    fn ffprobe_checks_have_a_bounded_timeout() {
        assert_eq!(FFPROBE_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn stuck_ffprobe_checks_are_terminated_at_the_deadline() {
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.args(["/C", "ping -n 5 127.0.0.1 >NUL"]);
            command
        } else {
            let mut command = Command::new("sh");
            command.args(["-c", "sleep 2"]);
            command
        };
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let error = wait_for_ffprobe_child(&mut child, Duration::from_millis(100)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn acceptance_region_is_centered_even_and_clamped_to_the_display() {
        assert_eq!(
            centered_region(
                PhysicalRect {
                    left: -800,
                    top: 100,
                    right: 800,
                    bottom: 1000,
                },
                641,
                361,
            ),
            PhysicalRect {
                left: -320,
                top: 370,
                right: 320,
                bottom: 730,
            }
        );
    }

    #[test]
    fn reusable_probe_output_clears_only_its_explicit_file() {
        let root = std::env::temp_dir().join(format!(
            "flash-shot-recording-probe-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let output = root.join("recording.mp4");
        let retained = root.join("keep.mp4");
        std::fs::write(&output, b"old test artifact").unwrap();
        std::fs::write(&retained, b"keep this artifact").unwrap();

        prepare_reusable_output(&output).unwrap();
        assert!(!output.exists());
        assert_eq!(std::fs::read(retained).unwrap(), b"keep this artifact");
        prepare_reusable_output(&output).unwrap();

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn media_probe_requires_a_valid_video_stream_and_duration() {
        let metadata = parse_media_probe(
            br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":520,"height":640}],"format":{"duration":"2.8"}}"#,
        )
        .unwrap();
        assert_eq!(
            metadata,
            MediaMetadata {
                codec_name: "h264".to_owned(),
                width: 520,
                height: 640,
                duration_seconds: 2.8,
            }
        );
        assert!(parse_media_probe(br#"{"streams":[],"format":{"duration":"2.8"}}"#).is_err());
        assert!(parse_media_probe(
            br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":520,"height":640}],"format":{"duration":"0"}}"#
        )
        .is_err());
    }
}
