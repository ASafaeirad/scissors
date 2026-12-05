<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./logo-light.png" />
    <img src="./logo-dark.png" width="256" height="256" alt="Scissors logo" />
  </picture>
  <h1>Scissors</h1>
</div>

**Scissors** is a native desktop media converter and editor for FFmpeg, written in Rust
with a GPUI-CE interface. Arrange video, audio, and image clips on a timeline, tune
codec, filter, and metadata settings, and export with live progress.

<br />
<div align="center">
  <img src="./preview.png" alt="Scissors Application Preview" width="800" />
</div>
<br />

## Quick start

Install Rust and the native libraries listed in [CONTRIBUTING.md](CONTRIBUTING.md), then:

```bash
cargo xtask setup-ffmpeg     # download FFmpeg and FFprobe
cargo xtask run              # build and launch the app
cargo xtask build --release  # optimized binary at target/release/scissors
```

To use your own FFmpeg, set `SCISSORS_FFMPEG_PATH` and `SCISSORS_FFPROBE_PATH`, or set
`SCISSORS_USE_SYSTEM_MEDIA_TOOLS=1` to use the tools on `PATH`.

Run `cargo xtask ci` before submitting changes. See [CONTRIBUTING.md](CONTRIBUTING.md)
for details.

## License

GPLv3. See [LICENSE](LICENSE). FFmpeg is licensed under
[GPLv3](https://www.ffmpeg.org/legal.html).
