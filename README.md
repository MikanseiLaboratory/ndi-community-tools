# NDI Community Tools

Native production utilities for NDI networks, with a Tauri launcher and NDI I/O implemented through [avconduit](https://github.com/MikanseiLaboratory/avconduit). No NDI SDK or NDI Runtime installation is required by the tools in this repository.

This is an independent community project. It is not affiliated with, sponsored by, or endorsed by Vizrt NDI AB. NDI is a trademark of Vizrt NDI AB. The project does not ship official NDI logos, tools, or SDK binaries.

## Tools

| Tool | What it does | Platforms |
|---|---|---|
| Studio Monitor | Discover sources, watch video, play audio with L/R peak meters, use a clean feed, request full/reduced quality or opt into adaptive quality, inspect source declarations and capabilities, signal and display standard program/preview tally, and control a KVM-capable source. | Windows, macOS, Linux |
| Test Patterns | Publish color bars, grid, gray ramp, a moving box, and a reference tone. Shows the aggregate tally reported to the sender. | Windows, macOS, Linux |
| Access Manager | Read-only viewer for the official NDI configuration. Shows warnings and never writes vendor settings. | Windows, macOS, Linux |
| Screen Capture | Publish a monitor, window, or cropped region using Windows Graphics Capture. Optionally accepts KVM input for a full monitor. | Windows only |

Router, Recorder, virtual webcam, NDI Bridge/Remote, HX encoding, and system-audio capture are not part of this release. Screen Capture is not built for macOS or Linux.

## Access Manager is read-only

The official NDI Access Manager configuration affects every NDI application on the machine. NCT Access Manager only reads the configuration file and, on Windows, HKLM policy overrides. It does not write files, edit the registry, request elevation, or repair a broken configuration.

- Windows file: `%ProgramData%\NDI\ndi-config.v1.json`
- macOS: `~/.ndi/ndi-config.v1.json` (NDI 6 and later), then `/Library/Application Support/NDI/ndi-config.v1.json` and `~/Library/Application Support/NDI/ndi-config.v1.json`
- Linux and other Unix: `~/.ndi/ndi-config.v1.json`, then `/etc/ndi/ndi-config.v1.json`
- `NCT_NDI_CONFIG` can point to an explicit read-only file for inspection or tests.
- Values that look like passphrases, tokens, secrets, or credentials are redacted.
- Vendor applications read their configuration at startup, so changes made in the official Access Manager require those applications to restart.

## Standard NDI tally

Tally uses the standard NDI program/preview signaling, not a custom XML schema. Studio Monitor sends the receiver's program and preview flags and shows the state echoed by the source. Test Patterns and Screen Capture show the aggregate program/preview state across their connected receivers.

The tally public API is supplied by the pinned avconduit revision. The wire protocol already carried both flags and the OR across receivers; the facade was extended to expose them without changing the existing `set_tally` behavior.

## Remote input (KVM)

Studio Monitor can control a source that advertises remote input. Screen Capture on Windows can accept remote input when **Allow remote control** is explicitly enabled for a full-monitor capture. It is off by default, resets for each session, and uses Windows `SendInput`.

The current transport and API support pointer position, the two observed pointer buttons, and ASCII key press/release. Wheel, modifier chords, arrow keys, function keys, IME text, clipboard, and file transfer are not supported. Wayland input injection is not provided. Windows UIPI can prevent input into elevated windows. macOS and Linux do not provide the receiving side in this release.

## Build and run

Prerequisites: Rust 1.97, Bun 1.2.19, and the platform libraries required by eframe and Tauri.

```sh
cargo test --workspace --exclude nct-launcher
(cd apps/launcher && bun install)
bun scripts/prepare-sidecars.mjs debug
bun run --cwd apps/launcher tauri dev
```

On Linux, install the audio/windowing and Tauri packages listed in `.github/workflows/ci.yml`. On Windows, the launcher also bundles Screen Capture. On macOS/Linux it bundles Studio Monitor, Test Patterns, and Access Manager only.

### macOS (Apple Silicon and Intel)

The launcher and bundled tools build natively on both architectures. To build a universal application and DMG that runs on Apple Silicon and Intel Macs:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
(cd apps/launcher && bun install)
bun scripts/prepare-sidecars.mjs release --target universal-apple-darwin
(cd apps/launcher && bunx tauri build --target universal-apple-darwin --bundles app,dmg)
```

`prepare-sidecars.mjs` compiles each tool for both targets, keeps the per-architecture sidecars that Tauri resolves while building, and creates the lipo-merged `-universal-apple-darwin` sidecars used by the final bundle. A single-architecture build is also supported with `--target aarch64-apple-darwin` or `--target x86_64-apple-darwin`.

The macOS builds are not notarized. When launching a downloaded DMG, Gatekeeper may require **Open** from the context menu or removal of the quarantine attribute; local development builds are not affected.

`Cargo.toml` keeps release build dependencies unstripped (`[profile.release.build-override] strip = false`). This is required for proc-macro dylibs to load on macOS 27 with the pinned Rust 1.97 toolchain.

On first launch, macOS asks whether NDI Community Tools may access the local network. Allow it: Studio Monitor needs this to discover and receive NDI sources. The individual tools may also ask on their first launch. If access was denied, enable the app and tools in System Settings > Privacy & Security > Local Network.

The native tools use egui/eframe with wgpu and share their palette and control styling through `nct-ui`. The launcher is Tauri 2 with a strict content security policy and only starts tool IDs from the compiled manifest; it never accepts an arbitrary executable path from the frontend. Its frontend uses Tailwind CSS v4 and Lucide icons.

## Diagnostics and privacy

Studio Monitor shows read-only reception diagnostics: frame rate, a measured receive bitrate from byte deltas, cumulative receiver drops, the drop rate over the latest interval, preview frames skipped by the bounded channel, the longest video-frame arrival gap, reconnect count, and transport latency when the transport reports it. The drop rate covers avconduit receiver drops and preview-channel skips, not wire packet loss; the current relay does not expose packet-loss counters. Its advanced diagnostics also show declared colour primaries/transfer/matrix/range, declared bit depth, the received audio format, opaque source metadata when supplied, and the capabilities reported by the source. It also shows the avconduit transport label and the source's raw TXT attributes; the current relay does not expose connected receiver count, negotiated protocol version, or TCP/RUDP mode. These are display-only: the reconstructed picture is still 8-bit.

**Auto quality** is an opt-in, per-session control. It starts at full quality, requests the reduced stream after two consecutive intervals with dropped frames, and returns to full after ten clean intervals. A manual quality choice turns it off. It is not persisted as an NDI configuration and does not modify vendor settings. No telemetry is sent. Logs are local and may contain source names and network addresses.

## CI and releases

CI runs formatting, Clippy, and tests on Linux, Windows, Apple Silicon macOS, and Intel macOS, and builds the Tauri launcher on all four platforms. Pushing a tag such as `v0.1.0` builds a universal macOS DMG, a Windows NSIS installer, and Linux `.deb`/AppImage packages, then publishes them in a GitHub Release. The release workflow can also be run manually without publishing a release.

## License

PolyForm Shield License 1.0.0. avconduit is used under MIT OR Apache-2.0; its notices remain with the dependency. See `LICENSE`.
