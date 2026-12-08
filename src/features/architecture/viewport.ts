/**
 * Pan and zoom of the diagram: a screen point is `world * k + (x, y)`.
 * Pure functions, so that zoom bounds, fitting and culling are testable.
 */
import type { Rect } from "./layout";

export interface Transform {
  x: number;
  y: number;
  k: number;
}

export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 4;
/** Fitting a huge diagram may go below the usual minimum, down to this. */
export const MIN_FIT_ZOOM = 0.01;
export const ZOOM_STEP = 1.3;
/** Pointer travel, in logical pixels, before a press becomes a pan. */
export const PAN_THRESHOLD = 4;
const FIT_MARGIN = 24;

export const IDENTITY: Transform = { x: 0, y: 0, k: 1 };

export function clampZoom(k: number, floor = MIN_ZOOM): number {
  return Math.min(MAX_ZOOM, Math.max(Math.min(floor, MIN_ZOOM), k));
}

/** Zooms by `factor` keeping the screen point `(px, py)` fixed. */
export function zoomAt(t: Transform, factor: number, px: number, py: number, floor = MIN_ZOOM): Transform {
  const k = clampZoom(t.k * factor, Math.min(floor, t.k));
  const ratio = k / t.k;
  return { k, x: px - (px - t.x) * ratio, y: py - (py - t.y) * ratio };
}

/** The transform showing all of `bounds` centered in a `width × height` view, never above `maxK` (1×). */
export function fitTransform(bounds: Rect, width: number, height: number, maxK = 1): Transform {
  if (bounds.width <= 0 || bounds.height <= 0 || width <= 0 || height <= 0) return IDENTITY;
  const k = Math.max(
    MIN_FIT_ZOOM,
    Math.min(maxK, (width - 2 * FIT_MARGIN) / bounds.width, (height - 2 * FIT_MARGIN) / bounds.height),
  );
  return {
    k,
    x: (width - bounds.width * k) / 2 - bounds.x * k,
    y: (height - bounds.height * k) / 2 - bounds.y * k,
  };
}

/** The world rectangle visible through a `width × height` view. */
export function visibleWorld(t: Transform, width: number, height: number): Rect {
  return { x: -t.x / t.k, y: -t.y / t.k, width: width / t.k, height: height / t.k };
}

/** `rect` grown by `fraction` of its size on every side. */
export function expand(rect: Rect, fraction: number): Rect {
  const dx = rect.width * fraction;
  const dy = rect.height * fraction;
  return { x: rect.x - dx, y: rect.y - dy, width: rect.width + 2 * dx, height: rect.height + 2 * dy };
}

export function contains(outer: Rect, inner: Rect): boolean {
  return (
    inner.x >= outer.x &&
    inner.y >= outer.y &&
    inner.x + inner.width <= outer.x + outer.width &&
    inner.y + inner.height <= outer.y + outer.height
  );
}

export function intersects(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

/** Bounding box of a polyline. */
export function pointsBounds(points: readonly { x: number; y: number }[]): Rect {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const p of points) {
    minX = Math.min(minX, p.x);
    minY = Math.min(minY, p.y);
    maxX = Math.max(maxX, p.x);
    maxY = Math.max(maxY, p.y);
  }
  if (minX === Infinity) return { x: 0, y: 0, width: 0, height: 0 };
  return { x: minX, y: minY, width: maxX - minX, height: maxY - minY };
}

/**
 * Detail level with hysteresis around the semantic-zoom threshold, so that
 * member rows do not flicker while zooming near it.
 */
export const ROWS_THRESHOLD = 0.85;
const HYSTERESIS = 0.05;

export function showsRows(k: number, previous: boolean): boolean {
  return previous ? k >= ROWS_THRESHOLD * (1 - HYSTERESIS) : k >= ROWS_THRESHOLD * (1 + HYSTERESIS);
}
