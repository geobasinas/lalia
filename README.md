# Lalia

**Lalia** (*λαλιά* — speech / voice) is a fast, offline, bilingual **English + Greek** floating dictation pill for Windows, built in Rust with **GPUI** and **TinyASR**.

Press **`Ctrl+Alt+Space`** (or click **Dictate**), speak in English, Greek, or mixed Greek and English, and Lalia transcribes locally on your CPU in ~100 ms and pastes straight into whatever app you're typing in.

## Features

- **100% Offline & Private** — single self-contained `lalia.exe` with the pruned bilingual `en-el.tzfb` model (~79 MiB) embedded directly inside. No cloud APIs, no GPU required, ~185 MB RAM.
- **Bilingual English + Greek Code-Switching** — three modes switchable right from the pill (`Auto` / `VAD` / `Dual`):
  - `Auto` *(default)*: Silero VAD + parallel `tinylid` routing with LID-verified, silence-padded speech-gap recovery for mid-sentence switches, `beam = 8`.
  - `VAD`: fast segment-level routing.
  - `Dual`: parallel EN + EL passes fused by word timestamps.
- **Crisp Floating Pill UI (GPUI + Radix Dark Gray)** — compact 36 px floating pill with live 16-bar waveform, real **Pause / Resume**, smooth native Windows dragging (`WindowControlArea::Drag`), and HiDPI (`PerMonitorV2`) rendering.
- **HiDPI System Tray & Windows Packaging** — multi-resolution Option L (`EN ∩ EL` rings) `.ico` and MSIX assets, Inno Setup per-user installer (`Lalia-Setup.exe`), and Microsoft Store MSIX package (`Lalia.msix`).
- **Clean Audio Pipeline** — 16-tap Blackman-windowed sinc anti-aliased resampling (48/44.1 kHz → 16 kHz) + DC offset removal for crisp consonants on Windows microphones.

## Verifying Downloads

Every release binary (`Lalia-Setup-<ver>.exe`, `Lalia-<ver>.msix`, `lalia.exe`) is published with a `SHA256SUMS.txt` file and cryptographically signed **GitHub Build Provenance Attestations** (`actions/attest`):

```powershell
gh attestation verify Lalia-Setup-0.1.0.exe --repo geobasinas/lalia
```

## Building from Source (Windows)

1. Build the bilingual `models/en-el.tzfb` bundle from upstream TinyASR models:
   ```powershell
   ./tools/build_en_el_bundle.sh   # or see .github/workflows/windows-build.yml for PowerShell steps
   ```
2. Build the standalone binary with the model embedded:
   ```powershell
   cargo build --release -p lalia --features embed-model
   ```
3. *(Optional)* Package as an Inno Setup installer (`installer/lalia.iss`) or Microsoft Store MSIX (`msix/AppxManifest.xml`).

## Contributing

Issues and pull requests are welcome! If you'd like to add language pairs, improve code-switching heuristics, or polish the GPUI pill:

1. Fork the repository and create a feature branch.
2. Keep the engine zero-dependency where possible and verify `cargo test --lib bilingual`.
3. Open a pull request describing what changed and why.

## Attribution & Third-Party Licenses

Lalia is licensed under the **[Apache License 2.0](LICENSE)** and builds on the following open-source projects and datasets:

- **[TinyASR](https://github.com/dkaraush/tinyasr)** by *dkaraush* ([Apache-2.0](LICENSE)) — core INT4 Zipformer2 / Zapformer inference engine, SIMD kernels, `tinylid`, and pretrained English (`en-ru-uk`) & Greek (`el`) models.
- **[YODAS v3](https://huggingface.co/datasets/espnet/yodas3)** (ESPnet, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/)) — primary training corpus for the upstream TinyASR models.
- **[Silero VAD](https://github.com/snakers4/silero-vad)** (MIT) — voice activity detection.
- **[GPUI](https://github.com/zed-industries/zed)** by Zed Industries (Apache-2.0) — GPU-accelerated Rust UI framework.
- **[Radix Colors](https://www.radix-ui.com/colors)** by WorkOS (MIT) — Dark Gray neutral color scale.
- **Rust ecosystem crates**: [`cpal`](https://crates.io/crates/cpal) (Apache-2.0), [`arboard`](https://crates.io/crates/arboard) (MIT / Apache-2.0), [`global-hotkey`](https://crates.io/crates/global-hotkey) (MIT / Apache-2.0), [`tray-icon`](https://crates.io/crates/tray-icon) (MIT / Apache-2.0), [`windows-sys`](https://crates.io/crates/windows-sys) (MIT / Apache-2.0), [`raw-window-handle`](https://crates.io/crates/raw-window-handle) (MIT / Apache-2.0 / Zlib), [`winresource`](https://crates.io/crates/winresource) (MIT).
- **Windows packaging**: [Inno Setup](https://jrsoftware.org/isinfo.php) and Windows SDK `makeappx.exe`.
