// Pure waveform maths, kept apart from the component so it can be unit-tested.

/** Peak-preserving resample of 0–255 points to exactly `n` bars. */
export function resample(points: number[], n: number): number[] {
  if (!points.length) return Array(n).fill(0);
  return Array.from({ length: n }, (_, i) => {
    const start = Math.floor((i * points.length) / n);
    const end = Math.max(start + 1, Math.floor(((i + 1) * points.length) / n));
    let m = 0;
    for (let j = start; j < end && j < points.length; j++) m = Math.max(m, points[j]);
    return m;
  });
}

const MIN_BAR = 3;

/** Pixel height of a bar for a 0–255 value in a waveform `height` px tall. */
export function barHeight(v: number, height: number): number {
  return Math.max(MIN_BAR, Math.round((v / 255) * height));
}

/** Fraction 0..1 for a pointer at clientX over an element starting at `left`, `width` wide. */
export function seekFraction(clientX: number, left: number, width: number): number {
  if (width <= 0) return 0;
  return Math.min(1, Math.max(0, (clientX - left) / width));
}
