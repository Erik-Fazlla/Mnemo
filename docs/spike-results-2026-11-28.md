# Speech spike — round 1 (public data)

_2026-11-28 · RTX 2060 SUPER, CUDA, fp16 · raw output: `spike/results*.md` (git-ignored)_

## Data

- 15 Greek + 8 English clips of real read speech from Google FLEURS (validation split), with reference text.
- 4 synthetic Greek↔English clips spliced from two Piper voices (`el_GR-rapunzelina-low`, `en_US-lessac-medium`).
- **Not yet tested:** Erik's own voice and real spontaneous code-switching.

## Results (WER, lower is better)

| Engine | Greek | English | Synthetic mixed | Speed (RTF) |
|---|---|---|---|---|
| Whisper large-v3-turbo, auto language | **11.6%** | 11.4% | 100% | 0.07–0.14× |
| Whisper + mixed el/en prompt | 13.3% | 20.2% | 78% | ~0.1–0.26× |
| Whisper forced `el` | 11.6% | 76.2% | 77% | ~0.08× |
| Whisper forced `el` + prompt | 13.3% | 29.5% | 75% | ~0.1× |
| Parakeet TDT 0.6B v3 | 31.1% | **7.0%** | 54% | 0.11–0.35× |

## Reading

1. **Greek decides it: Whisper large-v3-turbo is the v1 engine.** Its Greek is ~3× more accurate than
   Parakeet's on real speech. Parakeet is better at English but Greek is the main language.
2. **Keep language on Auto.** Forcing Greek ruins English memos (76% WER); the prompt hurts English too.
   Settings will offer Auto / Greek / English for users who only speak one.
3. **The synthetic mixed clips are not decision-grade.** The Greek Piper voice is low quality and the splice
   between two different voices is unnatural; every engine fails, and Whisper even drops clean Greek parts.
   Real mixed recordings from Erik are still needed before calling code-switching solved.
4. **Speed is a non-issue:** ~0.1× real time → a 60 s memo transcribes in ~6 s on this GPU.
5. **Whisper hallucination loops** appeared ("Δημιθώ δημιθώ δημιθώ…"). Mitigations for the app: VAD on,
   `condition_on_previous_text = false`, and a repeated-n-gram detector that retries with a higher
   temperature or flags the memo for review.

## Next

- Round 2 with Erik's ~10 recordings (incl. 4 real mixed). If mixed WER on Whisper stays bad, test a
  hybrid: Whisper for Greek-detected segments, Parakeet for English-detected segments.
- Rust side: whisper.cpp via `whisper-rs` should match faster-whisper's accuracy (same weights); verify
  speed on CUDA once the Tauri app runs.
