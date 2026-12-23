"""Download one Faster Whisper model. Scissors runs this only when the user asks for it."""
import os
import sys
from threading import Thread


def watch_parent():
    # Scissors holds this pipe open, and closes it to cancel.
    if not os.read(0, 1):
        os._exit(1)


Thread(target=watch_parent, daemon=True).start()

from faster_whisper import download_model

download_model(sys.argv[1])
os._exit(0)
