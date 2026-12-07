"""Fetch public test audio into samples/ so the spike can run before Erik records his own.

- FLEURS (google/fleurs, CC-BY-4.0): real read speech with reference text, Greek + English.
  Reads only the needed parquet row groups over HTTP, not whole files.
- Piper TTS (offline voices from rhasspy/piper-voices): synthetic Greek/English *mixed* clips, built by
  splicing Greek and English voice segments. Synthetic = easier than real speech; rough signal only.

Files are prefixed `pub-` (FLEURS) and `syn-` (synthetic) so they never mix up with Erik's recordings.
Usage (from spike/):  uv run python fetch_samples.py [--greek 15] [--english 8]
"""

from __future__ import annotations

import argparse
from pathlib import Path

HERE = Path(__file__).parent
SAMPLES = HERE / "samples"
VOICES = HERE / ".voices"
FLEURS = "datasets/google/fleurs@refs%2Fconvert%2Fparquet/{cfg}/validation/0000.parquet"

def fetch_fleurs(cfg: str, n: int, prefix: str) -> int:
    import pyarrow.parquet as pq
    from huggingface_hub import HfFileSystem

    fs = HfFileSystem()
    written = 0
    with fs.open(FLEURS.format(cfg=cfg), "rb", block_size=4 * 1024 * 1024) as fh:
        pf = pq.ParquetFile(fh)
        for rg in range(pf.num_row_groups):
            table = pf.read_row_group(rg, columns=["id", "audio", "raw_transcription"])
            for row in table.to_pylist():
                audio = row["audio"]
                data = audio.get("bytes")
                if not data:
                    continue
                stem = f"{prefix}-{row['id']}"
                ext = Path(audio.get("path") or "x.wav").suffix or ".wav"
                (SAMPLES / f"{stem}{ext}").write_bytes(data)
                (SAMPLES / f"{stem}.txt").write_text(row["raw_transcription"].strip(), encoding="utf-8")
                written += 1
                if written >= n:
                    return written
    return written


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--greek", type=int, default=15)
    ap.add_argument("--english", type=int, default=8)
    args = ap.parse_args()
    SAMPLES.mkdir(exist_ok=True)
    print("FLEURS Greek:", fetch_fleurs("el_gr", args.greek, "pub-el"))
    print("FLEURS English:", fetch_fleurs("en_us", args.english, "pub-en"))
    print("Synthetic mixed clips: run synth_mixed.py (separate env, see README)")


if __name__ == "__main__":
    main()
