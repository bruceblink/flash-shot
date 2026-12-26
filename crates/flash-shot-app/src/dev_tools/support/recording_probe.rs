//! Shared FFprobe validation used by native recording acceptance modules.

use std::{
    ffi::OsString,
    io,
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;

#[cfg(test)]
mod stream_timing;
#[cfg(all(test, windows))]
pub(crate) use stream_timing::probe_audio_media_with_timing;

pub(crate) const FFPROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Deserialize)]
struct ProbeOutput {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct MediaMetadata {
    pub(crate) codec_name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) duration_seconds: f64,
}

#[derive(Debug, PartialEq)]
pub(crate) struct AudioMediaMetadata {
    pub(crate) video: MediaMetadata,
    pub(crate) sample_rate: u32,
    pub(crate) channels: u32,
    pub(crate) audio_duration_seconds: f64,
}

/// Verifies a finalized silent recording using the FFprobe installed beside FFmpeg.
/// Inspect every stream: selecting only video would hide unexpected audio or extra streams.
pub(crate) fn probe_media(ffmpeg: &Path, output: &Path) -> io::Result<MediaMetadata> {
    parse_media_probe(&probe_recording_json(ffmpeg, output)?)
}

/// An audio-enabled acceptance must contain exactly one video and one AAC stream.
pub(crate) fn probe_audio_media(ffmpeg: &Path, output: &Path) -> io::Result<AudioMediaMetadata> {
    parse_audio_media_probe(&probe_recording_json(ffmpeg, output)?)
}

fn probe_recording_json(ffmpeg: &Path, output: &Path) -> io::Result<Vec<u8>> {
    probe_recording_json_with_arguments(ffmpeg, silent_media_probe_arguments(output))
}

fn probe_recording_json_with_arguments(
    ffmpeg: &Path,
    arguments: Vec<OsString>,
) -> io::Result<Vec<u8>> {
    let ffprobe = ffmpeg.with_file_name(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    let result = run_ffprobe(&ffprobe, arguments)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "FFprobe rejected the recording: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    Ok(result.stdout)
}

fn run_ffprobe(ffprobe: &Path, arguments: Vec<OsString>) -> io::Result<Output> {
    let mut child = Command::new(ffprobe)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    wait_for_ffprobe_child(&mut child, FFPROBE_TIMEOUT)?;
    child.wait_with_output()
}

fn silent_media_probe_arguments(output: &Path) -> Vec<OsString> {
    let mut arguments = [
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name,width,height,sample_rate,channels,duration:format=duration",
        "-of",
        "json",
    ]
    .map(OsString::from)
    .to_vec();
    arguments.push(output.as_os_str().to_owned());
    arguments
}

/// Fully decodes both expected streams without creating another media artifact.
/// Successful decoding is not evidence of an audible signal or gain accuracy.
pub(crate) fn decode_audio_video(ffmpeg: &Path, input: &Path) -> io::Result<()> {
    let arguments = ["-hide_banner", "-v", "error", "-xerror", "-nostdin", "-i"]
        .map(OsString::from)
        .into_iter()
        .chain([input.as_os_str().to_owned()])
        .chain(["-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"].map(OsString::from));
    let mut child = Command::new(ffmpeg)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    wait_for_child(
        &mut child,
        Duration::from_secs(30),
        "FFmpeg full audio/video decode",
    )?;
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "FFmpeg rejected full audio/video decode: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    Ok(())
}

/// Decodes one bounded video frame into PNG for native recording content verification.
#[cfg(windows)]
pub(crate) fn extract_video_frame(
    ffmpeg: &Path,
    input: &Path,
    timestamp_seconds: f64,
    output: &Path,
) -> io::Result<()> {
    let arguments = video_frame_arguments(input, timestamp_seconds, output)?;
    let mut child = Command::new(ffmpeg)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    wait_for_child(&mut child, FFPROBE_TIMEOUT, "FFmpeg frame extraction")?;
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "FFmpeg could not extract a recording frame: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    if !output.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "FFmpeg reported success without writing the extracted frame",
        ));
    }
    Ok(())
}

/// Decodes a low-rate PNG timeline so dynamic recording phases can be matched in order.
#[cfg(windows)]
pub(crate) fn extract_video_frame_series(
    ffmpeg: &Path,
    input: &Path,
    frames_per_second: u16,
    output_pattern: &Path,
) -> io::Result<()> {
    let arguments = video_frame_series_arguments(input, frames_per_second, output_pattern)?;
    let mut child = Command::new(ffmpeg)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    wait_for_child(
        &mut child,
        FFPROBE_TIMEOUT,
        "FFmpeg frame timeline extraction",
    )?;
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "FFmpeg could not extract the recording timeline: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    Ok(())
}

/// Builds the bounded timeline command independently for focused argument tests.
#[cfg(any(windows, test))]
pub(crate) fn video_frame_series_arguments(
    input: &Path,
    frames_per_second: u16,
    output_pattern: &Path,
) -> io::Result<Vec<OsString>> {
    if !(1..=30).contains(&frames_per_second) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording timeline rate must be between 1 and 30 frames per second",
        ));
    }
    Ok(vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-i"),
        input.as_os_str().to_owned(),
        OsString::from("-map"),
        OsString::from("0:v:0"),
        OsString::from("-vf"),
        OsString::from(format!("fps={frames_per_second}:start_time=0:round=near")),
        OsString::from("-an"),
        OsString::from("-c:v"),
        OsString::from("png"),
        OsString::from("-start_number"),
        OsString::from("0"),
        OsString::from("-y"),
        output_pattern.as_os_str().to_owned(),
    ])
}

/// Builds the one-frame decode contract separately so tests do not need to launch FFmpeg.
#[cfg(any(windows, test))]
pub(crate) fn video_frame_arguments(
    input: &Path,
    timestamp_seconds: f64,
    output: &Path,
) -> io::Result<Vec<OsString>> {
    if !timestamp_seconds.is_finite() || timestamp_seconds < 0.0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "video frame timestamp must be finite and non-negative",
        ));
    }
    Ok(vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-ss"),
        OsString::from(format!("{timestamp_seconds:.6}")),
        OsString::from("-i"),
        input.as_os_str().to_owned(),
        OsString::from("-map"),
        OsString::from("0:v:0"),
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-an"),
        OsString::from("-c:v"),
        OsString::from("png"),
        OsString::from("-y"),
        output.as_os_str().to_owned(),
    ])
}

/// Polls FFprobe until it exits; a stuck metadata check is terminated and reaped.
pub(crate) fn wait_for_ffprobe_child(child: &mut Child, timeout: Duration) -> io::Result<()> {
    wait_for_child(child, timeout, "FFprobe")
}

/// Polls one probe process until exit and always reaps it after timeout or I/O failure.
fn wait_for_child(child: &mut Child, timeout: Duration, label: &str) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "{label} exceeded {} ms and was terminated",
                        timeout.as_millis()
                    ),
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
    }
}

/// Parses and validates the small FFprobe JSON contract written into acceptance reports.
pub(crate) fn parse_media_probe(stdout: &[u8]) -> io::Result<MediaMetadata> {
    let probe: ProbeOutput = serde_json::from_slice(stdout).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid FFprobe JSON: {error}"),
        )
    })?;
    let [stream] = probe.streams.as_slice() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "silent recording must contain exactly one stream",
        ));
    };
    if stream.codec_type.as_deref() != Some("video") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "silent recording must contain only a video stream",
        ));
    }
    video_metadata(stream, probe.format.as_ref())
}

fn parse_audio_media_probe(stdout: &[u8]) -> io::Result<AudioMediaMetadata> {
    let probe: ProbeOutput = serde_json::from_slice(stdout).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid FFprobe JSON: {error}"),
        )
    })?;
    let [first, second] = probe.streams.as_slice() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "audio recording must contain exactly two streams",
        ));
    };
    let (video, audio) = match (first.codec_type.as_deref(), second.codec_type.as_deref()) {
        (Some("video"), Some("audio")) => (first, second),
        (Some("audio"), Some("video")) => (second, first),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "audio recording must contain exactly one video and one audio stream",
            ));
        }
    };
    if video.codec_name.as_deref() != Some("h264") || audio.codec_name.as_deref() != Some("aac") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "audio recording must contain H.264 video and AAC audio",
        ));
    }
    let sample_rate = audio
        .sample_rate
        .as_deref()
        .and_then(|rate| rate.parse::<u32>().ok())
        .filter(|rate| *rate > 0)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "FFprobe reported no valid audio sample rate",
            )
        })?;
    let channels = audio
        .channels
        .filter(|channels| *channels > 0)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "FFprobe reported no valid audio channel count",
            )
        })?;
    let audio_duration_seconds = positive_duration(audio.duration.as_deref(), "audio stream")?;
    Ok(AudioMediaMetadata {
        video: video_metadata(video, probe.format.as_ref())?,
        sample_rate,
        channels,
        audio_duration_seconds,
    })
}

fn video_metadata(stream: &ProbeStream, format: Option<&ProbeFormat>) -> io::Result<MediaMetadata> {
    let codec_name = stream
        .codec_name
        .as_ref()
        .filter(|codec| !codec.trim().is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "FFprobe reported no codec"))?;
    let width = stream.width.filter(|width| *width > 0).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "FFprobe reported no video width",
        )
    })?;
    let height = stream.height.filter(|height| *height > 0).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "FFprobe reported no video height",
        )
    })?;
    let duration = positive_duration(
        format.and_then(|format| format.duration.as_deref()),
        "recording",
    )?;
    Ok(MediaMetadata {
        codec_name: codec_name.to_owned(),
        width,
        height,
        duration_seconds: duration,
    })
}

fn positive_duration(value: Option<&str>, label: &str) -> io::Result<f64> {
    let duration = value
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("FFprobe reported no positive {label} duration"),
            )
        })?;
    Ok(duration)
}

#[cfg(test)]
mod tests {
    use super::{
        parse_audio_media_probe, parse_media_probe, silent_media_probe_arguments,
        video_frame_arguments, video_frame_series_arguments,
    };
    use std::{ffi::OsString, path::Path};

    #[test]
    fn s2b_silent_probe_inspects_all_streams_and_rejects_unexpected_audio() {
        assert_eq!(
            silent_media_probe_arguments(Path::new("recording.mp4")),
            [
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,codec_name,width,height,sample_rate,channels,duration:format=duration",
                "-of",
                "json",
                "recording.mp4",
            ]
            .map(OsString::from)
        );
        let video =
            serde_json::json!({"codec_type":"video","codec_name":"h264","width":640,"height":360});
        let audio = serde_json::json!({"codec_type":"audio","codec_name":"aac"});
        let unknown = serde_json::json!({"codec_name":"h264","width":640,"height":360});
        let probe = |streams: Vec<serde_json::Value>| {
            parse_media_probe(
                &serde_json::to_vec(&serde_json::json!({
                    "streams": streams, "format": {"duration":"2.4"}
                }))
                .unwrap(),
            )
        };
        assert!(probe(vec![video.clone()]).is_ok());
        for streams in [
            vec![],
            vec![audio.clone()],
            vec![unknown],
            vec![video.clone(), audio.clone()],
            vec![audio, video.clone()],
            vec![video.clone(), video],
        ] {
            assert!(probe(streams).is_err());
        }
    }

    #[test]
    fn s2b_audio_probe_requires_exactly_one_valid_aac_track() {
        let video =
            serde_json::json!({"codec_type":"video","codec_name":"h264","width":640,"height":360});
        let audio = serde_json::json!({"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2,"duration":"2.35"});
        let probe = |streams: Vec<serde_json::Value>| {
            parse_audio_media_probe(
                &serde_json::to_vec(
                    &serde_json::json!({"streams":streams,"format":{"duration":"2.4"}}),
                )
                .unwrap(),
            )
        };
        for streams in [
            vec![video.clone(), audio.clone()],
            vec![audio.clone(), video.clone()],
        ] {
            let valid = probe(streams).unwrap();
            assert_eq!(
                (
                    valid.video.width,
                    valid.video.height,
                    valid.sample_rate,
                    valid.channels
                ),
                (640, 360, 48000, 2)
            );
            assert_eq!(valid.audio_duration_seconds, 2.35);
        }
        for streams in [
            vec![video.clone()],
            vec![audio.clone()],
            vec![video.clone(), audio.clone(), audio.clone()],
            vec![video.clone(), video.clone()],
            vec![
                video.clone(),
                serde_json::json!({"codec_type":"subtitle","codec_name":"mov_text"}),
            ],
            vec![
                video.clone(),
                serde_json::json!({"codec_type":"audio","codec_name":"mp3","sample_rate":"48000","channels":2,"duration":"2.35"}),
            ],
            vec![
                video.clone(),
                serde_json::json!({"codec_type":"audio","codec_name":"aac","sample_rate":"0","channels":2,"duration":"2.35"}),
            ],
            vec![
                video.clone(),
                serde_json::json!({"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":0,"duration":"2.35"}),
            ],
            vec![
                video.clone(),
                serde_json::json!({"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2,"duration":"0"}),
            ],
            vec![
                video,
                serde_json::json!({"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}),
            ],
        ] {
            assert!(probe(streams).is_err());
        }
    }

    /// Real tools, synthetic files only. No capture input is opened.
    #[test]
    fn s2b_real_audio_media_verifier_when_requested() {
        let Some(root) = std::env::var_os("FLASH_SHOT_S2B_AUDIO_MEDIA_ROOT") else {
            return;
        };
        let root = std::path::PathBuf::from(root);
        let exe = std::path::PathBuf::from(
            std::env::var_os("FLASH_SHOT_FFMPEG").expect("explicit FFmpeg"),
        );
        assert!(exe.is_file());
        std::fs::create_dir(&root).unwrap();
        let positive = root.join("synthetic-aac.mp4");
        let negative = root.join("synthetic-silent.mp4");
        for (path, with_audio) in [(&positive, true), (&negative, false)] {
            let mut command = std::process::Command::new(&exe);
            command.args([
                "-hide_banner",
                "-v",
                "error",
                "-nostdin",
                "-n",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:r=10",
            ]);
            if with_audio {
                command.args([
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=1000:sample_rate=48000",
                    "-c:a",
                    "aac",
                ]);
            }
            command
                .args(["-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
                .arg(path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped());
            let mut child = command.spawn().unwrap();
            super::wait_for_child(
                &mut child,
                std::time::Duration::from_secs(30),
                "synthetic media generation",
            )
            .unwrap();
            let result = child.wait_with_output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        let (verified, timing) =
            super::stream_timing::probe_audio_media_with_timing(&exe, &positive).unwrap();
        assert!((timing.video.duration_seconds() - 1.0).abs() <= 1e-6);
        assert!((timing.audio.duration_seconds() - 1.0).abs() <= 1e-6);
        assert_eq!(verified.video.codec_name, "h264");
        assert_eq!(
            (
                verified.video.width,
                verified.video.height,
                verified.sample_rate,
                verified.channels
            ),
            (64, 64, 48000, 1)
        );
        super::decode_audio_video(&exe, &positive).unwrap();
        assert!(super::probe_media(&exe, &positive).is_err());
        assert!(super::probe_audio_media(&exe, &negative).is_err());
        assert!(super::decode_audio_video(&exe, &negative).is_err());
        super::probe_media(&exe, &negative).unwrap();
        let report = serde_json::json!({
            "schema_version": 1, "source": "lavfi_synthetic", "physical_capture_performed": false,
            "audio_sample_rate": verified.sample_rate, "audio_channels": verified.channels,
            "audio_duration_seconds": verified.audio_duration_seconds, "full_decode": true,
            "silent_rejected_by_audio_gate": true, "aac_rejected_by_silent_gate": true,
        });
        std::fs::write(
            root.join("report.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        println!(
            "S2B_AUDIO_MEDIA_VERIFIER_PASS synthetic=true full_decode=true physical_capture=false"
        );
    }

    /// Actual FFmpeg raw PCM -> WAV -> raw PCM lossless roundtrip. All audio
    /// bytes are deterministic fixture data; no WASAPI or live transport is used.
    #[test]
    fn s2b_real_pcm_roundtrip_when_requested() {
        use flash_shot_infra_windows::audio_pcm::{
            LoopbackPcmFormat, LoopbackPcmPacket, PACKET_SILENT, PcmEncoding,
        };
        use sha2::{Digest, Sha256};
        let Some(root) = std::env::var_os("FLASH_SHOT_S2B_PCM_EVIDENCE_ROOT") else {
            return;
        };
        let root = std::path::PathBuf::from(root);
        let exe = std::path::PathBuf::from(
            std::env::var_os("FLASH_SHOT_FFMPEG").expect("explicit FFmpeg"),
        );
        assert!(exe.is_file());
        std::fs::create_dir(&root).unwrap();
        let run = |mut command: std::process::Command| {
            command
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped());
            let mut child = command.spawn().unwrap();
            super::wait_for_child(
                &mut child,
                std::time::Duration::from_secs(30),
                "synthetic raw PCM roundtrip",
            )
            .unwrap();
            let result = child.wait_with_output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        let mut cases = Vec::new();
        let rate = 48_000_u32;
        for (encoding, positive, negative) in [
            (PcmEncoding::Signed16, vec![0, 64], vec![0, 192]),
            (PcmEncoding::Signed24, vec![0, 0, 64], vec![0, 0, 192]),
            (PcmEncoding::Signed32, vec![0, 0, 0, 64], vec![0, 0, 0, 192]),
            (PcmEncoding::Float32, vec![0, 0, 0, 63], vec![0, 0, 0, 191]),
        ] {
            for channels in [1_u16, 2] {
                let bits = encoding.bytes_per_sample() * 8;
                let align = channels * encoding.bytes_per_sample();
                let mut wave = Vec::new();
                wave.extend_from_slice(&0xfffe_u16.to_le_bytes());
                wave.extend_from_slice(&channels.to_le_bytes());
                wave.extend_from_slice(&rate.to_le_bytes());
                wave.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
                wave.extend_from_slice(&align.to_le_bytes());
                wave.extend_from_slice(&bits.to_le_bytes());
                wave.extend_from_slice(&22_u16.to_le_bytes());
                wave.extend_from_slice(&bits.to_le_bytes());
                wave.extend_from_slice(&(if channels == 1 { 4_u32 } else { 3_u32 }).to_le_bytes());
                wave.extend_from_slice(&[
                    if encoding == PcmEncoding::Float32 {
                        3
                    } else {
                        1
                    },
                    0,
                    0,
                    0,
                    0,
                    0,
                    16,
                    0,
                    128,
                    0,
                    0,
                    170,
                    0,
                    56,
                    155,
                    113,
                ]);
                let format = LoopbackPcmFormat::parse_wave_format(&wave).unwrap();
                assert_eq!(format.encoding(), encoding);
                let mut signal = Vec::new();
                for frame in 0..120 {
                    for channel in 0..channels {
                        signal.extend_from_slice(if (frame + u32::from(channel)) % 2 == 0 {
                            &positive
                        } else {
                            &negative
                        });
                    }
                }
                let data = LoopbackPcmPacket::from_buffer(format, 120, 0, Some(&signal)).unwrap();
                let silent =
                    LoopbackPcmPacket::from_buffer(format, 60, PACKET_SILENT, None).unwrap();
                let bytes = [data.bytes(), silent.bytes(), data.bytes()].concat();
                let name = format!("{}-{channels}", encoding.ffmpeg_raw_format());
                let input = root.join(format!("{name}.raw"));
                let wav = root.join(format!("{name}.wav"));
                let output = root.join(format!("{name}-roundtrip.raw"));
                std::fs::write(&input, &bytes).unwrap();
                let mut encode = std::process::Command::new(&exe);
                encode
                    .args([
                        "-hide_banner",
                        "-v",
                        "error",
                        "-xerror",
                        "-nostdin",
                        "-n",
                        "-f",
                        encoding.ffmpeg_raw_format(),
                        "-ar",
                        &rate.to_string(),
                        "-ac",
                        &channels.to_string(),
                        "-i",
                    ])
                    .arg(&input)
                    .args([
                        "-map",
                        "0:a:0",
                        "-c:a",
                        encoding.ffmpeg_pcm_codec(),
                        "-f",
                        "wav",
                    ])
                    .arg(&wav);
                run(encode);
                let probed: super::ProbeOutput =
                    serde_json::from_slice(&super::probe_recording_json(&exe, &wav).unwrap())
                        .unwrap();
                let [stream] = probed.streams.as_slice() else {
                    panic!("expected one PCM audio stream");
                };
                assert_eq!(stream.codec_type.as_deref(), Some("audio"));
                assert_eq!(
                    stream.codec_name.as_deref(),
                    Some(encoding.ffmpeg_pcm_codec())
                );
                assert_eq!(
                    stream
                        .sample_rate
                        .as_deref()
                        .unwrap()
                        .parse::<u32>()
                        .unwrap(),
                    rate
                );
                assert_eq!(stream.channels, Some(u32::from(channels)));
                let duration =
                    super::positive_duration(stream.duration.as_deref(), "PCM fixture").unwrap();
                assert!((duration - 300.0 / f64::from(rate)).abs() <= 1e-6);
                let mut decode = std::process::Command::new(&exe);
                decode
                    .args([
                        "-hide_banner",
                        "-v",
                        "error",
                        "-xerror",
                        "-nostdin",
                        "-n",
                        "-i",
                    ])
                    .arg(&wav)
                    .args([
                        "-map",
                        "0:a:0",
                        "-c:a",
                        encoding.ffmpeg_pcm_codec(),
                        "-f",
                        encoding.ffmpeg_raw_format(),
                    ])
                    .arg(&output);
                run(decode);
                let decoded = std::fs::read(&output).unwrap();
                assert_eq!(decoded, bytes, "{name} PCM changed during roundtrip");
                let sha = format!("{:x}", Sha256::digest(&bytes));
                cases.push(serde_json::json!({
                    "name": name, "raw_format": encoding.ffmpeg_raw_format(), "codec": encoding.ffmpeg_pcm_codec(),
                    "sample_rate": rate, "channels": channels, "frames": 300, "silent_frames": 60,
                    "raw_bytes": bytes.len(), "raw_sha256": sha, "roundtrip_sha256": format!("{:x}", Sha256::digest(&decoded)),
                    "wav_sha256": format!("{:x}", Sha256::digest(std::fs::read(&wav).unwrap())),
                    "duration_seconds": duration,
                }));
            }
        }
        let report = serde_json::json!({
            "schema_version": 1, "source": "deterministic_pcm_fixture", "cases": cases,
            "raw_pcm_verified": true, "physical_capture_performed": false,
            "native_loopback_verified": false, "live_transport_verified": false,
        });
        std::fs::write(
            root.join("report.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        println!(
            "S2B_PCM_ROUNDTRIP_PASS cases=8 lossless=true physical_capture=false live_transport=false"
        );
    }

    #[test]
    fn frame_extraction_decodes_one_silent_png_and_overwrites_only_its_target() {
        let arguments =
            video_frame_arguments(Path::new("recording.mp4"), 1.25, Path::new("evidence.png"))
                .unwrap();

        assert_eq!(
            arguments,
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "1.250000",
                "-i",
                "recording.mp4",
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-an",
                "-c:v",
                "png",
                "-y",
                "evidence.png",
            ]
            .map(OsString::from)
        );
        assert!(
            video_frame_arguments(
                Path::new("recording.mp4"),
                f64::NAN,
                Path::new("evidence.png")
            )
            .is_err()
        );
    }

    #[test]
    fn frame_timeline_uses_a_bounded_rate_and_zero_based_output_names() {
        let arguments = video_frame_series_arguments(
            Path::new("recording.mp4"),
            5,
            Path::new("timeline/frame-%05d.png"),
        )
        .unwrap();

        assert_eq!(
            arguments,
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                "recording.mp4",
                "-map",
                "0:v:0",
                "-vf",
                "fps=5:start_time=0:round=near",
                "-an",
                "-c:v",
                "png",
                "-start_number",
                "0",
                "-y",
                "timeline/frame-%05d.png",
            ]
            .map(OsString::from)
        );
        assert!(
            video_frame_series_arguments(Path::new("recording.mp4"), 0, Path::new("frame-%d.png"))
                .is_err()
        );
    }
}
