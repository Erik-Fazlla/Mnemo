"""Make synthetic Greek/English mixed clips with offline Piper voices (rhasspy/piper-voices).

Runs in its own throwaway env because piper's CPU onnxruntime clashes with onnxruntime-gpu:
  uv run --no-project --with piper-tts --with huggingface-hub python synth_mixed.py
"""

from __future__ import annotations

import subprocess
import tempfile
import wave
from pathlib import Path

HERE = Path(__file__).parent
SAMPLES = HERE / "samples"
VOICES = HERE / ".voices"

MIXED = [
    [("el", "Θέλω να φτιάξω ένα"), ("en", "dashboard"), ("el", "για το project, πριν το"), ("en", "deadline"), ("el", "της Παρασκευής.")],
    [("el", "Να θυμηθώ να στείλω"), ("en", "email"), ("el", "στον Νίκο για το"), ("en", "meeting"), ("el", "της Δευτέρας.")],
    [("en", "Quick idea:"), ("el", "η εφαρμογή να κρατάει το"), ("en", "context"), ("el", "από το παράθυρο που ήμουν.")],
    [("el", "Δεν ξέρω αν το"), ("en", "Whisper model is good enough"), ("el", "για ελληνικά, πρέπει να το τεστάρω.")],
]
VOICE_FILES = {
    "el": "el/el_GR/rapunzelina/low/el_GR-rapunzelina-low",
    "en": "en/en_US/lessac/medium/en_US-lessac-medium",
}


def voice(lang: str):
    from huggingface_hub import hf_hub_download
    from piper import PiperVoice

    base = VOICE_FILES[lang]
    onnx = hf_hub_download("rhasspy/piper-voices", base + ".onnx", local_dir=VOICES)
    hf_hub_download("rhasspy/piper-voices", base + ".onnx.json", local_dir=VOICES)
    return PiperVoice.load(onnx)


def synth(v, text: str, out: Path) -> None:
    with wave.open(str(out), "wb") as wf:
        if hasattr(v, "synthesize_wav"):
            v.synthesize_wav(text, wf)
        else:
            v.synthesize(text, wf)


def make_mixed() -> int:
    voices = {lang: voice(lang) for lang in VOICE_FILES}
    with tempfile.TemporaryDirectory() as td:
        for i, parts in enumerate(MIXED, 1):
            segs = []
            for j, (lang, text) in enumerate(parts):
                seg = Path(td) / f"{i}-{j}.wav"
                synth(voices[lang], text, seg)
                segs.append(seg)
            inputs = sum((["-i", str(s)] for s in segs), [])
            filt = "".join(f"[{k}:a]aresample=16000,aformat=channel_layouts=mono[a{k}];" for k in range(len(segs)))
            filt += "".join(f"[a{k}]" for k in range(len(segs))) + f"concat=n={len(segs)}:v=0:a=1[out]"
            out = SAMPLES / f"syn-mixed-{i:02d}.wav"
            subprocess.run(["ffmpeg", "-y", "-loglevel", "error", *inputs, "-filter_complex", filt, "-map", "[out]", str(out)], check=True)
            (SAMPLES / f"syn-mixed-{i:02d}.txt").write_text(" ".join(t for _, t in parts), encoding="utf-8")
    return len(MIXED)


if __name__ == "__main__":
    SAMPLES.mkdir(exist_ok=True)
    print("Synthetic mixed:", make_mixed())
