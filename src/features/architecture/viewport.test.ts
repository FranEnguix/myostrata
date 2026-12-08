import { describe, expect, it } from "vitest";

import {
  MAX_ZOOM,
  MIN_FIT_ZOOM,
  MIN_ZOOM,
  ROWS_THRESHOLD,
  contains,
  expand,
  fitTransform,
  intersects,
  pointsBounds,
  showsRows,
  visibleWorld,
  zoomAt,
} from "./viewport";

describe("zoomAt", () => {
  it("keeps the point under the pointer fixed", () => {
    const before = { x: 30, y: -20, k: 0.8 };
    const after = zoomAt(before, 1.3, 200, 150);
    const worldBefore = { x: (200 - before.x) / before.k, y: (150 - before.y) / before.k };
    const worldAfter = { x: (200 - after.x) / after.k, y: (150 - after.y) / after.k };
    expect(after.k).toBeCloseTo(1.04);
    expect(worldAfter.x).toBeCloseTo(worldBefore.x);
    expect(worldAfter.y).toBeCloseTo(worldBefore.y);
  });

  it("stays within the zoom bounds", () => {
    expect(zoomAt({ x: 0, y: 0, k: 3.5 }, 2, 0, 0).k).toBe(MAX_ZOOM);
    expect(zoomAt({ x: 0, y: 0, k: 0.06 }, 0.5, 0, 0).k).toBe(MIN_ZOOM);
  });

  it("never zooms out past a fit below the usual minimum, but can zoom back in", () => {
    const fitted = { x: 0, y: 0, k: 0.02 };
    expect(zoomAt(fitted, 0.5, 0, 0).k).toBe(0.02);
    expect(zoomAt(fitted, 2, 0, 0).k).toBeCloseTo(0.04);
  });
});

describe("fitTransform", () => {
  it("centers the diagram without enlarging a small one", () => {
    const fit = fitTransform({ x: 0, y: 0, width: 200, height: 100 }, 1000, 800);
    expect(fit.k).toBe(1);
    expect(fit.x).toBe(400);
    expect(fit.y).toBe(350);
  });

  it("shrinks a large diagram to the view, below the usual minimum if needed", () => {
    const fit = fitTransform({ x: 0, y: 0, width: 4000, height: 1000 }, 1048, 800);
    expect(fit.k).toBeCloseTo(0.25);
    const huge = fitTransform({ x: 0, y: 0, width: 1_000_000, height: 10 }, 1000, 800);
    expect(huge.k).toBe(MIN_FIT_ZOOM);
  });

  it("ignores an empty view or diagram", () => {
    expect(fitTransform({ x: 0, y: 0, width: 0, height: 0 }, 100, 100)).toEqual({ x: 0, y: 0, k: 1 });
    expect(fitTransform({ x: 0, y: 0, width: 10, height: 10 }, 0, 0)).toEqual({ x: 0, y: 0, k: 1 });
  });
});

describe("culling geometry", () => {
  it("maps the view to world coordinates", () => {
    expect(visibleWorld({ x: -100, y: 50, k: 2 }, 400, 300)).toEqual({ x: 50, y: -25, width: 200, height: 150 });
  });

  it("grows, contains and intersects rectangles", () => {
    const view = { x: 0, y: 0, width: 100, height: 50 };
    const grown = expand(view, 0.5);
    expect(grown).toEqual({ x: -50, y: -25, width: 200, height: 100 });
    expect(contains(grown, view)).toBe(true);
    expect(contains(view, grown)).toBe(false);
    expect(intersects(view, { x: 99, y: 49, width: 10, height: 10 })).toBe(true);
    expect(intersects(view, { x: 100, y: 0, width: 10, height: 10 })).toBe(false);
  });

  it("bounds a polyline", () => {
    expect(
      pointsBounds([
        { x: 5, y: 10 },
        { x: -5, y: 30 },
        { x: 20, y: 0 },
      ]),
    ).toEqual({ x: -5, y: 0, width: 25, height: 30 });
    expect(pointsBounds([])).toEqual({ x: 0, y: 0, width: 0, height: 0 });
  });
});

describe("showsRows", () => {
  it("switches member rows with hysteresis around the threshold", () => {
    expect(showsRows(1, false)).toBe(true);
    expect(showsRows(ROWS_THRESHOLD, false)).toBe(false);
    expect(showsRows(ROWS_THRESHOLD, true)).toBe(true);
    expect(showsRows(ROWS_THRESHOLD * 0.9, true)).toBe(false);
  });
});
