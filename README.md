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

## Speech recognition setup

Persian recognition runs locally. Make `uv` available on the app's `PATH`, then choose
**Download the model** when Scissors asks for it. That fetches Python 3.13, faster-whisper and the
multilingual `small` model. On a compatible NVIDIA system, open **Details** and pick **NVIDIA GPU**
to use the larger `turbo` model and CUDA 12 libraries instead. Nothing is downloaded until you press
the button, and a scan never downloads anything. The GPU choice lasts for the current project
session. If it fails, pick **Processor** and scan again.

Alternatively, set `SCISSORS_WHISPER_PYTHON` to a Python interpreter with
`faster-whisper==1.2.1` installed. Set `SCISSORS_WHISPER_MODEL` to a local
CTranslate2 model directory or another multilingual model name to override the
default. Audio stays on the computer. The scan uses temporary mono audio files
(about 115 MB per hour) and deletes them and the temporary transcripts when the
scan finishes or is cancelled. Finding pauses works without a speech model.

### Choose clips for speech cleanup

Choose **AI Assistant**, then **Clean up speech**, and check the clips of V1 to scan. Each card shows
its start time, so you can pick individual uses of the same file. Scissors starts with every clip
that has sound unless you selected multiple V1 clips in the editor. Choose **Use timeline selection**
to scan a single highlighted clip, or **Clear all** to start with none.

Skipped clips are excluded from transcription and cuts. Gaps next to them stay
intact. Applying cuts moves later clips on V1 earlier, including skipped clips.

### Decide what to cut

Nothing is cut until you mark it and apply the draft. The review takes one type at a time: pauses
first, then short sounds that may be a filler word, and filler words last. Undecided marks of the
other types stay hidden until their turn, and you can switch types whenever you like.

**Cuts** lists what was found in groups. Decide about a whole group, or review it one by one with
the keys K (keep), R (mark for removal), L (review later), P (preview the cut) and O (play the
original). The up and down arrows step, and Ctrl+Z takes back the last decision.
**Transcript** shows the same suggestions in the text, and **Review on the timeline** shows them on V1.
There, **Remove all** cuts one type and goes on with the next.

**Draft** plays V1 with the marked cuts gone and lets you hear every join. **Apply** writes the cuts
to V1 as editable clips in one step that you can undo. Drag the clip edges to bring back part of a
word. The original media stays intact.

### Resume a speech cleanup

**Save project** and autosave include Clean up speech progress. Reopen the project and choose
**AI Assistant** to resume the scan or review where you stopped. Completed clips
and three-minute transcription sections are saved. An unfinished section starts
again, and Scissors prepares the audio again for unfinished clips.

Use **Back to editor** to keep a review for later. The project file includes the
transcript, filler list, pause timings and decisions until you apply the cuts or
discard the review and save. If you edit a clip after the scan, its suggestions are hidden until you
choose **Check it again**. The decisions about the other clips stay.

## Edit a livestream

Choose **AI Assistant**, then **Edit a livestream** on the timeline to shorten a long recording
section by section. Speech is transcribed like in speech cleanup. A language model in
[Ollama](https://ollama.com) then reads the transcript, on your computer as well. Scissors picks
both models for your hardware and shows them under **Details**. To install the language model
yourself, run the one that is named there:

```bash
ollama pull gemma4:12b-it-qat   # 7 GB or more of graphics memory, or 24 GB of memory
ollama pull gemma4:e4b-it-qat   # smaller computers
```

Set `SCISSORS_LANGUAGE_MODEL` to use another model, and `OLLAMA_HOST` if Ollama does not listen on
its usual address. Scissors only connects to Ollama on this computer.

## License

GPLv3. See [LICENSE](LICENSE). FFmpeg is licensed under
[GPLv3](https://www.ffmpeg.org/legal.html).
