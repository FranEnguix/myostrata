/**
 * Draws a laid-out diagram as one self-contained SVG for export. It follows
 * the screen's drawing (`DiagramLayers.tsx` and the diagram styles) with the
 * colors resolved into presentation attributes, the bundled fonts named,
 * every text escaped, and nothing interactive: no classes, styles, scripts,
 * links, images or external resources, no hover, pin, dimming or controls.
 * The backend checks the result against the same rules before using it.
 */
import { t } from "../../i18n/en-US";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { EdgeStatus } from "../../types/generated/EdgeStatus";
import type { RelationshipKind } from "../../types/generated/RelationshipKind";
import type { Heat } from "../architecture/heat";
import type { DiagramLayout, PlacedEdge, PlacedGroup, PlacedNode, Point, Rect } from "../architecture/layout";
import {
  BOX,
  aggregateLine,
  fit,
  nameLabel,
  rowLabel,
  stereotypeLabel,
  type TextMeasure,
} from "../architecture/measure";
import type { Row } from "../architecture/model";
import { intersects, pointsBounds } from "../architecture/viewport";
import type { Palette } from "./palette";

export const SANS = "'IBM Plex Sans', sans-serif";
export const MONO = "'IBM Plex Mono', monospace";

/** Space around the drawing, in pixels. */
const PAD = 16;
const LINE = 16;
const LEGEND_ROW = 22;

export interface ExportDrawing {
  layout: DiagramLayout;
  /** Only this part of the layout (world coordinates), clipped; all of it when `null`. */
  area: Rect | null;
  palette: Palette;
  measure: TextMeasure;
  heat: Heat | null;
  /** Lightens heat-faded components less, as the setting does on screen. */
  reduceDimming: boolean;
  legend: boolean;
  /** What the export shows, drawn with the legend. */
  scope: string[];
  /** Repository and revision lines, only when the user asks for them. */
  metadata: string[];
  /** Incomplete analysis or layout: drawn even without legend or metadata. */
  warnings: string[];
  transparent: boolean;
  title: string;
}

export interface DrawnExport {
  svg: string;
  width: number;
  height: number;
}

// XML 1.0 allows these characters only; anything else becomes U+FFFD.
// eslint-disable-next-line no-control-regex -- the allowed set names tab, line feed and carriage return.
const NOT_XML = /[^\u0009\u000A\u000D -퟿-�\u{10000}-\u{10FFFF}]/gu;

export function escapeText(text: string): string {
  return text.replace(NOT_XML, "�").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function escapeAttribute(text: string): string {
  return escapeText(text).replace(/"/g, "&quot;");
}

function num(value: number): string {
  return Number.isFinite(value) ? String(Math.round(value * 100) / 100) : "0";
}

type Attributes = Record<string, string | number | null | undefined>;

function attrs(values: Attributes): string {
  let out = "";
  for (const [key, value] of Object.entries(values)) {
    if (value === null || value === undefined) continue;
    out += ` ${key}="${typeof value === "number" ? num(value) : escapeAttribute(value)}"`;
  }
  return out;
}

function el(name: string, values: Attributes, children?: string): string {
  return children === undefined ? `<${name}${attrs(values)}/>` : `<${name}${attrs(values)}>${children}</${name}>`;
}

function text(content: string, values: Attributes): string {
  return el("text", values, escapeText(content));
}

function markerId(kind: RelationshipKind, status: EdgeStatus): string {
  return `m-${kind}-${status}`;
}

function edgeColor(status: EdgeStatus, p: Palette): string {
  return status === "added" ? p.added : status === "removed" ? p.deleted : status === "unknown" ? p.unknown : p.umlLine;
}

function atSource(kind: RelationshipKind): boolean {
  return kind === "composition" || kind === "aggregation";
}

function marker(kind: RelationshipKind, status: EdgeStatus, p: Palette): string {
  const color = edgeColor(status, p);
  const outline = { stroke: color, "stroke-width": 1.25, "stroke-linejoin": "miter" };
  const shape =
    kind === "generalization" || kind === "realization"
      ? el("path", { d: "M1,1 L17,7 L1,13 Z", fill: p.nodeBody, ...outline })
      : kind === "composition"
        ? el("path", { d: "M1,7 L9,2 L17,7 L9,12 Z", fill: color, stroke: color })
        : kind === "aggregation"
          ? el("path", { d: "M1,7 L9,2 L17,7 L9,12 Z", fill: p.nodeBody, ...outline })
          : el("path", { d: "M2,2 L12,7 L2,12", fill: "none", ...outline });
  return el(
    "marker",
    {
      id: markerId(kind, status),
      viewBox: "0 0 18 14",
      refX: kind === "association" || kind === "dependency" ? 12 : 17,
      refY: 7,
      markerWidth: 18,
      markerHeight: 14,
      markerUnits: "userSpaceOnUse",
      orient: "auto-start-reverse",
    },
    shape,
  );
}

function hatch(p: Palette): string {
  return el(
    "pattern",
    { id: "hatch", width: 6, height: 6, patternUnits: "userSpaceOnUse", patternTransform: "rotate(45)" },
    el("rect", { width: 6, height: 6, fill: p.unchangedFill }) +
      el("line", { x1: 0, y1: 0, x2: 0, y2: 6, stroke: p.border, "stroke-width": 2 }),
  );
}

function drawGroup(placed: PlacedGroup, p: Palette, measure: TextMeasure): string {
  const { x, y, width, height, group } = placed;
  const external = group.kind === "external";
  let stroke = external ? p.groupExternalStroke : p.groupStroke;
  let dash: string | undefined;
  if (group.status === "added") stroke = p.added;
  if (group.status === "deleted") {
    stroke = p.deleted;
    dash = "6 4";
  }
  const parts = [
    el("rect", {
      x,
      y,
      width,
      height,
      rx: 6,
      fill: external ? p.groupExternalFill : p.groupFill,
      "fill-opacity": 0.55,
      stroke,
      "stroke-width": 1,
      "stroke-dasharray": dash,
    }),
  ];
  const labelX = x + 10;
  const room = Math.max(0, width - 20);
  const label = fit(group.label, room, "name", measure);
  parts.push(
    text(label, {
      x: labelX,
      y: y + 20,
      "font-family": SANS,
      "font-size": 13.5,
      "font-weight": 600,
      fill: p.textPrimary,
    }),
  );
  const summary = group.group?.summary;
  if (summary) {
    const total =
      summary.added + summary.deleted + summary.modified + summary.relocated + summary.unchanged + summary.unknown;
    const changed = summary.added + summary.deleted + summary.modified + summary.relocated;
    const countsRoom = room - measure(label, "name") - 10;
    if (countsRoom > 40) {
      parts.push(
        text(fit(t.architecture.summary(changed, total), countsRoom, "label", measure), {
          x: labelX + measure(label, "name") + 10,
          y: y + 20,
          "font-family": SANS,
          "font-size": 11,
          fill: p.textSecondary,
        }),
      );
    }
  }
  return parts.join("");
}

function edgePath(points: Point[]): string {
  return points.map((point, i) => `${i === 0 ? "M" : "L"}${num(point.x)},${num(point.y)}`).join("");
}

/** The middle of the polyline's longest segment, where its note goes. */
function annotationPoint(points: Point[]): Point {
  let best = 0;
  let at = points[0] ?? { x: 0, y: 0 };
  for (let i = 1; i < points.length; i += 1) {
    const a = points[i - 1];
    const b = points[i];
    if (!a || !b) continue;
    const length = Math.hypot(b.x - a.x, b.y - a.y);
    if (length > best) {
      best = length;
      at = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    }
  }
  return at;
}

const EDGE_GLYPH: Record<EdgeStatus, string> = { added: "+", removed: "−", unchanged: "", unknown: "?" };

function drawEdge(placed: PlacedEdge, p: Palette, opacity: number | null): string {
  const { edge, points, label } = placed;
  const color = edgeColor(edge.status, p);
  const strong = edge.status === "added" || edge.status === "removed";
  const end = `url(#${markerId(edge.kind, edge.status)})`;
  const parts = [
    el("path", {
      d: edgePath(points),
      fill: "none",
      stroke: color,
      "stroke-width": strong ? 1.75 : 1.25,
      "stroke-dasharray": edge.kind === "realization" || edge.kind === "dependency" ? "6 4" : undefined,
      "marker-start": atSource(edge.kind) ? end : undefined,
      "marker-end": atSource(edge.kind) ? undefined : end,
    }),
  ];
  const count = edge.edgeIds.length > 1 ? `×${edge.edgeIds.length}` : "";
  const note = [EDGE_GLYPH[edge.status], count].filter(Boolean).join(" ");
  if (note) {
    const at = annotationPoint(points);
    parts.push(
      el(
        "g",
        { transform: `translate(${num(at.x)},${num(at.y)})` },
        el("rect", {
          x: -(4 + note.length * 3.5),
          y: -8,
          width: 8 + note.length * 7,
          height: 16,
          rx: 8,
          fill: p.surface,
          "fill-opacity": 0.92,
          stroke: p.border,
        }) +
          text(note, {
            y: 4,
            "text-anchor": "middle",
            "font-family": SANS,
            "font-size": 11,
            "font-weight": strong ? 600 : undefined,
            fill: strong ? color : p.textPrimary,
          }),
      ),
    );
  }
  if (label) {
    parts.push(
      el("rect", {
        x: label.x,
        y: label.y,
        width: label.width,
        height: label.height,
        rx: 3,
        fill: p.surface,
        "fill-opacity": 0.92,
        stroke: p.border,
      }),
      text(label.text, {
        x: label.x + label.width / 2,
        y: label.y + label.height - 4,
        "text-anchor": "middle",
        "font-family": SANS,
        "font-size": 11,
        fill: p.textPrimary,
      }),
    );
  }
  return el("g", { opacity }, parts.join(""));
}

function topRounded(x: number, y: number, w: number, h: number, r: number): string {
  return `M${num(x)},${num(y + h)}V${num(y + r)}Q${num(x)},${num(y)} ${num(x + r)},${num(y)}H${num(x + w - r)}Q${num(x + w)},${num(y)} ${num(x + w)},${num(y + r)}V${num(y + h)}Z`;
}

function statusColor(status: ChangeStatus, renamed: boolean, p: Palette): string | null {
  switch (status) {
    case "added":
      return p.added;
    case "deleted":
      return p.deleted;
    case "modified":
      return p.modified;
    case "relocated":
      return renamed ? p.renamed : p.moved;
    case "unknown":
      return p.unknown;
    case "unchanged":
      return null;
  }
}

function headerFill(status: ChangeStatus, p: Palette): string {
  switch (status) {
    case "added":
      return p.addedFill;
    case "deleted":
      return p.deletedFill;
    case "modified":
      return p.modifiedFill;
    case "unknown":
      return "url(#hatch)";
    default:
      return p.nodeHeader;
  }
}

/** Outline of a box: color, width and dashes by status and kind. */
function boxStroke(placed: PlacedNode, status: ChangeStatus, renamed: boolean, p: Palette): Attributes {
  const { visual } = placed;
  let stroke = statusColor(status, renamed, p) ?? p.border;
  let width = status === "unchanged" || status === "unknown" ? 1 : 1.5;
  let dash: string | undefined = status === "deleted" ? "6 4" : status === "unknown" ? "2 3" : undefined;
  if (visual.type === "external") {
    stroke = p.groupExternalStroke;
    dash = "4 3";
  }
  if (visual.type === "aggregate") width = 1.5;
  return { stroke, "stroke-width": width, "stroke-dasharray": dash };
}

const ROW_GLYPH: Record<ChangeStatus, string> = {
  added: "+",
  deleted: "−",
  modified: "~",
  unchanged: "",
  relocated: "→",
  unknown: "?",
};

function rowColors(status: ChangeStatus, p: Palette): { text: string; glyph: string } {
  switch (status) {
    case "added":
      return { text: p.added, glyph: p.added };
    case "deleted":
      return { text: p.deleted, glyph: p.deleted };
    case "modified":
      return { text: p.modified, glyph: p.modified };
    case "relocated":
      return { text: p.textPrimary, glyph: p.moved };
    case "unknown":
      return { text: p.textPrimary, glyph: p.unknown };
    case "unchanged":
      return { text: p.textPrimary, glyph: p.textPrimary };
  }
}

function drawRows(list: Row[], top: number, placed: PlacedNode, p: Palette, measure: TextMeasure): string {
  const { x, width } = placed;
  const room = width - 2 * BOX.padX;
  return list
    .map((row, index) => {
      const rowTop = top + BOX.compartmentPad + index * BOX.row;
      const colors = rowColors(row.status, p);
      const decoration = row.status === "deleted" ? "line-through" : row.isStatic ? "underline" : undefined;
      const glyph = ROW_GLYPH[row.status];
      return (
        (glyph
          ? text(glyph, {
              x: x + 2.5,
              y: rowTop + 13,
              "font-family": SANS,
              "font-size": 10,
              "font-weight": 600,
              fill: colors.glyph,
            })
          : "") +
        text(fit(rowLabel(row), room, "row", measure), {
          x: x + BOX.padX,
          y: rowTop + 13,
          "font-family": MONO,
          "font-size": 12,
          "font-style": row.isAbstract ? "italic" : undefined,
          "text-decoration": decoration,
          fill: colors.text,
          "xml:space": "preserve",
        })
      );
    })
    .join("");
}

function drawNode(placed: PlacedNode, p: Palette, measure: TextMeasure, heat: number | null, opacity: number | null) {
  const { x, y, width: w, height: h, visual, box } = placed;
  const status: ChangeStatus =
    visual.type === "symbol" ? visual.node.status : visual.type === "aggregate" ? visual.group.status : "unchanged";
  const renamed = visual.type === "symbol" && visual.node.renamed;
  const parts: string[] = [];
  if (visual.type === "aggregate") {
    parts.push(
      el("rect", {
        x: x - 3,
        y: y - 3,
        width: w + 6,
        height: h + 6,
        rx: 6,
        fill: "none",
        stroke: p.border,
        "stroke-width": 1,
      }),
    );
  }
  parts.push(
    el("rect", { x, y, width: w, height: h, rx: 4, fill: p.nodeBody, ...boxStroke(placed, status, renamed, p) }),
  );
  parts.push(el("path", { d: topRounded(x, y, w, box.header, 4), fill: headerFill(status, p) }));
  if (heat !== null) {
    parts.push(
      el("rect", {
        x,
        y,
        width: w,
        height: h,
        rx: 4,
        fill: p.heat,
        "fill-opacity": p.heatFloor + (p.heatCeiling - p.heatFloor) * heat,
      }),
    );
  }
  const stereotype = stereotypeLabel(visual);
  const textRoom = w - 2 * BOX.padX - BOX.badge;
  const cx = x + BOX.padX + textRoom / 2;
  const top = y + BOX.headerPad / 2;
  if (stereotype) {
    parts.push(
      text(fit(stereotype, textRoom, "label", measure), {
        x: cx,
        y: top + 11,
        "text-anchor": "middle",
        "font-family": SANS,
        "font-size": 11,
        fill: p.textSecondary,
      }),
    );
  }
  parts.push(
    text(fit(nameLabel(visual), textRoom, "name", measure), {
      x: cx,
      y: top + (stereotype ? BOX.stereotype : 0) + 15,
      "text-anchor": "middle",
      "font-family": SANS,
      "font-size": 13.5,
      "font-weight": 600,
      "font-style": visual.type === "symbol" && visual.node.isAbstract ? "italic" : undefined,
      fill: p.textPrimary,
    }),
  );
  const badge = t.architecture.badge[status];
  const badgeColor = statusColor(status, renamed, p);
  if (badge && badgeColor) {
    parts.push(
      el("rect", { x: x + w - 22, y: y + 6, width: 16, height: 16, rx: 4, fill: badgeColor }),
      text(badge, {
        x: x + w - 14,
        y: y + 18,
        "text-anchor": "middle",
        "font-family": SANS,
        "font-size": 11,
        "font-weight": 600,
        fill: p.surface,
      }),
    );
  }
  if (visual.type === "symbol" && visual.node.partial) {
    parts.push(
      text("!", { x: x + 6, y: y + 18, "font-family": SANS, "font-size": 12, "font-weight": 600, fill: p.modified }),
    );
  }
  if (visual.type === "symbol") {
    const attributesTop = y + box.header;
    const operationsTop = attributesTop + box.attributesHeight;
    parts.push(el("line", { x1: x, y1: attributesTop, x2: x + w, y2: attributesTop, stroke: p.border }));
    parts.push(drawRows(box.attributes, attributesTop, placed, p, measure));
    if (visual.node.membersOmitted) {
      parts.push(
        text(fit(t.architecture.membersOmitted, w - 2 * BOX.padX, "row", measure), {
          x: x + BOX.padX,
          y: attributesTop + BOX.compartmentPad + box.attributes.length * BOX.row + 13,
          "font-family": MONO,
          "font-size": 12,
          "font-style": "italic",
          fill: p.textSecondary,
        }),
      );
    }
    parts.push(el("line", { x1: x, y1: operationsTop, x2: x + w, y2: operationsTop, stroke: p.border }));
    parts.push(drawRows(box.operations, operationsTop, placed, p, measure));
  } else {
    parts.push(
      text(fit(aggregateLine(visual), w - 2 * BOX.padX, "label", measure), {
        x: x + w / 2,
        y: y + box.header + 13,
        "text-anchor": "middle",
        "font-family": SANS,
        "font-size": 11,
        fill: p.textSecondary,
      }),
    );
  }
  return el("g", { opacity }, parts.join(""));
}

interface LegendItem {
  /** The sample, drawn in a 28 × 16 box at the origin. */
  sample: string;
  label: string;
}

const KIND_ORDER: RelationshipKind[] = [
  "generalization",
  "realization",
  "association",
  "dependency",
  "composition",
  "aggregation",
];
const STATUS_ORDER: ChangeStatus[] = ["added", "deleted", "modified", "relocated", "unknown"];

function legendItems(layout: DiagramLayout, heat: Heat | null, p: Palette): LegendItem[] {
  const items: LegendItem[] = [];
  const statuses = new Set<ChangeStatus>();
  let renamed = false;
  let moved = false;
  for (const placed of layout.nodes) {
    const { visual } = placed;
    const status =
      visual.type === "symbol" ? visual.node.status : visual.type === "aggregate" ? visual.group.status : null;
    if (!status) continue;
    statuses.add(status);
    if (visual.type === "symbol" && status === "relocated") {
      if (visual.node.renamed) renamed = true;
      else moved = true;
    }
  }
  for (const status of STATUS_ORDER) {
    if (!statuses.has(status)) continue;
    // Renamed and moved declarations differ only in color; collapsed groups count as moved.
    const variants: boolean[] = status !== "relocated" ? [false] : [];
    if (status === "relocated" && renamed) variants.push(true);
    if (status === "relocated" && (moved || !renamed)) variants.push(false);
    for (const isRenamed of variants) {
      const color = statusColor(status, isRenamed, p) ?? p.border;
      const sample =
        el("rect", {
          x: 1,
          y: 1,
          width: 26,
          height: 14,
          rx: 3,
          fill: headerFill(status, p),
          stroke: color,
          "stroke-width": 1.5,
          "stroke-dasharray": status === "deleted" ? "6 4" : status === "unknown" ? "2 3" : undefined,
        }) +
        text(t.architecture.badge[status], {
          x: 14,
          y: 12,
          "text-anchor": "middle",
          "font-family": SANS,
          "font-size": 10,
          "font-weight": 600,
          fill: color,
        });
      const label =
        status === "relocated"
          ? isRenamed
            ? t.exportDiagram.renamed
            : t.exportDiagram.moved
          : t.architecture.status[status];
      items.push({ sample, label });
    }
  }
  const kinds = new Set(layout.edges.map((e) => e.edge.kind));
  for (const kind of KIND_ORDER) {
    if (!kinds.has(kind)) continue;
    const end = `url(#${markerId(kind, "unchanged")})`;
    items.push({
      sample: el("path", {
        d: "M2,8 L26,8",
        fill: "none",
        stroke: p.umlLine,
        "stroke-width": 1.25,
        "stroke-dasharray": kind === "realization" || kind === "dependency" ? "4 3" : undefined,
        "marker-start": atSource(kind) ? end : undefined,
        "marker-end": atSource(kind) ? undefined : end,
      }),
      label: t.architecture.kinds[kind],
    });
  }
  const edgeStatuses = new Set(layout.edges.map((e) => e.edge.status));
  for (const status of ["added", "removed", "unknown"] as const) {
    if (!edgeStatuses.has(status)) continue;
    items.push({
      sample: el("path", {
        d: "M2,8 L26,8",
        fill: "none",
        stroke: edgeColor(status, p),
        "stroke-width": status === "unknown" ? 1.25 : 1.75,
      }),
      label: t.exportDiagram.relationship(t.architecture.edgeStatus[status]),
    });
  }
  if (heat && heat.values.size > 0) {
    const steps = [0.2, 0.4, 0.6, 0.8, 1];
    items.push({
      sample: steps
        .map((ratio, i) =>
          el("rect", {
            x: i * 5.6,
            y: 2,
            width: 5.6,
            height: 12,
            fill: p.heat,
            "fill-opacity": p.heatFloor + (p.heatCeiling - p.heatFloor) * ratio,
          }),
        )
        .join(""),
      label: `${t.architecture.heat.legend(t.architecture.heat.metrics[heat.metric])}: ${t.architecture.heat.range(heat.min, heat.max)}`,
    });
  }
  return items;
}

interface Block {
  svg: string;
  width: number;
  height: number;
}

/** Lines of small text, wrapped to `maxWidth`. */
function textLines(lines: string[], color: string, measure: TextMeasure, maxWidth: number): Block {
  const out: string[] = [];
  let width = 0;
  let row = 0;
  for (const line of lines) {
    const shown = fit(line, maxWidth, "label", measure);
    width = Math.max(width, measure(shown, "label"));
    out.push(text(shown, { x: 0, y: row * LINE + 12, "font-family": SANS, "font-size": 11, fill: color }));
    row += 1;
  }
  return { svg: out.join(""), width, height: row * LINE };
}

function legendBlock(items: LegendItem[], scope: string[], p: Palette, measure: TextMeasure, maxWidth: number): Block {
  const parts: string[] = [
    text(t.exportDiagram.legend, {
      x: 0,
      y: 12,
      "font-family": SANS,
      "font-size": 11,
      "font-weight": 600,
      fill: p.textPrimary,
    }),
  ];
  let y = LINE + 4;
  let width = measure(t.exportDiagram.legend, "label");
  const scopeLines = textLines(scope, p.textSecondary, measure, maxWidth);
  parts.push(el("g", { transform: `translate(0,${num(y)})` }, scopeLines.svg));
  width = Math.max(width, scopeLines.width);
  y += scopeLines.height + (scopeLines.height ? 6 : 0);
  let x = 0;
  for (const item of items) {
    const itemWidth = 28 + 6 + measure(item.label, "label") + 18;
    if (x > 0 && x + itemWidth > maxWidth) {
      x = 0;
      y += LEGEND_ROW;
    }
    parts.push(
      el(
        "g",
        { transform: `translate(${num(x)},${num(y)})` },
        item.sample + text(item.label, { x: 34, y: 12, "font-family": SANS, "font-size": 11, fill: p.textPrimary }),
      ),
    );
    x += itemWidth;
    width = Math.max(width, x - 18);
  }
  if (items.length > 0) y += LEGEND_ROW;
  return { svg: parts.join(""), width, height: y };
}

export function drawExport(input: ExportDrawing): DrawnExport {
  const { layout, area, palette: p, measure, heat } = input;
  const bounds = area ?? { x: 0, y: 0, width: layout.width, height: layout.height };
  const visible = (rect: Rect) => area === null || intersects(area, rect);
  const groups = layout.groups.filter(visible);
  const edges = layout.edges.filter((e) => visible(pointsBounds(e.points)));
  const nodes = layout.nodes.filter(visible);
  const shown: DiagramLayout = { ...layout, groups, edges, nodes };
  const faded = input.reduceDimming ? 0.75 : 0.45;

  const textWidth = Math.max(bounds.width, 480);
  const header = textLines(
    [...input.warnings.map((w) => t.exportDiagram.warning(w)), ...input.metadata],
    p.textSecondary,
    measure,
    textWidth,
  );
  const headerHeight = header.height ? header.height + 8 : 0;
  const legend = input.legend ? legendBlock(legendItems(shown, heat, p), input.scope, p, measure, textWidth) : null;
  const legendHeight = legend ? legend.height + 12 : 0;
  const width = Math.ceil(2 * PAD + Math.max(bounds.width, header.width, legend?.width ?? 0));
  const height = Math.ceil(2 * PAD + headerHeight + bounds.height + legendHeight);

  const usedMarkers = new Set<string>();
  const defs: string[] = [hatch(p)];
  const addMarker = (kind: RelationshipKind, status: EdgeStatus) => {
    const id = markerId(kind, status);
    if (usedMarkers.has(id)) return;
    usedMarkers.add(id);
    defs.push(marker(kind, status, p));
  };
  for (const placed of edges) addMarker(placed.edge.kind, placed.edge.status);
  if (legend) for (const kind of new Set(edges.map((e) => e.edge.kind))) addMarker(kind, "unchanged");
  if (area)
    defs.push(
      el("clipPath", { id: "area" }, el("rect", { x: area.x, y: area.y, width: area.width, height: area.height })),
    );

  const body = [
    el("g", {}, groups.map((g) => drawGroup(g, p, measure)).join("")),
    el(
      "g",
      {},
      edges
        .map((e) => {
          const dim = !!heat?.fadedEdges.has(e.edge.id);
          return drawEdge(e, p, dim ? faded : null);
        })
        .join(""),
    ),
    el(
      "g",
      {},
      nodes
        .map((n) => {
          const dim = !!heat?.faded.has(n.visual.id);
          return drawNode(n, p, measure, heat?.ratios.get(n.visual.id) ?? null, dim ? faded : null);
        })
        .join(""),
    ),
  ].join("");

  const parts = [
    '<?xml version="1.0" encoding="UTF-8"?>\n',
    `<svg xmlns="http://www.w3.org/2000/svg" version="1.1"${attrs({ width, height, viewBox: `0 0 ${width} ${height}` })}>`,
    el("title", {}, escapeText(input.title)),
    el("defs", {}, defs.join("")),
    input.transparent ? "" : el("rect", { width, height, fill: p.page }),
    header.height ? el("g", { transform: `translate(${PAD},${PAD})` }, header.svg) : "",
    el(
      "g",
      { transform: `translate(${num(PAD - bounds.x)},${num(PAD + headerHeight - bounds.y)})` },
      area ? el("g", { "clip-path": "url(#area)" }, body) : body,
    ),
    legend
      ? el("g", { transform: `translate(${PAD},${num(PAD + headerHeight + bounds.height + 12)})` }, legend.svg)
      : "",
    "</svg>\n",
  ];
  return { svg: parts.join(""), width, height };
}
