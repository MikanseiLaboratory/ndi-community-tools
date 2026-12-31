# NDI Community Tools

NDI production utilities for Windows, macOS, and Linux. The NDI counterpart of [OMT Community Tools](https://github.com/MikanseiLaboratory/omt-community-tools), built on [avconduit](https://github.com/MikanseiLaboratory/avconduit). No NDI SDK, NDI Runtime, or Advanced SDK installation is required.

[![CI](https://github.com/MikanseiLaboratory/ndi-community-tools/actions/workflows/ci.yml/badge.svg)](https://github.com/MikanseiLaboratory/ndi-community-tools/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/MikanseiLaboratory/ndi-community-tools?label=Latest%20release)](https://github.com/MikanseiLaboratory/ndi-community-tools/releases/latest)

## Download

**[Download the latest release](https://github.com/MikanseiLaboratory/ndi-community-tools/releases/latest)**

Windows `.exe` · macOS `.dmg` · Linux `.deb` / `.AppImage`

## Tools

| Tool | Description |
|------|-------------|
| Studio Monitor | Discover and view NDI sources with audio, clean feed, standard tally, quality requests, and KVM remote control. |
| Test Patterns | Publish color bars, grid, gray ramp, a moving box, and a reference tone. |
| Access Manager | Read-only viewer for the official NDI configuration. |
| Screen Capture | Publish a monitor, window, or cropped region, with optional KVM remote input. Windows only. |

Router, Recorder, virtual webcam, NDI Bridge/Remote, HX encoding, and system-audio capture are not included.

## Quick start

1. Install and open **NDI Community Tools**.
2. **Studio Monitor** — pick a source from the list to watch and hear it.
3. **Test Patterns** — choose a pattern and press **Start** to publish a test source.
4. **Access Manager / Screen Capture** — open them from the launcher.

## Advanced SDK features without the Advanced SDK

avconduit provides capabilities that normally need the NDI Advanced SDK: per-instance configuration, encoded pass-through, lossless audio, quality and statistics, color metadata, queued sending, A/V sync, and tally/KVM. Runnable samples are in [examples/advanced](examples/advanced).

## Core technology

- **NDI** over the LAN with mDNS discovery
- Native **Rust** tools built with **egui/eframe** + **wgpu**, and a **Tauri** launcher
- **Windows / macOS / Linux** builds from the same source

> **First launch:** macOS asks for Local Network access. Allow it for Studio Monitor and for each tool when prompted; if denied, enable them in **System Settings → Privacy & Security → Local Network**.

## Notes

- **Access Manager is read-only.** It never writes the official NDI configuration.
- **Tally** uses the standard NDI program/preview signaling. **KVM** currently supports pointer position, two buttons, and ASCII key press/release only.
- **Diagnostics** stay local; no telemetry is sent.

## Build

Requires Rust 1.97 and Bun 1.2.19.

```sh
cargo test --workspace --exclude nct-launcher
(cd apps/launcher && bun install)
bun scripts/prepare-sidecars.mjs debug
bun run --cwd apps/launcher tauri dev
```

Platform packages are listed in [CI](.github/workflows/ci.yml); [Release](.github/workflows/release.yml) builds the universal macOS DMG, Windows NSIS installer, and Linux `.deb` / AppImage.

## License

[PolyForm Shield 1.0.0](LICENSE) — source-available; see the license for terms. This is an independent community project, not affiliated with, sponsored by, or endorsed by Vizrt NDI AB. NDI is a trademark of Vizrt NDI AB.
