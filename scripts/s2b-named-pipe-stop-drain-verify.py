"""Verify actual native named-pipe stop/drain diagnostic artifacts."""
import argparse
import hashlib
import importlib.util
import json
import re
from pathlib import Path
import struct

SPEC = importlib.util.spec_from_file_location(
    "stop_drain", Path(__file__).with_name("s2b-stop-drain-experiment.py"))
common = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(common)

PACKETS = common.PACKETS
FRAMES = common.EXPECTED_FRAMES
BYTES = FRAMES * 2


def expected_pcm():
    # Same integer signed-16 waveform as the Rust production-writer fixture.
    return b"".join(struct.pack("<h", ((frame * 31) % 1021 - 510) * 32)
                    for frame in range(FRAMES))


def validate_receipt(receipt, send_q):
    for key, expected in (("packets", PACKETS), ("frames", FRAMES), ("bytes", BYTES)):
        if type(receipt.get(key)) is not int or receipt[key] != expected:
            raise ValueError(f"unexpected writer count: {key}")
    if receipt.get("child_exited") is not True or receipt.get("pipe_closed") is not True:
        raise ValueError("native resource release not confirmed")
    order = ["connected_ms", "writer_closed_ms"]
    if send_q:
        order.append("q_sent_ms")
    elif "q_sent_ms" not in receipt or receipt["q_sent_ms"] is not None:
        raise ValueError("unexpected q in natural EOF arm")
    order.append("exit_ms")
    values = [receipt.get(key) for key in order]
    if any(type(x) is not int or x < 0 for x in values) or values != sorted(values):
        raise ValueError("invalid native worker phase order")


def validate_demux(summary):
    if summary is None:
        raise ValueError("required audio demux summary missing")
    read = summary["bytes_read"]
    samples = summary["samples_decoded"]
    if (read <= 0 or read > BYTES or read % 2 or not 0 < samples <= read // 2
            or summary["decode_errors"] != 0):
        raise ValueError("inconsistent native input demux statistics")


def comparison(eof_frames, q_frames):
    # Diagnostic classification, not a production loss-tolerance policy.
    # A missing natural EOF tail is itself evidence, not a passing control.
    if abs(FRAMES - eof_frames) > common.AAC_FRAME:
        return "natural_eof_not_conserved"
    return common.classify(eof_frames, q_frames)


def validate_low_latency_encoder(log):
    # x264 advertises the effective options in verbose diagnostics; reject
    # missing or contradictory summaries, not merely an FFmpeg CLI flag.
    matches = re.findall(r"(?m)^\[libx264 @ [^\n]+?\].*\boptions:.*\bbframes=(\d+)\b", log)
    if matches != ["0"]:
        raise ValueError("shortest EOF missing unique zero-B-frame x264 evidence")


def verify_arm(root, name, ffmpeg, ffprobe, send_q):
    receipt = json.loads((root / (name + ".receipt.json")).read_text(encoding="utf-8"))
    validate_receipt(receipt, send_q)
    log = (root / (name + ".stderr.log")).read_text(encoding="utf-8", errors="replace")
    acknowledged = "[q] command received." in log
    if acknowledged != send_q:
        raise ValueError("q acknowledgement does not match the intervention")
    progress = (root / (name + ".progress.log")).read_text(encoding="utf-8")
    if progress.splitlines().count("progress=end") != 1:
        raise ValueError("final FFmpeg progress missing or ambiguous")
    demux = common.demux_summary(log)
    validate_demux(demux)
    if name == "shortest_eof":
        validate_low_latency_encoder(log)
    media = common.inspect_media(ffmpeg, ffprobe, root / (name + ".mp4"))
    result = {
        "writer_receipt": receipt,
        "q_acknowledged": acknowledged,
        "audio_input_demux": demux,
        **media,
        "writer_minus_demux_bytes": BYTES - demux["bytes_read"],
        "writer_minus_decoded_input_frames": FRAMES - demux["samples_decoded"],
        "writer_minus_audio_duration_frames": FRAMES - media["audio_duration_frames"],
        "decoded_input_minus_audio_duration_frames": (
            demux["samples_decoded"] - media["audio_duration_frames"]),
    }
    return result


def validate_shortest(arm):
    # Unlike the diagnostic q arm, the candidate must consume all input.
    demux = arm["audio_input_demux"]
    if demux["bytes_read"] != BYTES or demux["samples_decoded"] != FRAMES:
        raise ValueError("shortest EOF did not consume all PCM")
    audio = arm["audio_duration_frames"]
    if abs(FRAMES - audio) > common.AAC_FRAME:
        raise ValueError("shortest EOF did not conserve encoded audio")
    # Only the fixed synthetic video fixture has this duration bound. It is
    # not a physical capture synchronization claim.
    difference = abs(arm["video_duration_seconds"] - audio / common.SAMPLE_RATE)
    tolerance = 1 / 15 + common.AAC_FRAME / common.SAMPLE_RATE
    if difference > tolerance:
        raise ValueError("shortest EOF video endpoint exceeds fixture tolerance")
    return difference


def verify(root, ffmpeg, ffprobe):
    data = (root / "input.pcm").read_bytes()
    if data != expected_pcm():
        raise ValueError("unexpected native writer PCM fixture")
    eof = verify_arm(root, "natural_eof", ffmpeg, ffprobe, False)
    q = verify_arm(root, "q_after_writer_close", ffmpeg, ffprobe, True)
    shortest = verify_arm(root, "shortest_eof", ffmpeg, ffprobe, False)
    duration_difference = validate_shortest(shortest)
    eof_frames = eof["audio_duration_frames"]
    q_frames = q["audio_duration_frames"]
    report = {
        "schema_version": 2,
        "source": "synthetic_pcm_production_windows_named_pipe_writer_lavfi_stop_comparison",
        "physical_capture_performed": False,
        "av_sync_verified": False,
        "production_stop_policy_verified": False,
        "ffmpeg_version": common.tool_output([ffmpeg, "-version"]).decode().splitlines()[0],
        "ffprobe_version": common.tool_output([ffprobe, "-version"]).decode().splitlines()[0],
        "input_frames": FRAMES,
        "input_bytes": BYTES,
        "input_sha256": hashlib.sha256(data).hexdigest(),
        "sample_rate_hz": common.SAMPLE_RATE,
        "aac_frame_tolerance": common.AAC_FRAME,
        "natural_eof": eof,
        "q_after_writer_close": q,
        "shortest_eof": shortest,
        "shortest_eof_video_encoder_tune": "zerolatency",
        "shortest_eof_duration_difference_seconds": duration_difference,
        "shortest_eof_conserved": True,
        "eof_minus_q_audio_frames": eof_frames - q_frames,
        "classification": comparison(eof_frames, q_frames),
    }
    (root / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print("S2B_NAMED_PIPE_STOP_DRAIN_VERIFIED", report["classification"])
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", required=True)
    parser.add_argument("--ffprobe", required=True)
    parser.add_argument("--root", required=True, type=Path)
    args = parser.parse_args()
    verify(args.root, args.ffmpeg, args.ffprobe)
