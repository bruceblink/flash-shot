//! Explicitly authorized native-loopback process path. No default device,
//! UI routing, pause, gain, or A/V timeline policy is enabled by this slice.
use super::*;
use flash_shot_infra_windows::{
    audio_pcm::LoopbackPcmFormat, audio_session::timeline::PcmTimelineEvidence,
};
use std::task::Poll;

#[cfg(windows)]
const START_WAIT: Duration = Duration::from_secs(10);
#[cfg(windows)]
const DRAIN_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);

struct NativeInput {
    name: String,
    format: LoopbackPcmFormat,
}

fn validate_native_request(request: &RecordingRequest, authorized: bool) -> io::Result<String> {
    if !authorized {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "native loopback requires explicit authorization",
        ));
    }
    validate_request(request)?;
    let Some(AudioSource::SystemAudio { device }) = &request.audio else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native loopback requires an exact system-audio endpoint",
        ));
    };
    if device.eq_ignore_ascii_case("default")
        || device.contains('\0')
        || device.encode_utf16().take(4097).count() > 4096
        || request.audio_gain_db != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native loopback requires an exact endpoint and zero gain",
        ));
    }
    Ok(device.clone())
}

fn build_native_command(
    caps: &FfmpegCapabilities,
    request: &RecordingRequest,
    input: NativeInput,
) -> io::Result<FfmpegCommand> {
    let raw = input.format.encoding().ffmpeg_raw_format();
    if !caps.supports_input(raw) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("FFmpeg does not support native PCM demuxer {raw}"),
        ));
    }
    // FFmpeg 9.1 reserves thread_queue_size for muxer output. The native
    // capture FIFO and pipe already enforce bounded backpressure.
    let args = [
        "-f".into(),
        raw.into(),
        "-ar".into(),
        input.format.sample_rate().to_string().into(),
        "-ac".into(),
        input.format.channels().to_string().into(),
        "-i".into(),
        input.name.into(),
    ]
    .into();
    build_recording_command_with_native_input(caps, request, Some(args))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct PcmReceipt {
    packets: u64,
    frames: u64,
    bytes: u64,
    timeline: PcmTimelineEvidence,
}

trait AudioSide {
    fn prepare(&mut self) -> io::Result<NativeInput>;
    fn start(&mut self) -> io::Result<()>;
    fn check_active(&mut self) -> io::Result<()>;
    fn request_stop(&mut self) -> io::Result<()>;
    fn poll_join(&mut self) -> Poll<io::Result<PcmReceipt>>;
    fn abort(&mut self, reason: &str);
    fn joins_confirmed(&self) -> bool;
}

#[cfg(windows)]
impl AudioSide for flash_shot_infra_windows::audio_session::audio_pipeline::AudioPipeline {
    fn prepare(&mut self) -> io::Result<NativeInput> {
        use flash_shot_infra_windows::audio_session::pipe_stream::PcmPipeLimits;
        let input = self.prepare_pipe(
            START_WAIT,
            PcmPipeLimits::new(START_WAIT, START_WAIT, START_WAIT)?,
        )?;
        Ok(NativeInput {
            name: input.name().to_owned(),
            format: input.format(),
        })
    }
    fn start(&mut self) -> io::Result<()> {
        self.request_start()?;
        self.wait_started(START_WAIT)
    }
    fn check_active(&mut self) -> io::Result<()> {
        self.check_active()
    }
    fn request_stop(&mut self) -> io::Result<()> {
        self.request_stop()
    }
    fn poll_join(&mut self) -> Poll<io::Result<PcmReceipt>> {
        self.poll_join().map(|r| {
            r.map(|r| PcmReceipt {
                packets: r.capture.packets,
                frames: r.capture.frames,
                bytes: r.capture.bytes,
                timeline: r.capture.timeline,
            })
        })
    }
    fn abort(&mut self, reason: &str) {
        self.abort(reason);
    }
    fn joins_confirmed(&self) -> bool {
        self.joins_confirmed()
    }
}

trait ChildSide {
    /// Poll exit while draining progress and diagnostics. A failed exit is Err.
    fn exited(&mut self) -> io::Result<bool>;
    fn snapshot(&self) -> io::Result<RecordingProgress>;
}

impl ChildSide for RecordingProcess {
    fn exited(&mut self) -> io::Result<bool> {
        let result = self.try_wait_for_exit().map(|s| s.is_some());
        #[cfg(all(test, feature = "dev-tools", windows))]
        if result.is_err() {
            real_media::log_fixture_diagnostics(self);
        }
        result
    }
    fn snapshot(&self) -> io::Result<RecordingProgress> {
        self.progress()
    }
}

fn premature_exit() -> io::Error {
    io::Error::other("FFmpeg exited before confirmed audio drain")
}

fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "native audio recording cancelled before start",
    )
}

fn report_progress(
    child: &impl ChildSide,
    last: &mut RecordingProgress,
    events: &async_channel::Sender<RecordingEvent>,
    origin: Instant,
    first_video_progress: &mut Option<Duration>,
) -> io::Result<()> {
    let progress = child.snapshot()?;
    if first_video_progress.is_none() && progress.frame.is_some_and(|n| n > 0) {
        *first_video_progress = Some(origin.elapsed());
    }
    if progress != *last {
        *last = progress;
        let _ = events.try_send(RecordingEvent::Progress(progress));
    }
    Ok(())
}

fn run_session<C: ChildSide>(
    audio: &mut impl AudioSide,
    child_slot: &mut Option<C>,
    spawn: impl FnOnce(NativeInput) -> io::Result<C>,
    commands: &RecordingCommands,
    events: &async_channel::Sender<RecordingEvent>,
    drain_wait: Duration,
) -> io::Result<NativeAudioRecordingEvidence> {
    if commands.stop_requested() {
        return Err(cancelled());
    }
    let origin = Instant::now();
    let input = audio.prepare()?;
    let input_prepared = origin.elapsed();
    if commands.stop_requested() {
        return Err(cancelled());
    }
    *child_slot = Some(spawn(input)?);
    let child_spawned = origin.elapsed();
    let child = child_slot.as_mut().expect("owned child");
    if child.exited()? {
        return Err(premature_exit());
    }
    if commands.stop_requested() {
        return Err(cancelled());
    }
    // FFmpeg can be probing its raw input, so never wait on progress before
    // starting native capture. Child-spawn and native Start must both succeed.
    if let Err(primary) = audio.start() {
        // A child may exit while Start is pending. Retain both errors if
        // the child has already exited rather than masking its diagnostic.
        return Err(match child.exited() {
            Err(exit) => io::Error::new(primary.kind(), format!("{primary}; {exit}")),
            Ok(true) => io::Error::new(primary.kind(), format!("{primary}; {}", premature_exit())),
            Ok(false) => primary,
        });
    }
    let audio_started = origin.elapsed();
    if child.exited()? {
        return Err(premature_exit());
    }
    audio.check_active()?;
    if events.try_send(RecordingEvent::Started).is_err() {
        return Err(io::Error::other(
            "recording start event could not be delivered",
        ));
    }

    let started_event_sent = origin.elapsed();
    let mut first_video_progress = None;
    let mut progress = RecordingProgress::default();
    loop {
        if child.exited()? {
            return Err(premature_exit());
        }
        audio.check_active()?;
        report_progress(
            child,
            &mut progress,
            events,
            origin,
            &mut first_video_progress,
        )?;
        if commands.stop_requested() {
            break;
        }
        thread::sleep(POLL);
    }
    let stop_observed = origin.elapsed();
    let progress_at_stop = progress;
    audio.request_stop()?;
    let started = Instant::now();
    let audio_stop_request_returned = started.duration_since(origin);
    let mut child_exit_confirmed = None;
    let pcm = loop {
        if started.elapsed() >= drain_wait {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "native audio drain deadline expired",
            ));
        }
        match audio.poll_join() {
            Poll::Ready(result) => break result?,
            Poll::Pending => {}
        }
        // Do not write q or suspend the child while it is consuming PCM.
        // Continue draining both child output pipes during the shared deadline.
        // A successful EOF exit can race the observation of the writer join.
        // Reap once, but still require the complete, successful audio receipt.
        if child_exit_confirmed.is_none() && child.exited()? {
            child_exit_confirmed = Some(origin.elapsed());
        }
        report_progress(
            child,
            &mut progress,
            events,
            origin,
            &mut first_video_progress,
        )?;
        let remaining = drain_wait.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "native audio drain deadline expired",
            ));
        }
        thread::sleep(remaining.min(POLL));
    };
    if !audio.joins_confirmed() {
        return Err(io::Error::other("native audio worker joins unconfirmed"));
    }
    let audio_join_confirmed = origin.elapsed();
    // Once the writer has closed, allow a bounded natural exit. Never send
    // q: that would stop demuxing before all accepted PCM reached the encoder.
    let exit_wait_started = Instant::now();
    let child_exit_confirmed = loop {
        if let Some(time) = child_exit_confirmed {
            break time;
        }
        if exit_wait_started.elapsed() >= drain_wait {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "native FFmpeg EOF exit deadline expired",
            ));
        }
        if child.exited()? {
            break origin.elapsed();
        }
        report_progress(
            child,
            &mut progress,
            events,
            origin,
            &mut first_video_progress,
        )?;
        thread::sleep(
            drain_wait
                .saturating_sub(exit_wait_started.elapsed())
                .min(POLL),
        );
    };
    report_progress(
        child,
        &mut progress,
        events,
        origin,
        &mut first_video_progress,
    )?;
    let final_progress_observed = origin.elapsed();
    if !progress.finished || progress.frame.is_none_or(|n| n == 0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native audio recording missing final video progress",
        ));
    }
    let first_video_progress_observed = first_video_progress.ok_or_else(|| {
        io::Error::other("native audio recording missing positive frame observation")
    })?;
    Ok(NativeAudioRecordingEvidence {
        pcm_packets: pcm.packets,
        pcm_frames: pcm.frames,
        pcm_bytes: pcm.bytes,
        pcm_timeline: pcm.timeline,
        phase_timing: NativeRecordingPhaseEvidence {
            input_prepared,
            child_spawned,
            audio_started,
            started_event_sent,
            first_video_progress_observed,
            stop_observed,
            audio_stop_request_returned,
            audio_join_confirmed,
            graceful_stop_started: None,
            child_exit_confirmed,
            final_progress_observed,
        },
        progress_at_stop,
        final_progress: progress,
    })
}

/// On any failure cancel audio first, then reap the child, then retain the
/// audio worker until both actual joins are observed. The independent
/// RecordingControl wait has its own bounded deadline; while native COM is
/// blocked, the staging file and owner remain intact and no success is issued.
fn execute_session<C: ChildSide>(
    audio: &mut impl AudioSide,
    spawn: impl FnOnce(NativeInput) -> io::Result<C>,
    commands: &RecordingCommands,
    events: &async_channel::Sender<RecordingEvent>,
    drain_wait: Duration,
) -> io::Result<NativeAudioRecordingEvidence> {
    let mut child = None;
    let result = run_session(audio, &mut child, spawn, commands, events, drain_wait);
    if let Err(error) = &result {
        audio.abort(&error.to_string());
    }
    drop(child);
    let mut cleanup_error = None;
    while !audio.joins_confirmed() {
        match audio.poll_join() {
            Poll::Pending => thread::sleep(POLL),
            Poll::Ready(result) => {
                if let Err(error) = result {
                    cleanup_error = Some(error);
                }
                // A ready receipt implies joins; never accept a false cleanup.
                if !audio.joins_confirmed() {
                    thread::sleep(POLL);
                }
            }
        }
    }
    if let Some(cleanup) = cleanup_error {
        return match result {
            Ok(_) => Err(cleanup),
            Err(primary) => Err(io::Error::new(
                primary.kind(),
                format!("{primary}; audio cleanup: {cleanup}"),
            )),
        };
    }
    result
}

/// Opt-in recording worker; the legacy UI path is intentionally unchanged.
/// The exact endpoint identity must come from explicit operator selection.
/// Nonzero gain and pause remain unsupported until timeline/gain acceptance.
#[cfg(windows)]
pub fn start_native_loopback_recording(
    capabilities: FfmpegCapabilities,
    request: RecordingRequest,
    explicitly_authorized: bool,
) -> io::Result<RecordingControl> {
    use flash_shot_infra_windows::audio_session::{
        audio_pipeline::AudioPipeline, capture_worker::CaptureWorkerConfig,
    };
    let endpoint = validate_native_request(&request, explicitly_authorized)?;
    launch_native_worker(
        capabilities,
        request,
        move || {
            let config = CaptureWorkerConfig::new(256, 2, START_WAIT, Duration::from_secs(2))?;
            AudioPipeline::spawn_loopback(endpoint, true, config)
        },
        build_native_command,
    )
}

// Private injection point for a device-free media fixture. Production uses
// exactly the authorized endpoint and unmodified command builder above.
#[cfg(windows)]
fn launch_native_worker<A: AudioSide>(
    capabilities: FfmpegCapabilities,
    mut request: RecordingRequest,
    create_audio: impl FnOnce() -> io::Result<A> + Send + 'static,
    build_command: impl FnOnce(
        &FfmpegCapabilities,
        &RecordingRequest,
        NativeInput,
    ) -> io::Result<FfmpegCommand>
    + Send
    + 'static,
) -> io::Result<RecordingControl> {
    let output = request.output.clone();
    let staging = staging_recording_output_path(&output);
    request.output = staging.clone();
    let target = request.target.clone();
    let commands = Arc::new(RecordingCommands {
        pause_supported: false,
        ..RecordingCommands::new()
    });
    let (events, event_rx) = async_channel::bounded(32);
    let worker_commands = Arc::clone(&commands);
    let worker = thread::Builder::new()
        .name("flash-shot-native-audio-recording".into())
        .spawn(move || {
            let lifecycle = RecordingWorkerLifecycle {
                commands: Arc::clone(&worker_commands),
                staging: staging.clone(),
                reported: false,
            };
            let completion = record_native(
                output,
                &staging,
                &worker_commands,
                &events,
                |input| build_command(&capabilities, &request, input),
                create_audio,
            );
            let _ = events.try_send(completion_event(&completion));
            lifecycle.finish(completion);
        })?;
    Ok(RecordingControl {
        commands,
        events: event_rx,
        target,
        worker: Arc::new(Mutex::new(Some(worker))),
    })
}

#[cfg(windows)]
fn record_native<A: AudioSide>(
    output: PathBuf,
    staging: &Path,
    commands: &RecordingCommands,
    events: &async_channel::Sender<RecordingEvent>,
    build_command: impl FnOnce(NativeInput) -> io::Result<FfmpegCommand>,
    create_audio: impl FnOnce() -> io::Result<A>,
) -> RecordingCompletion {
    if commands.stop_requested() {
        return abandon_recording(staging, cancelled().to_string());
    }
    let mut audio = match create_audio() {
        Ok(a) => a,
        Err(error) => return abandon_recording(staging, error.to_string()),
    };
    let resources = Arc::new(AtomicBool::new(true));
    let result = execute_session(
        &mut audio,
        |input| {
            let command = build_command(input)?;
            RecordingProcess::start_tracked(command, Arc::clone(&resources))
        },
        commands,
        events,
        DRAIN_WAIT,
    );
    if !resources.load(Ordering::Acquire) {
        let error = result
            .err()
            .map_or_else(|| "process resources unconfirmed".into(), |e| e.to_string());
        return abandon_after_resources(staging, error, &resources);
    }
    let evidence = match result {
        Ok(evidence) => evidence,
        Err(error) => return abandon_recording(staging, error.to_string()),
    };
    if let Err(error) = std::fs::metadata(staging)
        .and_then(|m| {
            if m.is_file() && m.len() > 0 {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "native recording staging empty",
                ))
            }
        })
        .and_then(|_| publish_recording_output(staging, &output))
    {
        return abandon_recording(
            staging,
            format!("could not finalize native recording: {error}"),
        );
    }
    *commands
        .native_audio_evidence
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(evidence);
    RecordingCompletion::Published { output }
}

// This checks the partial order of worker observations. First video progress
// may become visible only during drain or finalization; do not require it
// to precede stop for every successful session.
#[cfg(test)]
fn phase_order_is_valid(phase: NativeRecordingPhaseEvidence) -> bool {
    let sequence = [
        phase.input_prepared,
        phase.child_spawned,
        phase.audio_started,
        phase.started_event_sent,
        phase.stop_observed,
        phase.audio_stop_request_returned,
        phase.audio_join_confirmed,
        phase.final_progress_observed,
    ];
    sequence.windows(2).all(|pair| pair[0] <= pair[1])
        && phase.started_event_sent <= phase.first_video_progress_observed
        && phase.first_video_progress_observed <= phase.final_progress_observed
        && phase.audio_stop_request_returned <= phase.child_exit_confirmed
        && phase.child_exit_confirmed <= phase.final_progress_observed
        && phase.graceful_stop_started.is_none()
}

#[cfg(all(test, feature = "dev-tools", windows))]
#[path = "native_audio/real_media.rs"]
mod real_media;

#[cfg(test)]
mod tests {
    use super::*;
    use flash_shot_infra_windows::audio_pcm::PcmEncoding;
    type Trace = Arc<Mutex<Vec<&'static str>>>;

    fn format(encoding: PcmEncoding, channels: u16) -> LoopbackPcmFormat {
        let tag: u16 = if encoding == PcmEncoding::Float32 {
            3
        } else {
            1
        };
        let align = channels * encoding.bytes_per_sample();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&48_000_u32.to_le_bytes());
        bytes.extend_from_slice(&(48_000_u32 * u32::from(align)).to_le_bytes());
        bytes.extend_from_slice(&align.to_le_bytes());
        bytes.extend_from_slice(&(encoding.bytes_per_sample() * 8).to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        LoopbackPcmFormat::parse_wave_format(&bytes).unwrap()
    }

    fn request() -> RecordingRequest {
        RecordingRequest {
            target: RecordingTarget::Region {
                bounds: PhysicalRect {
                    left: 0,
                    top: 0,
                    right: 640,
                    bottom: 360,
                },
            },
            audio: Some(AudioSource::SystemAudio {
                device: "opaque-render-id".into(),
            }),
            audio_gain_db: 0,
            frame_rate: 30,
            output: PathBuf::from("fixture.mp4"),
        }
    }
    fn caps() -> FfmpegCapabilities {
        FfmpegCapabilities {
            executable: PathBuf::from("ffmpeg"),
            version: "test".into(),
            input_formats: ["gdigrab", "s16le", "s24le", "s32le", "f32le"]
                .map(str::to_owned)
                .into(),
        }
    }
    fn input() -> NativeInput {
        NativeInput {
            name: "fixture-pipe".into(),
            format: format(PcmEncoding::Signed16, 1),
        }
    }

    #[test]
    fn s2b_native_recording_command_exact_pcm_and_explicit_mapping() {
        let caps = caps();
        for encoding in [
            PcmEncoding::Signed16,
            PcmEncoding::Signed24,
            PcmEncoding::Signed32,
            PcmEncoding::Float32,
        ] {
            for channels in [1, 2] {
                let f = format(encoding, channels);
                let command = build_native_command(
                    &caps,
                    &request(),
                    NativeInput {
                        name: r"\\.\pipe\flash-shot-fixture".into(),
                        format: f,
                    },
                )
                .unwrap();
                assert!(command.arguments.windows(8).any(|a| {
                    a == [
                        "-f",
                        encoding.ffmpeg_raw_format(),
                        "-ar",
                        "48000",
                        "-ac",
                        &channels.to_string(),
                        "-i",
                        r"\\.\pipe\flash-shot-fixture",
                    ]
                    .map(OsString::from)
                }));
                assert!(
                    command
                        .arguments
                        .windows(4)
                        .any(|a| a == ["-map", "0:v:0", "-map", "1:a:0"].map(OsString::from))
                );
                assert!(
                    command
                        .arguments
                        .windows(2)
                        .any(|a| a == ["-c:a", "aac"].map(OsString::from))
                );
                assert!(command.arguments.windows(4).any(|a| {
                    a == ["-tune", "zerolatency", "-shortest", "-nostdin"].map(OsString::from)
                }));
                assert!(
                    !command
                        .arguments
                        .iter()
                        .any(|a| a == "wasapi" || a == "-af" || a == "-thread_queue_size")
                );
            }
        }
        let mut silent = request();
        silent.audio = None;
        let legacy = build_recording_command(&caps, &silent).unwrap();
        assert!(!legacy.arguments.iter().any(|a| {
            a == "-tune" || a == "zerolatency" || a == "-shortest" || a == "-nostdin"
        }));
        let mut unsupported = caps;
        unsupported.input_formats.retain(|v| v != "s16le");
        assert_eq!(
            build_native_command(&unsupported, &request(), input())
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    fn s2b_native_recording_authorization_and_pause_gain_gate() {
        let mut r = request();
        assert_eq!(
            validate_native_request(&r, false).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            validate_native_request(&r, true).unwrap(),
            "opaque-render-id"
        );
        r.audio = Some(AudioSource::SystemAudio {
            device: "default".into(),
        });
        assert!(validate_native_request(&r, true).is_err());
        r = request();
        r.audio_gain_db = 1;
        assert!(validate_native_request(&r, true).is_err());
        r.audio = None;
        assert!(validate_native_request(&r, true).is_err());
        let commands = RecordingCommands {
            pause_supported: false,
            ..RecordingCommands::new()
        };
        assert_eq!(
            commands.set_paused(true).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert!(commands.take_pause_request().is_none());
        assert!(RecordingCommands::new().set_paused(true).is_ok());
    }

    #[derive(Default)]
    struct Audio {
        trace: Trace,
        prepare_fail: bool,
        start_fail: bool,
        active_fail: bool,
        drain_fail: bool,
        stall: bool,
        aborted: bool,
        joined: bool,
        pending: usize,
        early_video_progress: bool,
        join_marker: Option<PathBuf>,
    }
    impl Audio {
        fn mark(&self, event: &'static str) {
            self.trace.lock().unwrap().push(event);
        }
    }
    impl AudioSide for Audio {
        fn prepare(&mut self) -> io::Result<NativeInput> {
            self.mark("prepare");
            if self.prepare_fail {
                Err(io::Error::other("prepare failed"))
            } else {
                Ok(input())
            }
        }
        fn start(&mut self) -> io::Result<()> {
            self.mark("start");
            if self.start_fail {
                Err(io::Error::other("start failed"))
            } else {
                Ok(())
            }
        }
        fn check_active(&mut self) -> io::Result<()> {
            if self.active_fail {
                Err(io::Error::other("capture failed"))
            } else {
                Ok(())
            }
        }
        fn request_stop(&mut self) -> io::Result<()> {
            self.mark("audio-stop");
            Ok(())
        }
        fn poll_join(&mut self) -> Poll<io::Result<PcmReceipt>> {
            if (!self.aborted && self.stall) || self.pending > 0 {
                self.pending = self.pending.saturating_sub(1);
                self.mark("pending");
                return Poll::Pending;
            }
            self.joined = true;
            self.mark("join");
            if let Some(marker) = &self.join_marker {
                std::fs::write(marker, b"joined").unwrap();
            }
            Poll::Ready(if self.aborted || self.drain_fail {
                Err(io::Error::other("audio failed"))
            } else {
                Ok(PcmReceipt {
                    packets: 2,
                    frames: 960,
                    bytes: 1920,
                    timeline: PcmTimelineEvidence {
                        sample_rate_hz: 48_000,
                        unpositioned_packets: 1,
                        positioned_packets: 1,
                        first_position: Some(
                            flash_shot_infra_windows::audio_session::LoopbackPacketPosition {
                                device_frames: 40,
                                qpc_100ns: 100_000,
                            },
                        ),
                        last_position: Some(
                            flash_shot_infra_windows::audio_session::LoopbackPacketPosition {
                                device_frames: 40,
                                qpc_100ns: 100_000,
                            },
                        ),
                        last_end_device_frame: Some(520),
                        ..PcmTimelineEvidence::default()
                    },
                })
            })
        }
        fn abort(&mut self, _: &str) {
            self.aborted = true;
            self.mark("abort");
        }
        fn joins_confirmed(&self) -> bool {
            self.joined
        }
    }

    struct ChildMock<'a> {
        trace: Trace,
        commands: &'a RecordingCommands,
        polls: usize,
        exit_at: usize,
        fail_exit: bool,
        missing_progress: bool,
        early_video_progress: bool,
    }
    impl ChildSide for ChildMock<'_> {
        fn exited(&mut self) -> io::Result<bool> {
            self.polls += 1;
            self.trace.lock().unwrap().push("child-poll");
            if self.polls == 3 {
                self.commands.request_stop().unwrap();
            }
            if self.fail_exit && self.polls >= 4 {
                return Err(io::Error::other("child exit failed"));
            }
            Ok(self.polls == self.exit_at)
        }
        fn snapshot(&self) -> io::Result<RecordingProgress> {
            Ok(if (self.polls == self.exit_at) && !self.missing_progress {
                RecordingProgress {
                    frame: Some(1),
                    finished: true,
                    output_time_us: Some(1),
                }
            } else if self.early_video_progress && self.polls >= 3 {
                RecordingProgress {
                    frame: Some(1),
                    finished: false,
                    output_time_us: Some(1),
                }
            } else {
                RecordingProgress::default()
            })
        }
    }
    impl Drop for ChildMock<'_> {
        fn drop(&mut self) {
            self.trace.lock().unwrap().push("child-drop");
        }
    }
    fn run_mock(
        audio: &mut Audio,
        exit_at: usize,
        spawn_fail: bool,
        exit_fail: bool,
        missing_progress: bool,
        deadline: Duration,
    ) -> io::Result<NativeAudioRecordingEvidence> {
        let trace = audio.trace.clone();
        let early_video_progress = audio.early_video_progress;
        let commands = RecordingCommands::new();
        let (events, _rx) = async_channel::bounded(8);
        execute_session(
            audio,
            |_| {
                trace.lock().unwrap().push("spawn");
                if spawn_fail {
                    return Err(io::Error::other("spawn failed"));
                }
                Ok(ChildMock {
                    trace,
                    commands: &commands,
                    polls: 0,
                    exit_at,
                    fail_exit: exit_fail,
                    missing_progress,
                    early_video_progress,
                })
            },
            &commands,
            &events,
            deadline,
        )
    }
    const WAIT: Duration = Duration::from_secs(2);

    #[test]
    fn s2b_native_recording_waits_for_eof_and_polls_child_while_draining() {
        let mut a = Audio {
            pending: 2,
            ..Audio::default()
        };
        let evidence = run_mock(&mut a, 7, false, false, false, WAIT).unwrap();
        assert_eq!(
            (
                evidence.pcm_packets,
                evidence.pcm_frames,
                evidence.pcm_bytes
            ),
            (2, 960, 1920)
        );
        assert_eq!(evidence.pcm_timeline.sample_rate_hz, 48_000);
        assert_eq!(evidence.pcm_timeline.unpositioned_packets, 1);
        assert_eq!(
            evidence.pcm_timeline.first_position.unwrap().device_frames,
            40
        );
        assert_eq!(
            evidence.pcm_timeline.first_position.unwrap().qpc_100ns,
            100_000
        );
        assert_eq!(
            evidence.final_progress,
            RecordingProgress {
                frame: Some(1),
                finished: true,
                output_time_us: Some(1)
            }
        );
        assert!(a.joined);
        let trace = a.trace.lock().unwrap();
        assert_eq!(
            *trace,
            [
                "prepare",
                "spawn",
                "child-poll",
                "start",
                "child-poll",
                "child-poll",
                "audio-stop",
                "pending",
                "child-poll",
                "pending",
                "child-poll",
                "join",
                "child-poll",
                "child-poll",
                "child-drop"
            ]
        );
    }

    #[test]
    fn s2b_native_recording_phase_marks_first_progress_before_stop() {
        let mut audio = Audio {
            pending: 2,
            early_video_progress: true,
            ..Audio::default()
        };
        let evidence = run_mock(&mut audio, 6, false, false, false, WAIT).unwrap();
        let phase = evidence.phase_timing;
        assert!(phase_order_is_valid(phase));
        assert!(phase.first_video_progress_observed <= phase.stop_observed);
        assert!(phase.graceful_stop_started.is_none());
        assert_eq!(
            evidence.progress_at_stop,
            RecordingProgress {
                frame: Some(1),
                output_time_us: Some(1),
                finished: false,
            }
        );
        assert!(evidence.final_progress.finished);
    }

    #[test]
    fn s2b_native_recording_phase_allows_late_first_progress_and_natural_exit() {
        for (exit_at, pending) in [(4, 0), (4, 2), (6, 0)] {
            let mut audio = Audio {
                pending,
                ..Audio::default()
            };
            let evidence = run_mock(&mut audio, exit_at, false, false, false, WAIT).unwrap();
            let phase = evidence.phase_timing;
            assert!(phase_order_is_valid(phase));
            assert!(phase.first_video_progress_observed >= phase.child_exit_confirmed);
            assert_eq!(evidence.progress_at_stop, RecordingProgress::default());
            assert!(phase.graceful_stop_started.is_none());
            assert!(evidence.final_progress.finished);
            if pending > 0 {
                assert!(phase.child_exit_confirmed <= phase.audio_join_confirmed);
            }
        }
    }

    #[test]
    fn s2b_native_recording_evidence_requires_published_and_joined_worker() {
        let evidence = run_mock(&mut Audio::default(), 4, false, false, false, WAIT).unwrap();
        let output = PathBuf::from("fixture.mp4");
        let published = RecordingCompletion::Published { output };
        let abandoned = RecordingCompletion::Abandoned {
            message: "fixture failure".into(),
            staging: PathBuf::from("fixture.part"),
            staging_removed: true,
            resources_released: true,
        };
        for (completion, stored, expected) in [
            (published.clone(), Some(evidence), Some(evidence)),
            (published, None, None),           // legacy path
            (abandoned, Some(evidence), None), // never expose failed evidence
        ] {
            let commands = Arc::new(RecordingCommands::new());
            let (_, events) = async_channel::bounded(1);
            let (release, blocked) = std::sync::mpsc::channel();
            let mut control = RecordingControl {
                commands: Arc::clone(&commands),
                events,
                target: request().target,
                worker: Arc::new(Mutex::new(Some(thread::spawn(move || {
                    blocked.recv().unwrap();
                })))),
            };
            assert_eq!(control.native_audio_evidence().unwrap(), None);
            *commands.native_audio_evidence.lock().unwrap() = stored;
            commands.publish_completion(completion.clone());
            assert_eq!(control.native_audio_evidence().unwrap(), None);
            assert_eq!(
                control
                    .wait_for_completion(Duration::ZERO)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::TimedOut
            );
            release.send(()).unwrap();
            assert_eq!(control.wait_for_completion(WAIT).unwrap(), completion);
            assert_eq!(control.native_audio_evidence().unwrap(), expected);
        }
    }

    #[test]
    fn s2b_native_recording_evidence_requires_successful_thread_join() {
        let evidence = run_mock(&mut Audio::default(), 4, false, false, false, WAIT).unwrap();
        let commands = Arc::new(RecordingCommands::new());
        let (_, events) = async_channel::bounded(1);
        let mut control = RecordingControl {
            commands: Arc::clone(&commands),
            events,
            target: request().target,
            worker: Arc::new(Mutex::new(Some(thread::spawn(|| {
                panic!("fixture worker panic")
            })))),
        };
        *commands.native_audio_evidence.lock().unwrap() = Some(evidence);
        commands.publish_completion(RecordingCompletion::Published {
            output: PathBuf::from("fixture.mp4"),
        });
        assert!(control.wait_for_completion(WAIT).is_err());
        assert_eq!(control.native_audio_evidence().unwrap(), None);
    }

    #[test]
    fn s2b_native_recording_prepare_spawn_and_start_fail_cleanup() {
        let mut a = Audio::default();
        let commands = RecordingCommands::new();
        commands.request_stop().unwrap();
        let (events, _rx) = async_channel::bounded(8);
        assert!(
            execute_session::<ChildMock<'_>>(
                &mut a,
                |_| panic!("unexpected spawn"),
                &commands,
                &events,
                WAIT
            )
            .is_err()
        );
        assert!(a.joined && a.aborted);
        assert_eq!(*a.trace.lock().unwrap(), ["abort", "join"]);
        for (prepare_fail, spawn_fail, start_fail) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut a = Audio {
                prepare_fail,
                start_fail,
                ..Audio::default()
            };
            assert!(run_mock(&mut a, 0, spawn_fail, false, false, WAIT).is_err());
            assert!(a.joined && a.aborted);
            let trace = a.trace.lock().unwrap();
            assert_eq!(trace.contains(&"start"), start_fail);
            if start_fail {
                assert!(
                    trace.iter().position(|e| *e == "child-drop").unwrap()
                        < trace.iter().position(|e| *e == "join").unwrap()
                );
            }
        }
    }

    #[test]
    fn s2c_start_failure_retains_concurrent_child_exit_error() {
        struct ExitsDuringStart(bool);
        impl ChildSide for ExitsDuringStart {
            fn exited(&mut self) -> io::Result<bool> {
                if std::mem::replace(&mut self.0, true) {
                    Err(io::Error::other("FFmpeg exited with fixture diagnostic"))
                } else {
                    Ok(false)
                }
            }
            fn snapshot(&self) -> io::Result<RecordingProgress> {
                Ok(RecordingProgress::default())
            }
        }
        let mut audio = Audio {
            start_fail: true,
            ..Audio::default()
        };
        let commands = RecordingCommands::new();
        let (events, rx) = async_channel::bounded(8);
        let error = execute_session(
            &mut audio,
            |_| Ok(ExitsDuringStart(false)),
            &commands,
            &events,
            WAIT,
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("start failed"), "{message}");
        assert!(
            message.contains("FFmpeg exited with fixture diagnostic"),
            "{message}"
        );
        assert!(audio.joined && audio.aborted);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn s2b_native_recording_early_child_or_audio_failure_cannot_succeed() {
        for (exit, active_fail) in [(1, false), (2, false), (3, false), (0, true)] {
            let mut a = Audio {
                active_fail,
                pending: 1,
                ..Audio::default()
            };
            assert!(run_mock(&mut a, exit, false, false, false, WAIT).is_err());
            assert!(a.joined && a.aborted);
        }
    }

    #[test]
    fn s2b_native_recording_drain_timeout_cleanup_and_finalization_failures() {
        let mut a = Audio {
            stall: true,
            pending: 2,
            ..Audio::default()
        };
        assert_eq!(
            run_mock(&mut a, 0, false, false, false, Duration::ZERO)
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(a.joined && a.aborted);
        let trace = a.trace.lock().unwrap();
        assert!(
            trace.iter().position(|e| *e == "child-drop").unwrap()
                < trace.iter().position(|e| *e == "join").unwrap()
        );
        drop(trace);
        for (drain_fail, exit_fail, missing_progress) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut a = Audio {
                drain_fail,
                ..Audio::default()
            };
            assert!(run_mock(&mut a, 4, false, exit_fail, missing_progress, WAIT).is_err());
            assert!(a.joined);
            assert!(a.aborted);
        }
    }

    #[test]
    fn s2b_native_recording_eof_timeout_and_failed_receipt_after_exit_are_rejected() {
        let mut stalled = Audio::default();
        assert_eq!(
            run_mock(
                &mut stalled,
                0,
                false,
                false,
                false,
                Duration::from_millis(50)
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(stalled.aborted && stalled.joined);
        let mut failed = Audio {
            pending: 2,
            drain_fail: true,
            ..Audio::default()
        };
        assert!(run_mock(&mut failed, 4, false, false, false, WAIT).is_err());
        assert!(failed.aborted && failed.joined);
    }

    // A self-hosted child avoids shell startup, argument quoting and execution
    // policy differences. The child never reads stdin; its only successful
    // exit is after observing the audio-join marker.
    const JOIN_MARKER_ENV: &str = "FLASH_SHOT_NATIVE_EOF_CHILD_JOIN_MARKER";

    #[test]
    fn s2b_native_recording_eof_child_fixture() {
        let Some(marker) = std::env::var_os(JOIN_MARKER_ENV) else {
            return;
        };
        let marker = PathBuf::from(marker);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if std::fs::read(&marker).is_ok_and(|bytes| bytes == b"joined") {
                break;
            }
            assert!(Instant::now() < deadline, "audio join marker not observed");
            thread::sleep(POLL);
        }
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(b"\nframe=1\nprogress=end\n").unwrap();
        stdout.flush().unwrap();
        std::process::exit(0);
    }

    #[test]
    fn s2b_native_recording_real_process_adapter_reaps_after_audio_join() {
        let commands = RecordingCommands::new();
        let (tx, rx) = async_channel::bounded(8);
        struct Marker(PathBuf);
        impl Drop for Marker {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let marker = Marker(
            std::env::temp_dir().join(format!("flash-shot-native-eof-{}", uuid::Uuid::now_v7())),
        );
        let mut a = Audio {
            pending: 2,
            join_marker: Some(marker.0.clone()),
            ..Audio::default()
        };
        let resources = Arc::new(AtomicBool::new(true));
        thread::scope(|scope| {
            scope.spawn(|| {
                let started = Instant::now();
                loop {
                    match rx.try_recv() {
                        Ok(RecordingEvent::Started) => break,
                        Ok(_) => panic!("unexpected pre-start event"),
                        Err(_) if started.elapsed() < WAIT => thread::sleep(POLL),
                        Err(_) => panic!("recording worker did not publish Started"),
                    }
                }
                commands.request_stop().unwrap();
            });
            execute_session(
                &mut a,
                |_| {
                    let mut cmd = Command::new(std::env::current_exe()?);
                    cmd.args([
                        "--exact",
                        "recording::native_audio::tests::s2b_native_recording_eof_child_fixture",
                        "--nocapture",
                    ])
                    .env(JOIN_MARKER_ENV, &marker.0);
                    RecordingProcess::start_command(cmd, Arc::clone(&resources))
                },
                &commands,
                &tx,
                Duration::from_secs(5),
            )
            .unwrap();
        });
        assert!(resources.load(Ordering::Acquire));
        assert!(a.joined);
        assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(
            |event| matches!(event, RecordingEvent::Progress(p) if p.finished && p.frame == Some(1))
        ));
    }
}
