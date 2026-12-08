# Accuracy check on a real voice (2026-12-08)

11 memos recorded by the author with the lines in [accuracy-script.md](accuracy-script.md) (line 8 was
skipped), on his everyday microphone, run through `src-tauri/examples/accuracy.rs` on an NVIDIA GPU.
Word error rate = words wrong / words said, ignoring case, accents and punctuation. Numbers written as
digits ("2" for «δύο», "2:30") count as errors, so the rates overstate what a reader would notice.

## The microphone

Very quiet: speech peaked at about 3% of full scale (-30 dBFS), around -46 dBFS on average, where
normal speech peaks near -6 dBFS. On such clips whisper's own language guess sometimes landed on
Spanish or Korean (seen in earlier test memos).

## Run 1: models, levelling, Opus, dictionary words (0.4.0 before fixes)

| Model | Audio | Word error rate |
|---|---|---|
| q5_0 (574 MB) | WAV as recorded | 13.6% |
| q5_0 | WAV levelled | 14.3% |
| q5_0 | Opus | 25.0% |
| q5_0 | Opus + words | 28.6% |
| q8_0 (874 MB, default) | WAV as recorded | 17.1% |
| q8_0 | WAV levelled | 17.1% |
| q8_0 | Opus | 23.6% |
| q8_0 | Opus + words | 28.6% |
| full (1.6 GB) | WAV as recorded | 17.9% |
| full | WAV levelled | 17.1% |
| full | Opus | 22.1% |
| full | Opus + words | 26.4% |

Findings:

- **Model size barely matters.** The three are within 5 words of 140 of each other; full precision is
  not better. q8_0 stays the default (it was also the most reliable on the earlier synthetic set).
- **Levelling does not change WAV accuracy** (whisper normalises loudness itself), but it does make
  playback audible and, see below, keeps the Opus copy good.
- **Opus of quiet audio was worse** (+6-10 points): at -45 dBFS the encoder spends too few bits on
  the voice. This matters for "Transcribe again", which reads the stored Opus file.
- **A bare English word list hurt Greek memos:** two Greek lines came out in Latin letters
  ("Nao, kiso ti Maria...").

## Fixes, and run 2 (q8_0)

1. Recordings are levelled before Opus encoding.
2. For Greek, the dictionary words are put inside a short Greek sentence in the prompt.
3. Automatic language now only chooses between Greek and English on every path.

| Audio | Before | After |
|---|---|---|
| Opus | 23.6% | **15.7%** |
| Opus + words | 28.6% | **15.7%** |

With the words, "αράστ και ταύρι" became "Rust και Tauri". Words that still come out wrong
(Obsidian as «Ξιδιον» or "Oxidian") are what the Dictionary's "Mnemo wrote instead" column is for.
