# Resurface my thoughts — design note (2026-12-10)

Four parts: weekly digest, "Remember this?", search by meaning, and combining that with today's
accent-insensitive search. Rules that do not change: everything local and offline (one-time model
download only), the meaning model is optional and small with a plain-search fallback, and nothing
may slow or risk recording (audio is saved first, always).

## 1. Weekly digest

- A "This week" view in the main window (opened from the sidebar header / tray). Mon–Sun, local
  time, with ‹ › to step back through earlier weeks.
- Shows: memo count (and minutes spoken), main topics, memos with reminders (upcoming and done),
  and the busiest day.
- **Topics** are computed locally from the week's transcripts: words are folded (accents, case,
  final sigma, the same as search), Greek + English stopwords and filler («λοιπόν», "like") are
  dropped, and the terms that appear in the most memos win (needs ≥ 2 memos). Up to 6 chips;
  clicking one searches for it. Deterministic, works without the meaning model.
- **Notification**: setting "Weekly digest notification" (off by default). Sunday 18:00, or at the
  next start if the PC was off; never twice for the same week (last-sent week stored in
  settings). Text: "This week: 14 memos. Topics: pricing, Nikos, dashboard." Clicking opens the view.
  Skipped for weeks with no memos.

## 2. "Remember this?"

- A small section at the top of the list (and in the digest view): one memo from about a week
  ago, a month ago and a year ago. Windows: 7 ± 1 days, 30 ± 3 days, 365 ± 7 days; the memo
  nearest the target wins, deleted and empty ones excluded. Missing slots are simply not shown.
- Can be hidden (×), which hides it until the next day. Setting to turn it off.

## 3. Search by meaning

- Model: **multilingual-e5-small, int8 ONNX** (118 MB + 17 MB tokenizer), 384-dimension
  vectors, trained on 100 languages including Greek; mixed Greek/English text works because the
  vocabulary is shared. Run with `ort` (ONNX Runtime, linked statically, CPU only) and
  `tokenizers`. No GPU needed: one memo embeds in a few milliseconds.
- **Optional download** in Settings → Data: "Search by meaning (135 MB)". Same downloader as the
  speech model (resume, SHA-256 check, `.part`). Not installed → plain search only, and the UI
  says nothing more than an offer in Settings.
- **Index**: table `memo_vectors(memo_id PRIMARY KEY, model TEXT, dim INT, vec BLOB)` (f32 little
  endian, normalised). Filled by a background indexer that only runs when the transcription
  worker is idle and nothing is recording, a few memos at a time; new and edited memos are
  (re)embedded when they're saved. Deleting the model deletes the vectors.
- Text embedded: `passage: ` + transcript (first 512 tokens). Query: `query: ` + text.
- **Ranking**: brute-force cosine over all vectors (thousands of memos = well under 10 ms).

## 4. Combined search

- Plain matches (today's search, unchanged) come first, in their current order.
- Then meaning matches above a similarity threshold (tuned on a small Greek/English test set,
  e.g. "pricing" ↔ "how much should I charge", «τιμολόγηση» ↔ "price"), not already in the list,
  labelled "Similar". Max 20.
- If the model isn't installed or fails to load, the "Similar" part is simply absent.

## Out of scope

Clustering, summaries written by an LLM, anything online.
