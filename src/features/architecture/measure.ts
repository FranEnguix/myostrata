/**
 * Box geometry of diagram components from their text. Sizes follow the
 * actual text (with a canvas when available, an estimate otherwise) so that
 * nothing meaningful is cropped; long signatures are shortened with an
 * ellipsis and stay complete in tooltips and details.
 */
import { stereotypeOf, visibilityMarker, type Row, type VisualNode } from "./model";

export const BOX = {
  minWidth: 150,
  maxWidth: 440,
  padX: 10,
  stereotype: 14,
  name: 20,
  headerPad: 8,
  row: 18,
  compartmentPad: 4,
  emptyCompartment: 8,
  /** Space kept for the status badge in the header. */
  badge: 22,
} as const;

/** The bundled diagram fonts (see `--font-diagram` in tokens.css), the same in exports. */
export const FONTS = {
  name: "600 13.5px 'IBM Plex Sans', system-ui, sans-serif",
  row: "12px 'IBM Plex Mono', ui-monospace, monospace",
  label: "11px 'IBM Plex Sans', system-ui, sans-serif",
} as const;

/** Every face the diagram draws with, so all of them are loaded before text is measured. */
const FACES = [FONTS.name, FONTS.row, FONTS.label, `italic ${FONTS.name}`, `italic ${FONTS.row}`];

let fontsReady: Promise<void> | null = null;
/** Bumped when the fonts finish loading: widths measured before then are dropped. */
let fontEpoch = 0;

/**
 * Loads the bundled diagram fonts once. Layout waits for them, since boxes
 * are sized from measured text; a font that fails to load leaves the
 * fallback in place rather than blocking the diagram.
 */
export function diagramFonts(): Promise<void> {
  fontsReady ??= (async () => {
    const fonts = typeof document !== "undefined" && "fonts" in document ? document.fonts : null;
    if (!fonts) return;
    await Promise.all(FACES.map((face) => fonts.load(face))).catch(() => undefined);
    fontEpoch += 1;
  })();
  return fontsReady;
}

export type FontRole = keyof typeof FONTS;
export type TextMeasure = (text: string, font: FontRole) => number;

/** Average glyph widths used when no canvas can measure text. */
const ESTIMATE: Record<FontRole, number> = { name: 7.6, row: 7.2, label: 6.2 };

export function createMeasure(): TextMeasure {
  let context: CanvasRenderingContext2D | null = null;
  try {
    context = typeof document === "undefined" ? null : document.createElement("canvas").getContext("2d");
  } catch {
    context = null;
  }
  const cache = new Map<string, number>();
  let epoch = fontEpoch;
  return (text, font) => {
    if (epoch !== fontEpoch) {
      cache.clear();
      epoch = fontEpoch;
    }
    const key = `${font}\u0000${text}`;
    const known = cache.get(key);
    if (known !== undefined) return known;
    let width = text.length * ESTIMATE[font];
    if (context) {
      context.font = FONTS[font];
      width = context.measureText(text).width;
    }
    if (cache.size > 50_000) cache.clear();
    cache.set(key, width);
    return width;
  };
}

/** `text` shortened with an ellipsis to fit `width`. */
export function fit(text: string, width: number, font: FontRole, measure: TextMeasure): string {
  if (measure(text, font) <= width) return text;
  let low = 0;
  let high = text.length;
  while (low < high) {
    const mid = Math.ceil((low + high) / 2);
    if (measure(`${text.slice(0, mid)}…`, font) <= width) low = mid;
    else high = mid - 1;
  }
  return `${text.slice(0, low)}…`;
}

export function rowLabel(row: Row): string {
  return `${visibilityMarker(row.visibility)} ${row.text.replace(/\s+/g, " ").trim()}`;
}

export function nameLabel(visual: VisualNode): string {
  switch (visual.type) {
    case "symbol": {
      const params = visual.node.typeParameters.length ? `<${visual.node.typeParameters.join(", ")}>` : "";
      return `${visual.node.name}${params}`;
    }
    case "external":
      return visual.external.path[visual.external.path.length - 1] ?? visual.external.id;
    case "aggregate":
      return visual.group.label;
  }
}

export function stereotypeLabel(visual: VisualNode): string | null {
  switch (visual.type) {
    case "symbol":
      return stereotypeOf(visual.node);
    case "external":
      return "«external»";
    case "aggregate":
      return `«${visual.group.kind}»`;
  }
}

export interface BoxGeometry {
  width: number;
  height: number;
  /** Height of the name area, stereotype included. */
  header: number;
  attributes: Row[];
  operations: Row[];
  /** Heights of the attribute and operation compartments (0 if absent). */
  attributesHeight: number;
  operationsHeight: number;
}

function compartmentHeight(rows: number): number {
  return rows === 0 ? BOX.emptyCompartment : rows * BOX.row + 2 * BOX.compartmentPad;
}

export function boxGeometry(visual: VisualNode, measure: TextMeasure): BoxGeometry {
  const stereotype = stereotypeLabel(visual);
  const header = BOX.headerPad + (stereotype ? BOX.stereotype : 0) + BOX.name;
  const textWidths = [measure(nameLabel(visual), "name") + BOX.badge];
  if (stereotype) textWidths.push(measure(stereotype, "label"));
  if (visual.type !== "symbol") {
    const width = clampWidth(Math.max(...textWidths, measure(aggregateLine(visual), "label")) + 2 * BOX.padX);
    return {
      width,
      height: header + (visual.type === "aggregate" ? BOX.row + BOX.compartmentPad : BOX.compartmentPad),
      header,
      attributes: [],
      operations: [],
      attributesHeight: 0,
      operationsHeight: 0,
    };
  }
  const attributes = visual.rows.filter((r) => r.compartment === "attributes");
  const operations = visual.rows.filter((r) => r.compartment === "operations");
  const placeholder = visual.node.membersOmitted ? 1 : 0;
  for (const row of visual.rows) textWidths.push(measure(rowLabel(row), "row"));
  const width = clampWidth(Math.max(...textWidths) + 2 * BOX.padX);
  const attributesHeight = compartmentHeight(attributes.length + placeholder);
  const operationsHeight = compartmentHeight(operations.length);
  return {
    width,
    height: header + attributesHeight + operationsHeight,
    header,
    attributes,
    operations,
    attributesHeight,
    operationsHeight,
  };
}

function clampWidth(width: number): number {
  return Math.ceil(Math.min(BOX.maxWidth, Math.max(BOX.minWidth, width)));
}

/** The second line of an aggregate or external box. */
export function aggregateLine(visual: VisualNode): string {
  if (visual.type === "aggregate") {
    const s = visual.group.summary;
    const changed = s.added + s.deleted + s.modified + s.relocated;
    const parts = [`${visual.components} ${visual.components === 1 ? "component" : "components"}`];
    if (changed) parts.push(`${changed} changed`);
    if (s.unknown) parts.push(`${s.unknown} unknown`);
    return parts.join(" · ");
  }
  if (visual.type === "external") return visual.external.library;
  return "";
}
