"""Mnemo speech spike.

Transcribes every audio file in samples/ with each engine and writes results.md.
If samples/<name>.txt exists, it is used as the reference text and WER is reported.

Usage (from spike/):  uv run python run_spike.py [--cpu] [--engines whisper,whisper-prompt,parakeet]
"""

from __future__ import annotations

import argparse
import os
import site
import subprocess
import sys
import tempfile
import time
import unicodedata
from pathlib import Path

HERE = Path(__file__).parent
SAMPLES = HERE / "samples"
AUDIO_EXT = {".wav", ".m4a", ".mp3", ".ogg", ".opus", ".webm", ".flac"}
MIXED_PROMPT = "Σημείωση για το project, το meeting και το deadline. Note about the app και την ιδέα."


def add_cuda_dll_dirs() -> None:
    """pip-installed CUDA libs live under site-packages/nvidia/*/bin on Windows."""
    for sp in site.getsitepackages():
        nv = Path(sp) / "nvidia"
        if nv.is_dir():
            for bin_dir in nv.glob("*/bin"):
                os.add_dll_directory(str(bin_dir))
                os.environ["PATH"] = str(bin_dir) + os.pathsep + os.environ["PATH"]


def to_wav16k(src: Path, tmp: Path) -> Path:
    out = tmp / (src.stem + ".16k.wav")
    subprocess.run(
        ["ffmpeg", "-y", "-loglevel", "error", "-i", str(src), "-ac", "1", "-ar", "16000", str(out)],
        check=True,
    )
    return out


def duration_s(wav: Path) -> float:
    import soundfile as sf

    info = sf.info(str(wav))
    return info.frames / info.samplerate


def normalize(text: str) -> str:
    t = unicodedata.normalize("NFD", text.lower())
    t = "".join(c for c in t if unicodedata.category(c) != "Mn").replace("ς", "σ")
    t = "".join(c if c.isalnum() or c.isspace() else " " for c in t)
    return " ".join(t.split())


class WhisperEngine:
    def __init__(self, device: str, prompt: str | None, language: str | None = None):
        from faster_whisper import WhisperModel

        compute = "float16" if device == "cuda" else "int8"
        self.model = WhisperModel("large-v3-turbo", device=device, compute_type=compute)
        self.prompt = prompt
        self.language = language

    def transcribe(self, wav: Path) -> tuple[str, str]:
        import soundfile as sf

        audio, _ = sf.read(str(wav), dtype="float32")  # already 16 kHz mono; bypasses PyAV decoder
        segments, info = self.model.transcribe(
            audio, language=self.language, initial_prompt=self.prompt, vad_filter=True, beam_size=5
        )
        text = " ".join(s.text.strip() for s in segments)
        return text, f"{info.language} ({info.language_probability:.2f})"


class ParakeetEngine:
    def __init__(self, device: str):
        import onnx_asr

        providers = ["CUDAExecutionProvider", "CPUExecutionProvider"] if device == "cuda" else ["CPUExecutionProvider"]
        from huggingface_hub import snapshot_download

        # Real files in a plain folder: onnxruntime >=1.32 rejects external weights reached via the HF cache's links.
        local = snapshot_download("istupakov/parakeet-tdt-0.6b-v3-onnx", local_dir=HERE / ".models" / "parakeet-v3")
        self.model = onnx_asr.load_model("nemo-parakeet-tdt-0.6b-v3", local, providers=providers)

    def transcribe(self, wav: Path) -> tuple[str, str]:
        return str(self.model.recognize(str(wav))), "auto"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--cpu", action="store_true", help="force CPU")
    ap.add_argument("--engines", default="whisper,whisper-prompt,parakeet")
    args = ap.parse_args()

    files = sorted(p for p in SAMPLES.iterdir() if p.suffix.lower() in AUDIO_EXT)
    if not files:
        print(f"No audio in {SAMPLES}. See README.md.")
        return 1

    device = "cpu" if args.cpu else "cuda"
    if device == "cuda":
        add_cuda_dll_dirs()

    import jiwer

    factories = {
        "whisper": lambda: WhisperEngine(device, None),
        "whisper-prompt": lambda: WhisperEngine(device, MIXED_PROMPT),
        "whisper-el": lambda: WhisperEngine(device, None, "el"),
        "whisper-el-prompt": lambda: WhisperEngine(device, MIXED_PROMPT, "el"),
        "parakeet": lambda: ParakeetEngine(device),
    }
    wanted = [e.strip() for e in args.engines.split(",") if e.strip()]

    with tempfile.TemporaryDirectory() as td:
        wavs = {f: to_wav16k(f, Path(td)) for f in files}
        rows: list[dict] = []
        for name in wanted:
            print(f"== loading {name} on {device}")
            t0 = time.perf_counter()
            try:
                engine = factories[name]()
            except Exception as e:  # one broken engine must not discard the others' results
                print(f"   FAILED to load {name}: {e}")
                continue
            print(f"   loaded in {time.perf_counter() - t0:.1f}s")
            for f, wav in wavs.items():
                dur = duration_s(wav)
                t0 = time.perf_counter()
                text, lang = engine.transcribe(wav)
                secs = time.perf_counter() - t0
                ref_path = f.with_suffix(".txt")
                wer = None
                if ref_path.exists():
                    ref = normalize(ref_path.read_text(encoding="utf-8"))
                    wer = jiwer.wer(ref, normalize(text)) if ref else None
                rows.append(dict(engine=name, file=f.name, dur=dur, secs=secs, lang=lang, wer=wer, text=text))
                print(f"   {f.name}: {secs:.1f}s for {dur:.1f}s audio  WER={wer if wer is None else f'{wer:.1%}'}")
            del engine

    out = HERE / ("results.md" if set(wanted) >= {"whisper", "parakeet"} else f"results-{'+'.join(wanted)}.md")
    def group(fname: str) -> str:
        if fname.startswith("pub-el"):
            return "FLEURS Greek"
        if fname.startswith("pub-en"):
            return "FLEURS English"
        if fname.startswith("syn-"):
            return "Synthetic mixed"
        return "Erik's recordings"

    groups = sorted({group(x["file"]) for x in rows})
    lines = ["# Speech spike results", "", f"Device: {device}", "",
             "WER = word error rate (lower is better). RTF = processing time / audio length (lower is faster).", "",
             "## Summary", "", "| Engine | Group | Files | Avg WER | RTF |", "|---|---|---|---|---|"]
    for name in wanted:
        for g in groups:
            r = [x for x in rows if x["engine"] == name and group(x["file"]) == g]
            if not r:
                continue
            wers = [x["wer"] for x in r if x["wer"] is not None]
            rtf = sum(x["secs"] for x in r) / max(sum(x["dur"] for x in r), 1e-9)
            w = f"{sum(wers)/len(wers):.1%}" if wers else "n/a"
            lines.append(f"| {name} | {g} | {len(r)} | {w} | {rtf:.2f}× |")
    lines += ["", "## Per file", ""]
    for f in files:
        lines.append(f"### {f.name}")
        ref_path = f.with_suffix(".txt")
        if ref_path.exists():
            lines.append(f"- **reference**: {ref_path.read_text(encoding='utf-8').strip()}")
        for x in (x for x in rows if x["file"] == f.name):
            w = "n/a" if x["wer"] is None else f"{x['wer']:.1%}"
            lines.append(f"- **{x['engine']}** (lang {x['lang']}, WER {w}, {x['secs']:.1f}s): {x['text']}")
        lines.append("")
    out.write_text("\n".join(lines), encoding="utf-8")
    print(f"\nWrote {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
