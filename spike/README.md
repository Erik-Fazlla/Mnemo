# Speech spike

Goal: pick Mnemo's transcription engine using **your** voice, on **your** GPU.

## 1. Record ~10 samples

Use Windows Sound Recorder (or your phone) and save the files into `samples/`. Aim for 15–60 s each, spoken
the way you would capture a real thought:

| # | Content |
|---|---|
| 1–3 | Greek only |
| 4–5 | English only |
| 6–9 | **Mixed**: Greek sentences with English words/terms (app, deadline, meeting, names) and at least one full switch mid-sentence |
| 10 | Noisy/quiet: mumbled or with background noise |

For each file, optionally add a `.txt` with the same name holding exactly what you said
(e.g. `06-mixed.m4a` + `06-mixed.txt`). With it, the script calculates word error rate; without it, you
judge the output by eye.

`samples/` is git-ignored — your recordings stay on your PC.

### Public samples (no recording needed)

```powershell
uv run python fetch_samples.py
uv run --no-project --with piper-tts --with huggingface-hub python synth_mixed.py
```

- `pub-el-*` / `pub-en-*`: real read speech from Google FLEURS (CC-BY-4.0) with reference text.
- `syn-mixed-*`: synthetic Greek/English switches spliced from two offline Piper voices. Cleaner than
  real speech, so treat as a rough signal; your own mixed recordings decide.

Piper runs in a separate throwaway env: its CPU onnxruntime breaks the GPU onnxruntime used by Parakeet.

## 2. Run

```powershell
cd D:\Projects\Owned\Mnemo\spike
uv run python run_spike.py
```

First run downloads Python packages (~1.5 GB incl. CUDA libraries) and the two models
(Whisper large-v3-turbo ~1.6 GB, Parakeet v3 ~0.7 GB) from PyPI/Hugging Face. If CUDA fails to load,
`--cpu` runs everything on the CPU (slower but same accuracy).

## 3. Read

`results.md`: average WER and speed per engine, then each file's output side by side.
