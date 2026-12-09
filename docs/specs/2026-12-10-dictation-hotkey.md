# Dictation hotkey (Feature A)

Date: 2026-12-10. Status: approved by Erik as part of the two-feature request (A first, then B "Resurface").

## Goal

A second global hotkey. Hold or tap it, speak, and the transcript is typed into the app that has
the cursor (browser, chat, editor) instead of becoming a memo. Speed matters most.

## Behaviour

- Same hold-to-talk / tap-to-toggle as the memo hotkey (a second `HotkeyMachine`), same Whisper
  engine, same dictionary corrections. Keyboard shortcut or mouse button, like the memo hotkey.
- Only one recording at a time. While a memo records, the dictation key does nothing (and the
  other way round). The tray toggle and Esc act on whichever recording is running.
- Default hotkey `Ctrl+Shift+Space`. It must differ from the memo hotkey (checked on save, and
  at startup: if it clashes or is taken, dictation stays off and a notice says so).
- Setting "Also save dictations to the library", off by default.

## Speed

1. Key down: the worker is asked to load the model now (if it was unloaded after 10 idle
   minutes), so loading overlaps with speaking.
2. Key up: the clip goes to the worker on a priority slot, ahead of the memo queue.
3. If a memo is being transcribed at that moment, it is aborted (Whisper abort callback) and put
   back in the queue without using up an attempt; the dictation runs first.
4. Short clips use the fast paths that already exist (short CPU encoder context).
5. The time from key up to paste is logged (`dictation typed in N ms`).

## Typing the text

- Wait until Ctrl/Alt/Shift/Win are released (max 1 s), so the paste isn't read as Ctrl+Alt+V.
- Save the clipboard (every memory-backed format, so text, images and copied files survive), put
  the text on it, marked so Windows clipboard history skips it, send Ctrl+V, wait 250 ms, then
  put the old clipboard back. If something else changed the clipboard meanwhile, leave it alone.
- A trailing space is added so dictations in a row don't run together.
- Before pasting, check the target window: if its process runs at a higher integrity level
  (as administrator), Windows silently drops our keystrokes. Then the text stays on the
  clipboard and the overlay says "Can't type into this app (it runs as administrator). Press
  Ctrl+V to paste."

## Feedback (overlay pill)

- Recording: same pill as memos, with the label "Dictation".
- After key up: "Writing…" until the text is typed, then the pill closes.
- Nothing heard: "Didn't catch that". Errors: a short message for 3 s.

## Safety

- Dictation audio is written to `<data>/dictation/<id>.wav` while recording (same recorder).
- Off (default): the file is deleted once the text is typed.
- On: the clip becomes a normal memo (moved into `audio/`), saved with its transcript directly;
  no reminder is created from dictated text.
- If transcription fails or the model isn't installed, the clip is saved as a normal queued
  memo instead, so nothing said is ever lost, and the overlay says so.
- The memo flow is untouched except for the abort-and-requeue in step 3, which never loses a
  memo (the row stays `queued`, the audio is already on disk).

## Not in scope

Streaming partial text while speaking; typing character by character; per-app rules.
