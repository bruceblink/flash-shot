# Flash Shot Development Tools

## Real recording failure recovery

Run the recording retry scenario from a disposable, interactive Windows desktop with one display at
100% scaling:

```powershell
.\scripts\run-dev-tool.ps1 -Release overlay-interaction-acceptance `
  --allow-input --capture-scenario recording-failure-retry `
  --output-dir target\overlay-interaction-acceptance\recording-failure-retry
```

The scenario opens the real Record page, starts one opt-in recording startup failure, verifies the
failure message and cleared lifecycle, then clicks the same primary action to retry. It completes
Pause, Resume, and Stop, and uses FFprobe plus a decoded-frame comparison to verify the finalized
H.264 MP4. The run does not access the system clipboard. Its `report.json` and screenshots are
written below the generated `session-<timestamp>-<pid>` directory.

The existing area and window recording flows remain separate:

```powershell
.\scripts\run-dev-tool.ps1 -Release overlay-interaction-acceptance `
  --allow-input --record-target area `
  --output-dir target\overlay-recording-interaction\area
.\scripts\run-dev-tool.ps1 -Release overlay-interaction-acceptance `
  --allow-input --record-target window `
  --output-dir target\overlay-recording-interaction\window
```

The failure injection is enabled only by the `dev-tools` feature and is consumed once per process.
It does not change normal application recording behavior.

## Settings interaction acceptance

`settings-interaction-acceptance` uses real Windows mouse and keyboard input against the settings
navigation shell. It clicks Capture, Library, Record, and App, then walks the same destinations
with the layout-appropriate arrow key. Each step is read back through the GPUI command channel and
stores a native screenshot plus `report.json`; input is disabled unless `--allow-input` is present.

```powershell
.\scripts\run-dev-tool.ps1 -Release settings-interaction-acceptance `
  --allow-input --output-dir target\settings-interaction-acceptance
```

Run it only in a disposable Windows desktop session. The report proves settings-section state and
input cleanup; it does not cover the screenshot overlay's Copy/Save/Pin workflow.

## Editable project save and rollback acceptance (B3)

Run this scenario only on a disposable interactive Windows desktop with a single 100%-scaled
display and an English-language Windows common file dialog:

```powershell
.\scripts\run-dev-tool.ps1 -Release overlay-interaction-acceptance `
  --allow-input --capture-scenario editable-project-save `
  --locale en --theme dark --output-dir target\b3-native-ui
```

The runner opens two isolated, valid PNG/annotation projects with different contents. Through the
production editor and native Save dialog it checks cancellation, explicit refusal of overwrite,
confirmed overwrite with a real sidecar handle lacking delete sharing, retry in the same editor
after releasing the handle, and reopening through the production image reader. It checks old file
bytes, absence of staging residue, exact saved and reopened pixels, annotation identity, and input
and window cleanup. It does not use the system clipboard or user screenshot directories.
The report and 13 native screenshots are stored under its unique session directory.

The acceptance branch prefix `acceptance/b3-` opts a same-repository pull request into this extra
GitHub-hosted desktop gate. The gate rejects noninteractive or non-hosted sessions before injecting
input, records the tested Git tree and Release executable SHA-256, and fails rather than substituting
a mock or skipping missing desktop evidence. Ordinary CI retains its existing native filesystem
checks. This is not a high-DPI, multilingual shell, or multi-display acceptance.

## GPUI dependency upgrade acceptance

A same-repository PR with branch prefix `acceptance/gpui-` runs the existing B3 desktop gate
and then the Copy-only, three-Pin coexistence, and scrolling roundtrip (Cancel export) scenarios.
The same locked MSVC Release dev-tools binary is used, with a fresh isolated profile for each
scenario. No system clipboard opt-in. Each scenario must exit successfully, have its actual native
report and screenshots, and leave no overlay, Pin, or visible process window. The ordinary CI
checks and B3 branch gate remain unchanged. This is a single-display native regression, not a
claim of high-DPI, multi-display or audio-device acceptance.

Copy, Pin, and Scroll More input use the current rendered result toolbar bounds, not a compact
pre-selection plan. The Pin fixture sizes its three source rectangles for the measured desktop,
retaining the original 360px width on wider displays, the three-window count, margins, drag/lock
checks, and exact source-pixel oracles. The 1024x768 hosted desktop uses a 189px nominal source
width; actual native outer bounds must still pass the existing non-overlap check. The upgrade
CI also requires execution of both new toolbar and compact-fixture geometry tests.

Assisted scrolling moves the pointer to the selected viewport, resolves the actual HWND under
that point, and posts one signed WM_MOUSEWHEEL message with screen coordinates. It does not
depend on the machine-wide foreground/hover wheel-routing preference. The cursor lease remains
active during the settle interval and restores only if the pointer is still at the temporary
target and no mouse button is held. The isolated native fixture records the received message
count and signed delta, then requires exactly one -360 message and the expected 288px content
offset before it accepts the second frame. A blocked cross-integrity post fails closed.

The scroll roundtrip report uses schema 36. It replaces the former machine-wide
wheel_routing field with the verified target HWND, received message count and delta,
before/after offsets and cursor restoration result. The stitched native window and
actual stitched PNG source are retained. Cancel uses Escape directly without the
generic 700x500 pointer-plan floor; the optional Copy and Save cases still use their
existing pointer plans. The upgrade gate runs the Cancel case and independently
checks the structured scroll evidence and all seven PNG artifacts.
