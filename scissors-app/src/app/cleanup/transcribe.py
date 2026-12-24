"""Local Persian word timestamps for Scissors' temporary mono PCM files."""
import json
import os
from pathlib import Path
from threading import Thread


def watch_parent():
    # Scissors holds this pipe open for the scan, including when uv wraps Python.
    if not os.read(0, 1):
        os._exit(1)


Thread(target=watch_parent, daemon=True).start()

import numpy as np
from faster_whisper import WhisperModel

device = os.environ.get("SCISSORS_WHISPER_DEVICE", "cpu")
gpu = device == "cuda"
if gpu and os.name == "posix":
    # uv installs the CUDA 12 libraries alongside Python, outside the system
    # loader path. A custom interpreter can also use system CUDA libraries.
    import ctypes
    from importlib.metadata import distribution, PackageNotFoundError

    try:
        cublas = distribution("nvidia-cublas-cu12")
    except PackageNotFoundError:
        pass
    else:
        for lib in ("libcublasLt.so.12", "libcublas.so.12"):
            ctypes.CDLL(str(cublas.locate_file(f"nvidia/cublas/lib/{lib}")))

name = os.environ.get("SCISSORS_WHISPER_MODEL", "turbo" if gpu else "small")
compute_type = "float16" if gpu else "int8"
try:
    model = WhisperModel(name, device=device, compute_type=compute_type, local_files_only=True)
except OSError:
    if os.environ.get("SCISSORS_WHISPER_LOCAL_ONLY") == "1":
        raise
    model = WhisperModel(name, device=device, compute_type=compute_type)

prompt = Path("prompt.txt").read_text(encoding="utf-8")[:300]
# Bound memory on long recordings. The extra context on both sides lets
# Whisper finish a word at a boundary. Only its midpoint owns the result.
rate = 16_000
chunk = 180 * rate
context = 3 * rate
paths = sorted(Path.cwd().glob("*.pcm"), key=lambda path: int(path.stem))
total = sum(path.stat().st_size // 2 for path in paths)
offsets = json.loads(Path("offsets.json").read_text(encoding="utf-8"))
completed = 0
sequence = 0
for path in paths:
    length = path.stat().st_size // 2
    for start in range(offsets[int(path.stem)], length, chunk):
        words = []
        end = min(start + chunk, length)
        left = max(0, start - context)
        right = min(length, end + context)
        samples = np.fromfile(path, dtype="<i2", count=right - left, offset=2 * left)
        segments, _ = model.transcribe(
            samples.astype(np.float32) / 32768.0,
            language=os.environ["SCISSORS_WHISPER_LANGUAGE"],
            beam_size=3,
            temperature=0.0,
            initial_prompt=prompt,
            word_timestamps=True,
            vad_filter=True,
            condition_on_previous_text=False,
            hallucination_silence_threshold=1.0,
        )
        for segment in segments:
            position = min(end, left + segment.end * rate)
            percent = int(100 * (completed + position) / total)
            Path("progress").write_text(str(percent), encoding="ascii")
            for word in segment.words:
                midpoint = left + (word.start + word.end) * rate / 2
                if start <= midpoint < end:
                    words.append(dict(
                        start=left / rate + float(word.start),
                        end=left / rate + float(word.end),
                        text=word.word,
                        probability=round(float(word.probability), 3),
                    ))
        # Publish only whole chunks. The editor can save these while Whisper runs.
        result = dict(clip=int(path.stem), samples=end, complete=end == length, words=words)
        pending = Path("chunk.tmp")
        pending.write_text(json.dumps(result, ensure_ascii=False), encoding="utf-8")
        pending.replace(f"chunk-{sequence}.json")
        sequence += 1
    path.unlink()
    completed += length
