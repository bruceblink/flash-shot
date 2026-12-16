//! Exact MP4 stream timestamp observations for synthetic native media acceptance.
//! Container duration and FFmpeg global progress cannot substitute for a track.
use super::{AudioMediaMetadata, parse_audio_media_probe, probe_recording_json_with_arguments};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, io, path::Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct StreamTiming {
    pub(crate) time_base_numerator: u32,
    pub(crate) time_base_denominator: u32,
    pub(crate) start_pts: i64,
    pub(crate) duration_ts: i64,
    // Exclusive stream metadata endpoint, not a packet-level observation.
    pub(crate) end_pts: i64,
}

impl StreamTiming {
    fn seconds(self, ticks: i64) -> f64 {
        ticks as f64 * f64::from(self.time_base_numerator) / f64::from(self.time_base_denominator)
    }

    pub(crate) fn start_seconds(self) -> f64 {
        self.seconds(self.start_pts)
    }

    pub(crate) fn duration_seconds(self) -> f64 {
        self.seconds(self.duration_ts)
    }

    pub(crate) fn end_seconds(self) -> f64 {
        self.seconds(self.end_pts)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AudioVideoTiming {
    pub(crate) video: StreamTiming,
    pub(crate) audio: StreamTiming,
}

#[derive(Deserialize)]
struct RawProbe {
    streams: Vec<RawStream>,
}

#[derive(Deserialize)]
struct RawStream {
    codec_type: String,
    time_base: String,
    start_pts: i64,
    duration_ts: i64,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn stream_timing(stream: &RawStream) -> io::Result<StreamTiming> {
    let positive = |s: &str| s.parse::<u32>().ok().filter(|n| *n != 0);
    let (num, den) = stream
        .time_base
        .split_once('/')
        .and_then(|(num, den)| Some((positive(num)?, positive(den)?)))
        .ok_or_else(|| invalid("FFprobe reported an invalid stream time base"))?;
    if stream.duration_ts <= 0 {
        return Err(invalid("FFprobe reported a nonpositive stream duration"));
    }
    let end_pts = stream
        .start_pts
        .checked_add(stream.duration_ts)
        .ok_or_else(|| invalid("FFprobe stream endpoint overflows signed ticks"))?;
    Ok(StreamTiming {
        time_base_numerator: num,
        time_base_denominator: den,
        start_pts: stream.start_pts,
        duration_ts: stream.duration_ts,
        end_pts,
    })
}

fn parse_timing(data: &[u8]) -> io::Result<AudioVideoTiming> {
    let probe: RawProbe = serde_json::from_slice(data)
        .map_err(|error| invalid(format!("invalid FFprobe stream timing: {error}")))?;
    let [first, second] = probe.streams.as_slice() else {
        return Err(invalid("expected exactly two encoded streams"));
    };
    let (video, audio) = match (first.codec_type.as_str(), second.codec_type.as_str()) {
        ("video", "audio") => (first, second),
        ("audio", "video") => (second, first),
        _ => return Err(invalid("expected independent audio and video timing")),
    };
    Ok(AudioVideoTiming {
        video: stream_timing(video)?,
        audio: stream_timing(audio)?,
    })
}

fn timing_probe_arguments(output: &Path) -> Vec<OsString> {
    let mut arguments = [
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name,width,height,sample_rate,channels,duration,time_base,start_pts,duration_ts:format=duration",
        "-of",
        "json",
    ].map(OsString::from).to_vec();
    arguments.push(output.as_os_str().to_owned());
    arguments
}

/// A single FFprobe invocation preserves independent structured track metadata.
/// Strict timing is opt-in; existing silent and legacy audio acceptance remains unchanged.
pub(crate) fn probe_audio_media_with_timing(
    ffmpeg: &Path,
    output: &Path,
) -> io::Result<(AudioMediaMetadata, AudioVideoTiming)> {
    let data = probe_recording_json_with_arguments(ffmpeg, timing_probe_arguments(output))?;
    Ok((parse_audio_media_probe(&data)?, parse_timing(&data)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn probe(video: Value, audio: Value) -> io::Result<AudioVideoTiming> {
        parse_timing(
            &serde_json::to_vec(&json!({"streams": [video, audio], "format": {"duration": "9.0"}}))
                .unwrap(),
        )
    }

    fn video() -> Value {
        json!({"codec_type":"video", "time_base":"1/15360", "start_pts":15360, "duration_ts":30720})
    }

    fn audio() -> Value {
        json!({"codec_type":"audio", "time_base":"1/48000", "start_pts":-1024, "duration_ts":131072})
    }

    #[test]
    fn s2b_stream_timing_separates_tracks_and_container_in_any_order() {
        let timing = probe(video(), audio()).unwrap();
        assert_eq!(timing, probe(audio(), video()).unwrap());
        assert_eq!(timing.video.start_pts, 15360);
        assert_eq!(timing.video.end_pts, 46080);
        assert_eq!(timing.video.start_seconds(), 1.0);
        assert_eq!(timing.video.duration_seconds(), 2.0);
        assert_eq!(timing.video.end_seconds(), 3.0);
        assert_eq!(timing.audio.start_pts, -1024);
        assert_eq!(timing.audio.end_pts, 130048);
        assert_eq!(timing.audio.start_seconds(), -1024.0 / 48000.0);
        assert_eq!(timing.audio.duration_seconds(), 131072.0 / 48000.0);
        assert_eq!(timing.audio.end_seconds(), 130048.0 / 48000.0);
    }

    #[test]
    fn s2b_stream_timing_never_uses_container_duration_for_shorter_video() {
        // Actual local FFprobe output for a one-second video and two-second audio.
        let data = br#"{
    "programs": [

    ],
    "stream_groups": [

    ],
    "streams": [
        {
            "codec_name": "h264",
            "codec_type": "video",
            "width": 64,
            "height": 64,
            "time_base": "1/10240",
            "start_pts": 0,
            "duration_ts": 10240,
            "duration": "1.000000"
        },
        {
            "codec_name": "aac",
            "codec_type": "audio",
            "sample_rate": "48000",
            "channels": 1,
            "time_base": "1/48000",
            "start_pts": 0,
            "duration_ts": 96000,
            "duration": "2.000000"
        }
    ],
    "format": {
        "duration": "2.000000"
    }
}"#;
        let metadata = parse_audio_media_probe(data).unwrap();
        let timing = parse_timing(data).unwrap();
        assert_eq!(metadata.video.duration_seconds, 2.0); // legacy container meaning
        assert_eq!(timing.video.duration_seconds(), 1.0);
        assert_eq!(timing.audio.duration_seconds(), 2.0);
        assert_eq!(
            timing.video.end_seconds() - timing.audio.end_seconds(),
            -1.0
        );
    }

    #[test]
    fn s2b_stream_timing_pr44_golden_artifact() {
        // Independently probed PR #44 CI artifact 16970749016, not fabricated timings.
        let data = br#"{
    "programs": [

    ],
    "stream_groups": [

    ],
    "streams": [
        {
            "codec_name": "h264",
            "codec_type": "video",
            "width": 160,
            "height": 120,
            "time_base": "1/15360",
            "start_pts": 0,
            "duration_ts": 86016,
            "duration": "5.600000"
        },
        {
            "codec_name": "aac",
            "codec_type": "audio",
            "sample_rate": "48000",
            "channels": 1,
            "time_base": "1/48000",
            "start_pts": 0,
            "duration_ts": 131072,
            "duration": "2.730667"
        }
    ],
    "format": {
        "duration": "5.600000"
    }
}"#;
        let timing = parse_timing(data).unwrap();
        assert_eq!(
            timing.video,
            StreamTiming {
                time_base_numerator: 1,
                time_base_denominator: 15360,
                start_pts: 0,
                duration_ts: 86016,
                end_pts: 86016,
            }
        );
        assert_eq!(
            timing.audio,
            StreamTiming {
                time_base_numerator: 1,
                time_base_denominator: 48000,
                start_pts: 0,
                duration_ts: 131072,
                end_pts: 131072,
            }
        );
        assert_eq!(timing.video.duration_seconds(), 5.6);
        assert_eq!(timing.audio.duration_seconds(), 131072.0 / 48000.0);
    }

    #[test]
    fn s2b_stream_timing_rejects_missing_invalid_and_overflowing_values() {
        for (field, value) in [
            ("time_base", json!("0/48000")),
            ("time_base", json!("1/0")),
            ("time_base", json!("1/-48000")),
            ("time_base", json!("1/2/3")),
            ("time_base", json!("N/A")),
            ("start_pts", Value::Null),
            ("start_pts", json!("N/A")),
            ("start_pts", json!(i64::MAX)),
            ("duration_ts", Value::Null),
            ("duration_ts", json!(0)),
            ("duration_ts", json!(-1)),
            ("duration_ts", json!(1.5)),
        ] {
            let mut bad = audio();
            bad[field] = value;
            assert!(probe(video(), bad).is_err(), "{field}");
        }
        let mut bad = audio();
        bad.as_object_mut().unwrap().remove("start_pts");
        assert!(probe(video(), bad).is_err());
        assert!(probe(video(), video()).is_err());
        assert!(parse_timing(br#"{"streams":[]}"#).is_err());
    }

    #[test]
    fn s2b_stream_timing_keeps_rational_ticks_and_all_streams() {
        let mut scaled = video();
        scaled["time_base"] = json!("1001/30000");
        scaled["start_pts"] = json!(0);
        scaled["duration_ts"] = json!(30);
        let timing = probe(scaled, audio()).unwrap();
        assert_eq!(timing.video.time_base_numerator, 1001);
        assert_eq!(timing.video.time_base_denominator, 30000);
        assert!((timing.video.duration_seconds() - 1.001).abs() < 1e-12);
        let args = timing_probe_arguments(Path::new("recording.mp4"));
        assert!(
            args[3]
                .to_string_lossy()
                .contains("time_base,start_pts,duration_ts")
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg == "-select_streams" || arg == "-show_packets")
        );
        assert_eq!(args.last().unwrap(), "recording.mp4");
    }
}
