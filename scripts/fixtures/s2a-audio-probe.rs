// A standalone test-only executable. It cannot discover or open real devices.
// The CI runner compiles it using the pinned Rust toolchain and sets FLASH_SHOT_FFMPEG
// only for the isolated settings processes.
use std::{env, fs::OpenOptions, io::Write, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let (kind, output, listing) = match args.as_slice() {
        [a, b] if a == "-hide_banner" && b == "-version" => {
            ("version", "ffmpeg version S2a-device-free-fixture", false)
        }
        [a, b] if a == "-hide_banner" && b == "-formats" => {
            ("formats", "File formats:\n D dshow DirectShow", false)
        }
        [a, b] if a == "-hide_banner" && b == "-devices" => (
            "devices",
            "Devices:\n D dshow DirectShow\n D wasapi WASAPI",
            false,
        ),
        [a, b, c, d, e, f, g]
            if a == "-hide_banner"
                && b == "-list_devices"
                && c == "true"
                && d == "-f"
                && e == "dshow"
                && f == "-i"
                && g == "dummy" =>
        {
            (
                "listing",
                include_str!(
                    "../../crates/flash-shot-app/src/recording/fixtures/s2a-directshow-listing.txt"
                ),
                true,
            )
        }
        _ => {
            eprintln!("S2a fixture rejects all non-discovery arguments");
            return ExitCode::from(2);
        }
    };
    let Some(path) = env::var_os("FLASH_SHOT_S2A_AUDIO_FIXTURE_LOG").map(PathBuf::from) else {
        eprintln!("S2a fixture requires an isolated log");
        return ExitCode::from(2);
    };
    if !path.is_absolute()
        || path
            .file_name()
            .is_none_or(|name| name != "audio-probes.log" && name != "restart-audio-probes.log")
    {
        return ExitCode::from(2);
    }
    let mut log = match OpenOptions::new().create(true).append(true).open(path) {
        Ok(log) => log,
        Err(error) => {
            eprintln!("S2a fixture log: {error}");
            return ExitCode::from(2);
        }
    };
    if let Err(error) = writeln!(log, "{kind}") {
        eprintln!("S2a fixture log: {error}");
        return ExitCode::from(2);
    }
    if listing {
        eprintln!("{output}");
        ExitCode::from(1) // DirectShow lists on stderr and normally exits nonzero.
    } else {
        println!("{output}");
        ExitCode::SUCCESS
    }
}
