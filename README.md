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

## Clean up speech

On the timeline, choose **Clean up speech** to open a full-screen review of the main
video track (V1). Pick what to look for, then **Start scan**:

- **Pauses** uses FFmpeg to find silences below −35 dB and empty space between clips.
  Choose the shortest pause to flag (0.5, 1 or 2 s). With **Shorten, don't remove**,
  Scissors leaves 0.2 s of each pause so speech doesn't sound rushed.
- **Filler words** transcribes the audio with Whisper and matches your list. The
  starting list is «مثلا، درواقع، اِ، عه، اوکی». Add words with **Add a word**
  (commas or one per line). Scissors matches whole words and variants like «مثلاً»,
  «در واقع» and “OK”. It also flags short isolated sounds and restarts like
  «از دو، از دولاپر» as **unsure**. Check those by hand.

While the scan runs you can go back and keep editing. **Stop scan** returns to setup.

In review, the transcript shows every suggestion in place. Click a mark to review it,
or a word to jump to it. For each suggestion, **Listen** plays it with two seconds of
context and **Hear it cut** plays the same stretch without it. **Keep** and **Remove**
stage your choice. Keys: Space listens, ←/→ step, K keeps, X removes, Ctrl+Z undoes
a choice. Turning a word chip off keeps every match of that word.

Nothing changes on the timeline until **Apply N cuts**, which cuts every staged
removal from V1 as one undo step and shifts later V1 clips left. Other tracks stay
in place, so check sync with separate audio or overlays. Back keeps the scan for
later; Cancel discards it. If the clips on V1 change, scan again.

Timing and transcription are approximate. Whisper may omit hesitations or mistake
part of a word for a filler. Scissors checks the first selected audio stream of each
unmuted V1 video clip.

Persian recognition runs locally. Make `uv` available on the app's `PATH` for the
first scan to fetch Python 3.13, faster-whisper and the multilingual `small` model.
On a compatible NVIDIA system, enable **NVIDIA GPU** before scanning to use the
larger `turbo` model and CUDA 12 libraries. These are downloaded on first use.
The GPU choice lasts for the current project session. If it fails, turn it off
and scan again on the CPU.

Alternatively, set `SCISSORS_WHISPER_PYTHON` to a Python interpreter with
`faster-whisper==1.2.1` installed. Set `SCISSORS_WHISPER_MODEL` to a local
CTranslate2 model directory or another multilingual model name to override the
default. Audio stays on the computer. The scan uses temporary mono audio files
(about 115 MB per hour) and deletes them and the temporary transcripts when the
scan finishes or is cancelled. Gap detection works without a speech model.

## License

GPLv3. See [LICENSE](LICENSE). FFmpeg is licensed under
[GPLv3](https://www.ffmpeg.org/legal.html).
