import { describe, expect, it } from "vitest";
import { barHeight, resample, seekFraction } from "./waveform";

describe("resample", () => {
  it("returns exactly n bars", () => {
    expect(resample([10, 20, 30, 40], 2)).toEqual([20, 40]);
    expect(resample([10, 20, 30, 40], 8)).toHaveLength(8);
  });
  it("keeps the peak of each group", () => {
    expect(resample([0, 255, 0, 0], 2)).toEqual([255, 0]);
  });
  it("handles empty input", () => {
    expect(resample([], 4)).toEqual([0, 0, 0, 0]);
  });
});

describe("barHeight", () => {
  it("never draws a bar thinner than the minimum", () => {
    expect(barHeight(0, 40)).toBe(3);
    expect(barHeight(255, 40)).toBe(40);
  });
});

describe("seekFraction", () => {
  it("maps a click position to 0..1 and clamps", () => {
    expect(seekFraction(50, 0, 200)).toBe(0.25);
    expect(seekFraction(-10, 0, 200)).toBe(0);
    expect(seekFraction(500, 0, 200)).toBe(1);
  });
  it("is 0 for a zero-width element", () => {
    expect(seekFraction(10, 0, 0)).toBe(0);
  });
});
