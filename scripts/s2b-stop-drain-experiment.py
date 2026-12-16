"""Test-only FFmpeg stop/EOF differential, using synthetic loopback TCP PCM."""
import argparse
import hashlib
import json
import math
import re
from pathlib import Path
import socket
import struct
import subprocess
import time
from fractions import Fraction

SAMPLE_RATE = 48_000
PACKET_FRAMES = 480
PACKETS = 410
EXPECTED_FRAMES = PACKETS * PACKET_FRAMES
AAC_FRAME = 1024
VIDEO_SOURCE = "testsrc2=size=160x120:rate=15:duration=7"
TIMEOUT = 25


def make_pcm():
    # Exactly 4.10 s of a deterministic non-silent mono s16le waveform.
    return b"".join(
        struct.pack("<h", round(9000 * math.sin(2 * math.pi * 440 * frame / SAMPLE_RATE)))
        for frame in range(EXPECTED_FRAMES)
    )


def tool_output(args):
    return subprocess.check_output(args, stderr=subprocess.PIPE, timeout=TIMEOUT)


def inspect_media(ffmpeg, ffprobe, media):
    probe = json.loads(tool_output([
        ffprobe, "-v", "error", "-show_streams", "-of", "json", str(media)
    ]))
    streams = probe["streams"]
    if sorted(s["codec_type"] for s in streams) != ["audio", "video"]:
        raise ValueError("expected exactly one audio and video stream")
    audio = next(s for s in streams if s["codec_type"] == "audio")
    video = next(s for s in streams if s["codec_type"] == "video")
    if (audio["codec_name"], int(audio["sample_rate"]), audio["channels"],
            video["codec_name"], video["width"], video["height"]) != (
                "aac", SAMPLE_RATE, 1, "h264", 160, 120):
        raise ValueError("unexpected media format")
    audio_frames = int(audio["duration_ts"]) * Fraction(audio["time_base"]) * SAMPLE_RATE
    video_seconds = int(video["duration_ts"]) * Fraction(video["time_base"])
    if audio_frames.denominator != 1 or not 0 < audio_frames <= EXPECTED_FRAMES + AAC_FRAME:
        raise ValueError("invalid AAC duration")
    if not 0 < video_seconds <= 7 + Fraction(1, 15):
        raise ValueError("invalid finite video duration")
    # Decode both tracks in full, then count decoded audio samples separately.
    tool_output([ffmpeg, "-hide_banner", "-v", "error", "-xerror", "-nostdin",
                 "-i", str(media), "-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"])
    pcm = tool_output([ffmpeg, "-hide_banner", "-v", "error", "-xerror", "-nostdin",
                       "-i", str(media), "-map", "0:a:0", "-c:a", "pcm_s16le",
                       "-f", "s16le", "-"])
    if len(pcm) % 2 or not 0 < len(pcm) // 2 <= EXPECTED_FRAMES + 2 * AAC_FRAME:
        raise ValueError("invalid decoded PCM size")
    return {
        "video_duration_seconds": float(video_seconds),
        "audio_duration_frames": int(audio_frames),
        "decoded_frames": len(pcm) // 2,
        "audio_start_pts": int(audio["start_pts"]),
        "video_start_pts": int(video["start_pts"]),
        "media_sha256": hashlib.sha256(media.read_bytes()).hexdigest(),
        "full_decode": True,
    }


def classify(eof_frames, q_frames):
    if abs(EXPECTED_FRAMES - eof_frames) > AAC_FRAME:
        raise ValueError("natural EOF control did not conserve input duration within one AAC frame")
    if eof_frames - q_frames > AAC_FRAME:
        return "q_shorter_than_eof"
    if q_frames - eof_frames > AAC_FRAME:
        return "q_longer_than_eof"
    return "within_one_aac_frame"


def demux_summary(diagnostics):
    # Verbose summary is diagnostic and may change across FFmpeg versions.
    # Absence is represented by None, never by a fabricated zero.
    pattern = (r"Input stream #1:0 \(audio\): (\d+) packets read "
               r"\((\d+) bytes\); (\d+) frames decoded; (\d+) decode errors "
               r"\((\d+) samples\)")
    matches = re.findall(pattern, diagnostics)
    if not matches:
        return None
    if len(matches) != 1:
        raise ValueError("ambiguous FFmpeg audio demux summary")
    keys = ("packets_read", "bytes_read", "frames_decoded", "decode_errors", "samples_decoded")
    return dict(zip(keys, map(int, matches[0])))


def run_case(ffmpeg, ffprobe, root, pcm, send_q):
    name = "q_after_sender_eof" if send_q else "natural_eof"
    media = root / (name + ".mp4")
    # Both arms use identical finite video and audio payloads. TCP is only a
    # portable test transport: sendall/shutdown does not prove FFmpeg read EOF.
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as server:
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        server.settimeout(8)
        port = server.getsockname()[1]
        args = [
            ffmpeg, "-hide_banner", "-n", "-nostats", "-loglevel", "verbose",
            "-progress", "pipe:1", "-re", "-f", "lavfi", "-i", VIDEO_SOURCE,
            "-f", "s16le", "-ar", str(SAMPLE_RATE), "-ac", "1",
            "-i", f"tcp://127.0.0.1:{port}",
            "-map", "0:v:0", "-map", "1:a:0", "-c:v", "libx264",
            "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-c:a", "aac",
            str(media),
        ]
        with (root / (name + ".progress.log")).open("wb") as progress, (
                root / (name + ".stderr.log")).open("wb") as diagnostics:
            proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=progress,
                                    stderr=diagnostics)
            start = time.monotonic()
            sent = 0
            stop_ms = None
            try:
                conn, _ = server.accept()
                with conn:
                    conn.settimeout(3)
                    origin = time.monotonic()
                    for offset in range(0, len(pcm), PACKET_FRAMES * 2):
                        deadline = origin + (offset // (PACKET_FRAMES * 2)) / 100
                        time.sleep(max(0, deadline - time.monotonic()))
                        if time.monotonic() - start >= TIMEOUT:
                            raise TimeoutError("synthetic producer deadline")
                        chunk = pcm[offset:offset + PACKET_FRAMES * 2]
                        conn.sendall(chunk)
                        sent += len(chunk)
                    conn.shutdown(socket.SHUT_WR)
                sender_eof_ms = round((time.monotonic() - start) * 1000)
                if send_q:
                    proc.stdin.write(b"q\n")
                    proc.stdin.flush()
                    stop_ms = round((time.monotonic() - start) * 1000)
                remaining = TIMEOUT - (time.monotonic() - start)
                if remaining <= 0 or proc.wait(timeout=remaining) != 0:
                    raise RuntimeError(f"{name}: FFmpeg failed")
                exit_ms = round((time.monotonic() - start) * 1000)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=5)
                proc.stdin.close()
    if sent != len(pcm):
        raise ValueError("producer did not send the complete PCM")
    log = (root / (name + ".stderr.log")).read_text(encoding="utf-8", errors="replace")
    acknowledged = "[q] command received." in log
    if acknowledged != send_q:
        raise ValueError("FFmpeg did not acknowledge the requested stop intervention")
    demux = demux_summary(log)
    if demux is not None and (
            demux["bytes_read"] > sent or demux["samples_decoded"] > EXPECTED_FRAMES
            or demux["decode_errors"] != 0):
        raise ValueError("FFmpeg audio demux summary is inconsistent with the input")
    result = inspect_media(ffmpeg, ffprobe, media)
    result.update({
        "sent_bytes": sent,
        "q_acknowledged": acknowledged,
        "audio_input_demux": demux,
        "sender_eof_ms": sender_eof_ms,
        "q_sent_ms": stop_ms,
        "exit_ms": exit_ms,
        "pcm_minus_audio_duration_frames": EXPECTED_FRAMES - result["audio_duration_frames"],
    })
    return result


def experiment(ffmpeg, ffprobe, root):
    root.mkdir(parents=True, exist_ok=False)
    pcm = make_pcm()
    eof = run_case(ffmpeg, ffprobe, root, pcm, False)
    q = run_case(ffmpeg, ffprobe, root, pcm, True)
    report = {
        "schema_version": 1,
        "source": "synthetic_pcm_loopback_tcp_finite_lavfi",
        "ffmpeg_version": tool_output([ffmpeg, "-version"]).decode().splitlines()[0],
        "ffprobe_version": tool_output([ffprobe, "-version"]).decode().splitlines()[0],
        "physical_capture_performed": False,
        "windows_named_pipe_exercised": False,
        "av_sync_verified": False,
        "input_frames": EXPECTED_FRAMES,
        "input_bytes": len(pcm),
        "input_sha256": hashlib.sha256(pcm).hexdigest(),
        "sample_rate_hz": SAMPLE_RATE,
        "aac_frame_tolerance": AAC_FRAME,
        "natural_eof": eof,
        "q_after_sender_eof": q,
        "eof_minus_q_audio_frames": eof["audio_duration_frames"] - q["audio_duration_frames"],
        "classification": classify(eof["audio_duration_frames"], q["audio_duration_frames"]),
    }
    (root / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print("S2B_STOP_DRAIN_EXPERIMENT_PASS", report["classification"])
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", required=True)
    parser.add_argument("--ffprobe", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    experiment(args.ffmpeg, args.ffprobe, args.output)
