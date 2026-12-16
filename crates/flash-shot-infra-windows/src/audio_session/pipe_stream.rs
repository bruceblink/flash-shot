//! PCM FIFO to pipe worker. No device, process, gain, or time-axis policy here.
use super::{
    CapturedLoopbackPacket,
    named_pipe::{MAX_PIPE_OPERATION, PipeCancel},
    transport::{PcmReceive, PcmTransportReceiver},
};
use std::{
    io,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(5);

#[derive(Clone, Copy)]
pub struct PcmPipeLimits {
    connect: Duration,
    idle: Duration,
    write: Duration,
}

impl PcmPipeLimits {
    pub fn new(connect: Duration, idle: Duration, write: Duration) -> io::Result<Self> {
        if [connect, idle, write]
            .into_iter()
            .any(|d| d.is_zero() || d > MAX_PIPE_OPERATION)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PCM stream deadlines must be positive and at most 30 seconds",
            ));
        }
        Ok(Self {
            connect,
            idle,
            write,
        })
    }

    pub fn connect_timeout(&self) -> Duration {
        self.connect
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PcmPipeReceipt {
    pub packets: u64,
    pub frames: u64,
    pub bytes: u64,
}

pub(super) fn pump_packets(
    mut receiver: PcmTransportReceiver,
    limits: PcmPipeLimits,
    cancel: &PipeCancel,
    mut write: impl FnMut(&CapturedLoopbackPacket, Duration, &PipeCancel) -> io::Result<()>,
) -> io::Result<PcmPipeReceipt> {
    let mut receipt = PcmPipeReceipt::default();
    let mut idle = Instant::now();
    loop {
        cancel.check()?;
        let remaining = limits.idle.saturating_sub(idle.elapsed());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "PCM stream idle deadline expired",
            ));
        }
        match receiver.recv_timeout(remaining.min(POLL)) {
            PcmReceive::Timeout => continue,
            PcmReceive::Aborted(reason) => {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    format!("PCM queue aborted: {reason:?}"),
                ));
            }
            PcmReceive::Finished => {
                cancel.check()?;
                return Ok(receipt);
            }
            PcmReceive::Packet(packet) => {
                cancel.check()?;
                let pcm = packet.pcm();
                // No timeline repair in this slice. Never silently erase known
                // discontinuity/timestamp errors when writing raw PCM.
                if pcm.has_discontinuity() || pcm.has_timestamp_error() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "PCM stream continuity requires timeline policy",
                    ));
                }
                let overflow = || io::Error::other("PCM stream receipt overflow");
                let next = PcmPipeReceipt {
                    packets: receipt.packets.checked_add(1).ok_or_else(overflow)?,
                    frames: receipt
                        .frames
                        .checked_add(u64::from(pcm.frames()))
                        .ok_or_else(overflow)?,
                    bytes: receipt
                        .bytes
                        .checked_add(pcm.bytes().len() as u64)
                        .ok_or_else(overflow)?,
                };
                write(&packet, limits.write, cancel)?;
                receipt = next;
                idle = Instant::now();
            }
        }
    }
}

/// Drain owned packets from a single FIFO into one local named pipe.
/// Deadlines are per connection, idle period and packet, not total recording
/// duration. A successful receipt counts writes accepted by the pipe, not
/// samples received or decoded by the peer. On error both endpoints drop;
/// a partially written packet must never be replayed.
#[cfg(windows)]
pub fn pump_pcm_pipe(
    listener: super::named_pipe::PcmPipeListener,
    receiver: PcmTransportReceiver,
    limits: PcmPipeLimits,
    cancel: &PipeCancel,
) -> io::Result<PcmPipeReceipt> {
    if listener.format() != receiver.format() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PCM pipe and queue formats differ",
        ));
    }
    let mut writer = listener.connect(limits.connect_timeout(), cancel)?;
    let receipt = pump_packets(receiver, limits, cancel, |packet, timeout, cancel| {
        writer.write_packet(packet, timeout, cancel)
    })?;
    writer.finish()?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_pcm::{
        LoopbackPcmFormat, LoopbackPcmPacket, PACKET_DATA_DISCONTINUITY, PACKET_SILENT,
        PACKET_TIMESTAMP_ERROR, PcmEncoding,
    };
    use crate::audio_session::{
        LoopbackPacketPosition,
        transport::{PcmAbortReason, PcmSendFailure, bounded_pcm_transport},
    };

    fn format(encoding: PcmEncoding, channels: u16) -> LoopbackPcmFormat {
        let rate = 48_000_u32;
        let tag = if encoding == PcmEncoding::Float32 {
            3_u16
        } else {
            1
        };
        let align = channels * encoding.bytes_per_sample();
        let bits = encoding.bytes_per_sample() * 8;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
        bytes.extend_from_slice(&align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        LoopbackPcmFormat::parse_wave_format(&bytes).unwrap()
    }

    fn packet(
        f: LoopbackPcmFormat,
        frames: u32,
        flags: u32,
        data: Option<&[u8]>,
    ) -> CapturedLoopbackPacket {
        let pcm = LoopbackPcmPacket::from_buffer(f, frames, flags, data)
            .unwrap()
            .try_into_owned()
            .unwrap();
        let position = (!pcm.has_timestamp_error()).then_some(LoopbackPacketPosition {
            device_frames: 0,
            qpc_100ns: 0,
        });
        CapturedLoopbackPacket {
            format: f,
            pcm,
            position,
        }
    }

    fn limits() -> PcmPipeLimits {
        PcmPipeLimits::new(
            Duration::from_secs(1),
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
        .unwrap()
    }

    #[test]
    fn s2b_pipe_pump_fifo_silence_and_exact_receipt() {
        let f = format(PcmEncoding::Signed16, 1);
        let (mut tx, rx, _) = bounded_pcm_transport(f, 3, 8).unwrap();
        tx.try_send(packet(f, 2, 0, Some(&[1, 2, 3, 4]))).unwrap();
        tx.try_send(packet(f, 1, PACKET_SILENT, None)).unwrap();
        tx.try_send(packet(f, 1, 0, Some(&[5, 6]))).unwrap();
        tx.finish().unwrap();
        let mut output = Vec::new();
        let r = pump_packets(rx, limits(), &PipeCancel::default(), |p, timeout, _| {
            assert_eq!(timeout, Duration::from_secs(1));
            output.extend_from_slice(p.pcm().bytes());
            Ok(())
        })
        .unwrap();
        assert_eq!(output, [1, 2, 3, 4, 0, 0, 5, 6]);
        assert_eq!(
            r,
            PcmPipeReceipt {
                packets: 3,
                frames: 4,
                bytes: 8
            }
        );
    }

    #[test]
    fn s2b_pipe_pump_rejects_continuity_flags_before_writing() {
        let f = format(PcmEncoding::Signed16, 1);
        for flag in [PACKET_DATA_DISCONTINUITY, PACKET_TIMESTAMP_ERROR] {
            let (mut tx, rx, _) = bounded_pcm_transport(f, 2, 8).unwrap();
            tx.try_send(packet(f, 1, flag, Some(&[1, 2]))).unwrap();
            let err = pump_packets(rx, limits(), &PipeCancel::default(), |_, _, _| {
                panic!("invalid packet written")
            })
            .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert_eq!(
                tx.try_send(packet(f, 1, 0, Some(&[3, 4])))
                    .unwrap_err()
                    .reason(),
                PcmSendFailure::Aborted(PcmAbortReason::ConsumerDropped)
            );
        }
    }

    #[test]
    fn s2b_pipe_pump_idle_cancel_abort_and_sink_failure_are_terminal() {
        let f = format(PcmEncoding::Signed16, 1);
        assert!(
            PcmPipeLimits::new(
                Duration::ZERO,
                Duration::from_secs(1),
                Duration::from_secs(1)
            )
            .is_err()
        );
        assert!(
            PcmPipeLimits::new(
                Duration::from_secs(1),
                Duration::from_secs(31),
                Duration::from_secs(1)
            )
            .is_err()
        );
        let l = PcmPipeLimits::new(
            Duration::from_secs(1),
            Duration::from_millis(15),
            Duration::from_secs(1),
        )
        .unwrap();
        let (mut tx, rx, _) = bounded_pcm_transport(f, 2, 8).unwrap();
        assert_eq!(
            pump_packets(rx, l, &PipeCancel::default(), |_, _, _| panic!(
                "unexpected packet"
            ))
            .unwrap_err()
            .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(tx.try_send(packet(f, 1, 0, Some(&[1, 2]))).is_err());
        let cancel = PipeCancel::default();
        let (_tx, rx, _) = bounded_pcm_transport(f, 1, 8).unwrap();
        let signal = cancel.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            signal.cancel();
        });
        assert_eq!(
            pump_packets(rx, limits(), &cancel, |_, _, _| panic!("unexpected packet"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        thread.join().unwrap();
        let (mut tx, rx, abort) = bounded_pcm_transport(f, 1, 8).unwrap();
        tx.try_send(packet(f, 1, 0, Some(&[1, 2]))).unwrap();
        assert!(abort.cancel());
        assert_eq!(
            pump_packets(rx, limits(), &PipeCancel::default(), |_, _, _| panic!(
                "aborted packet written"
            ))
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted
        );
        let (mut tx, rx, _) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, Some(&[1, 2]))).unwrap();
        tx.try_send(packet(f, 1, 0, Some(&[3, 4]))).unwrap();
        let mut calls = 0;
        assert_eq!(
            pump_packets(rx, limits(), &PipeCancel::default(), |_, _, _| {
                calls += 1;
                Err(io::ErrorKind::BrokenPipe.into())
            })
            .unwrap_err()
            .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(calls, 1);
        assert_eq!(
            tx.try_send(packet(f, 1, 0, Some(&[5, 6])))
                .unwrap_err()
                .reason(),
            PcmSendFailure::Aborted(PcmAbortReason::ConsumerDropped)
        );
    }

    #[cfg(windows)]
    mod real {
        use super::*;
        use crate::{audio_session::named_pipe::PcmPipeListener, process_group::ProcessGroup};
        use std::{
            fs::{self, File},
            path::PathBuf,
            process::{Child, Command, ExitStatus, Stdio},
            thread,
        };

        // The tester owns the process and Job Object. Every early return kills
        // the job, attempts to kill the direct process, and polls for reaping.
        struct Peer {
            child: Child,
            job: ProcessGroup,
        }

        impl Peer {
            fn start(cmd: &mut Command) -> io::Result<Self> {
                let job = ProcessGroup::create()?;
                let child = cmd.spawn()?;
                let peer = Self { child, job };
                peer.job.assign(&peer.child)?;
                Ok(peer)
            }

            fn wait(&mut self, limit: Duration) -> io::Result<ExitStatus> {
                let start = Instant::now();
                loop {
                    if let Some(status) = self.child.try_wait()? {
                        self.job.wait_for_empty(Duration::from_secs(2))?;
                        return Ok(status);
                    }
                    if start.elapsed() >= limit {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "FFmpeg did not exit",
                        ));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }

        impl Drop for Peer {
            fn drop(&mut self) {
                let _ = self.job.terminate();
                if self.child.try_wait().ok().flatten().is_none() {
                    let _ = self.child.kill();
                    let _ = self.wait(Duration::from_secs(2));
                }
            }
        }

        fn samples(f: LoopbackPcmFormat, frames: u32, seed: u32) -> Vec<u8> {
            let mut result = Vec::with_capacity(f.packet_byte_len(frames).unwrap());
            for frame in 0..frames {
                for channel in 0..f.channels() {
                    let v = ((frame + seed) * 31 + u32::from(channel) * 17) % 1021;
                    let v = v as i32 - 510;
                    let word = match f.encoding() {
                        PcmEncoding::Signed16 => (v as i16 * 32).to_le_bytes().to_vec(),
                        PcmEncoding::Signed24 => (v * 8192).to_le_bytes()[..3].to_vec(),
                        PcmEncoding::Signed32 => (v * 4_194_304).to_le_bytes().to_vec(),
                        PcmEncoding::Float32 => (v as f32 / 1024.0).to_le_bytes().to_vec(),
                    };
                    result.extend_from_slice(&word);
                }
            }
            result
        }

        // Test only: the exact production listener, writer and finish operation
        // transport a fixed PCM payload. The finite video is the EOF control;
        // the infinite video with -shortest tests EOF-driven termination.
        // No physical capture is performed.
        fn stop_drain_case(
            root: &std::path::Path,
            ffmpeg: &std::path::Path,
            f: LoopbackPcmFormat,
            input: &[u8],
            name: &str,
        ) {
            use std::io::Write;

            let send_q = name == "q_after_writer_close";
            let shortest = name == "shortest_eof";
            let video = if shortest {
                "testsrc2=size=160x120:rate=15"
            } else {
                "testsrc2=size=160x120:rate=15:duration=7"
            };
            let media = root.join(format!("{name}.mp4"));
            let listener = PcmPipeListener::create(f).unwrap();
            let path = listener.name().to_owned();
            let mut cmd = Command::new(ffmpeg);
            cmd.args([
                "-hide_banner",
                "-n",
                "-nostats",
                "-loglevel",
                "verbose",
                "-progress",
                "pipe:1",
                "-re",
                "-f",
                "lavfi",
                "-i",
                video,
                "-f",
                "s16le",
                "-ar",
                "48000",
                "-ac",
                "1",
                "-i",
                &path,
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
                "-c:a",
                "aac",
            ]);
            if shortest {
                // With -shortest, delayed video encoding can leave the audio
                // demuxer blocked while the synchronous producer fills the pipe.
                // Test explicit zero-latency H.264 as part of the candidate;
                // keep both historical controls unchanged.
                cmd.args(["-tune", "zerolatency", "-shortest"]);
            }
            cmd.arg(&media)
                .stdin(Stdio::piped())
                .stdout(File::create_new(root.join(format!("{name}.progress.log"))).unwrap())
                .stderr(File::create_new(root.join(format!("{name}.stderr.log"))).unwrap());
            let start = Instant::now();
            let limit = Duration::from_secs(25);
            let mut peer = Peer::start(&mut cmd).unwrap();
            let cancel = PipeCancel::default();
            let mut writer = listener.connect(Duration::from_secs(8), &cancel).unwrap();
            let connected = start.elapsed();
            let pace = Instant::now();
            let mut receipt = PcmPipeReceipt::default();
            let (packets, remainder) = input.as_chunks::<960>();
            assert!(remainder.is_empty(), "PCM fixture has a partial packet");
            for (index, data) in packets.iter().enumerate() {
                let target = Duration::from_millis(index as u64 * 10);
                thread::sleep(target.saturating_sub(pace.elapsed()));
                let remaining = limit.saturating_sub(start.elapsed());
                assert!(!remaining.is_zero(), "PCM producer deadline expired");
                writer
                    .write_packet(
                        &packet(f, 480, 0, Some(data)),
                        remaining.min(Duration::from_secs(5)),
                        &cancel,
                    )
                    .unwrap_or_else(|error| {
                        panic!(
                            "{name}: PCM packet {index} failed after {:?}: {error}",
                            start.elapsed()
                        )
                    });
                receipt.packets += 1;
                receipt.frames += 480;
                receipt.bytes += data.len() as u64;
            }
            assert_eq!(
                receipt,
                PcmPipeReceipt {
                    packets: 410,
                    frames: 196_800,
                    bytes: 393_600,
                }
            );
            writer.finish().unwrap();
            let writer_closed = start.elapsed();
            let q_sent = if send_q {
                let stdin = peer.child.stdin.as_mut().unwrap();
                stdin.write_all(b"q\n").unwrap();
                stdin.flush().unwrap();
                Some(start.elapsed())
            } else {
                None
            };
            let remaining = limit.saturating_sub(start.elapsed());
            assert!(!remaining.is_zero(), "FFmpeg exit deadline expired");
            let status = peer.wait(remaining).unwrap();
            assert!(status.success(), "FFmpeg failed for {name}: {status}");
            let exited = start.elapsed();
            assert!(File::open(&path).is_err(), "pipe still accessible");
            let q_ms = q_sent.map_or_else(|| "null".into(), |time| time.as_millis().to_string());
            fs::write(
                root.join(format!("{name}.receipt.json")),
                format!(
                    concat!(
                        "{{\"packets\":{},\"frames\":{},\"bytes\":{},",
                        "\"connected_ms\":{},\"writer_closed_ms\":{},",
                        "\"q_sent_ms\":{},\"exit_ms\":{},",
                        "\"child_exited\":true,\"pipe_closed\":true}}\n"
                    ),
                    receipt.packets,
                    receipt.frames,
                    receipt.bytes,
                    connected.as_millis(),
                    writer_closed.as_millis(),
                    q_ms,
                    exited.as_millis(),
                ),
            )
            .unwrap();
        }

        #[test]
        fn s2b_real_ffmpeg_named_pipe_stop_drain_when_requested() {
            let Some(root) = std::env::var_os("FLASH_SHOT_S2B_PIPE_STOP_DRAIN_ROOT") else {
                return;
            };
            let root = PathBuf::from(root);
            let ffmpeg = PathBuf::from(
                std::env::var_os("FLASH_SHOT_FFMPEG").expect("explicit FFmpeg executable"),
            );
            assert!(ffmpeg.is_absolute() && ffmpeg.is_file());
            fs::create_dir(&root).unwrap();
            let f = format(PcmEncoding::Signed16, 1);
            let mut input = Vec::with_capacity(393_600);
            for index in 0..410 {
                input.extend(samples(f, 480, index * 480));
            }
            assert_eq!(input.len(), 393_600);
            fs::write(root.join("input.pcm"), &input).unwrap();
            for name in ["natural_eof", "q_after_writer_close", "shortest_eof"] {
                stop_drain_case(&root, &ffmpeg, f, &input, name);
            }
            println!("S2B_NAMED_PIPE_STOP_DRAIN_PASS arms=3 bytes=393600 physical_capture=false");
        }

        #[test]
        fn s2b_real_ffmpeg_named_pipe_roundtrip_when_requested() {
            let Some(root) = std::env::var_os("FLASH_SHOT_S2B_PIPE_EVIDENCE_ROOT") else {
                return;
            };
            let root = PathBuf::from(root);
            let ffmpeg = PathBuf::from(
                std::env::var_os("FLASH_SHOT_FFMPEG").expect("explicit FFmpeg executable"),
            );
            assert!(ffmpeg.is_absolute() && ffmpeg.is_file());
            fs::create_dir(&root).unwrap();
            let limits = PcmPipeLimits::new(
                Duration::from_secs(10),
                Duration::from_secs(10),
                Duration::from_secs(10),
            )
            .unwrap();
            let mut total = 0_u64;
            for encoding in [
                PcmEncoding::Signed16,
                PcmEncoding::Signed24,
                PcmEncoding::Signed32,
                PcmEncoding::Float32,
            ] {
                for channels in [1, 2] {
                    let f = format(encoding, channels);
                    let (mut tx, rx, _) = bounded_pcm_transport(f, 3, 48_000).unwrap();
                    let head = samples(f, 20_000, 11);
                    let tail = samples(f, 17_017, 77);
                    let silence = vec![0; f.packet_byte_len(4096).unwrap()];
                    let expected = [head.as_slice(), silence.as_slice(), tail.as_slice()].concat();
                    tx.try_send(packet(f, 20_000, 0, Some(&head))).unwrap();
                    tx.try_send(packet(f, 4096, PACKET_SILENT, None)).unwrap();
                    tx.try_send(packet(f, 17_017, 0, Some(&tail))).unwrap();
                    tx.finish().unwrap();
                    let name = format!("{}-{channels}", encoding.ffmpeg_raw_format());
                    let expected_path = root.join(format!("{name}-expected.raw"));
                    let output_path = root.join(format!("{name}-received.raw"));
                    fs::write(&expected_path, &expected).unwrap();
                    let listener = PcmPipeListener::create(f).unwrap();
                    let path = listener.name().to_owned();
                    let mut cmd = Command::new(&ffmpeg);
                    cmd.args([
                        "-nostdin",
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-f",
                        encoding.ffmpeg_raw_format(),
                        "-ar",
                        "48000",
                        "-ac",
                        &channels.to_string(),
                        "-i",
                        &path,
                        "-map",
                        "0:a:0",
                        "-c:a",
                        encoding.ffmpeg_pcm_codec(),
                        "-f",
                        encoding.ffmpeg_raw_format(),
                        "pipe:1",
                    ])
                    .stdin(Stdio::null())
                    .stdout(File::create_new(&output_path).unwrap())
                    .stderr(Stdio::inherit());
                    let mut peer = Peer::start(&mut cmd).unwrap();
                    let receipt =
                        pump_pcm_pipe(listener, rx, limits, &PipeCancel::default()).unwrap();
                    assert_eq!(
                        receipt,
                        PcmPipeReceipt {
                            packets: 3,
                            frames: 41_113,
                            bytes: expected.len() as u64
                        }
                    );
                    let status = peer.wait(Duration::from_secs(10)).unwrap();
                    assert!(status.success(), "FFmpeg failed for {name}: {status}");
                    // Check length before allocation, including the final partial
                    // FFmpeg frame. No client receipt before closing the server.
                    assert_eq!(fs::metadata(&output_path).unwrap().len(), receipt.bytes);
                    assert_eq!(
                        fs::read(&output_path).unwrap(),
                        expected,
                        "incomplete or changed PCM for {name}"
                    );
                    total += receipt.bytes;
                    println!(
                        "S2B_PCM_PIPE_CASE name={name} frames=41113 bytes={} exit=0 exact=true",
                        receipt.bytes
                    );
                }
            }
            // A real FFmpeg invocation that exits without ever opening the
            // pipe must not yield a successful transfer; queue and pipe close.
            let f = format(PcmEncoding::Signed16, 1);
            let (mut tx, rx, _) = bounded_pcm_transport(f, 1, 8).unwrap();
            tx.try_send(packet(f, 1, 0, Some(&[1, 2]))).unwrap();
            let listener = PcmPipeListener::create(f).unwrap();
            let path = listener.name().to_owned();
            let mut command = Command::new(&ffmpeg);
            command
                .args([
                    "-hide_banner",
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-re",
                    "-f",
                    "lavfi",
                    "-i",
                    "anullsrc=r=48000:cl=mono",
                    "-t",
                    "0.3",
                    "-f",
                    "null",
                    "-",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let mut peer = Peer::start(&mut command).unwrap();
            assert!(peer.wait(Duration::from_secs(5)).unwrap().success());
            let l = PcmPipeLimits::new(
                Duration::from_millis(100),
                Duration::from_secs(1),
                Duration::from_secs(1),
            )
            .unwrap();
            assert_eq!(
                pump_pcm_pipe(listener, rx, l, &PipeCancel::default())
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::TimedOut
            );
            assert_eq!(
                tx.try_send(packet(f, 1, 0, Some(&[3, 4])))
                    .unwrap_err()
                    .reason(),
                PcmSendFailure::Aborted(PcmAbortReason::ConsumerDropped)
            );
            assert!(File::open(path).is_err());
            println!(
                "S2B_PCM_PIPE_ROUNDTRIP_PASS cases=8 bytes={total} peer_exit_rejected=true physical_capture=false"
            );
        }
    }
}
