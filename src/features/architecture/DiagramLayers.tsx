/**
 * The SVG drawing of a laid-out diagram: group frames, relationships (below
 * the boxes) and UML boxes. Interaction is delegated through `data-target`
 * attributes, so these elements carry no handlers and re-render only when
 * the layout, the culled area, the detail level or the highlight changes.
 */
import { memo, type CSSProperties } from "react";

import { t } from "../../i18n/en-US";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { EdgeStatus } from "../../types/generated/EdgeStatus";
import type { RelationshipKind } from "../../types/generated/RelationshipKind";
import type { Heat } from "./heat";
import type { Highlight } from "./interaction";
import type { DiagramLayout, PlacedEdge, PlacedGroup, PlacedNode, Point, Rect } from "./layout";
import { BOX, aggregateLine, fit, nameLabel, rowLabel, stereotypeLabel, type TextMeasure } from "./measure";
import type { Row } from "./model";
import { intersects, pointsBounds } from "./viewport";

const KINDS: RelationshipKind[] = ["generalization", "realization", "association", "dependency", "composition", "aggregation"];
const EDGE_STATUSES: EdgeStatus[] = ["added", "removed", "unchanged", "unknown"];
const ROW_GLYPH: Record<ChangeStatus, string> = {
  added: "+",
  deleted: "−",
  modified: "~",
  unchanged: "",
  relocated: "→",
  unknown: "?",
};
const EDGE_GLYPH: Record<EdgeStatus, string> = { added: "+", removed: "−", unchanged: "", unknown: "?" };
const BADGE = 16;

export function markerId(kind: RelationshipKind, status: EdgeStatus): string {
  return `arch-marker-${kind}-${status}`;
}

/** Whether the kind's UML symbol sits at the source end (the whole of a whole–part relationship). */
function atSource(kind: RelationshipKind): boolean {
  return kind === "composition" || kind === "aggregation";
}

/** UML end symbols for every kind and edge status. */
export function DiagramMarkers() {
  return (
    <defs>
      {KINDS.flatMap((kind) =>
        EDGE_STATUSES.map((status) => (
          <marker
            key={`${kind}-${status}`}
            id={markerId(kind, status)}
            className={`arch-marker es-${status}`}
            viewBox="0 0 18 14"
            refX={kind === "association" || kind === "dependency" ? 12 : 17}
            refY={7}
            markerWidth={18}
            markerHeight={14}
            markerUnits="userSpaceOnUse"
            orient="auto-start-reverse"
          >
            {kind === "generalization" || kind === "realization" ? (
              <path className="hollow" d="M1,1 L17,7 L1,13 Z" />
            ) : kind === "composition" ? (
              <path className="solid" d="M1,7 L9,2 L17,7 L9,12 Z" />
            ) : kind === "aggregation" ? (
              <path className="hollow" d="M1,7 L9,2 L17,7 L9,12 Z" />
            ) : (
              <path className="open" d="M2,2 L12,7 L2,12" />
            )}
          </marker>
        )),
      )}
      <pattern id="arch-unknown-hatch" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
        <rect className="hatch-bg" width="6" height="6" />
        <line className="hatch-line" x1="0" y1="0" x2="0" y2="6" />
      </pattern>
    </defs>
  );
}

export interface LayersProps {
  layout: DiagramLayout;
  /** Only what intersects this world rectangle is drawn; everything when `null`. */
  cull: Rect | null;
  rows: boolean;
  highlight: Highlight | null;
  pinned: string | null;
  pinnedRow: { node: string; row: string } | null;
  heat: Heat | null;
  measure: TextMeasure;
}

export const DiagramLayers = memo(function DiagramLayers(props: LayersProps) {
  const { layout, cull, rows, highlight, pinned, pinnedRow, heat, measure } = props;
  const visible = (rect: Rect) => cull === null || intersects(cull, rect);
  return (
    <>
      <g className="arch-groups">
        {layout.groups.filter(visible).map((placed) => (
          <GroupFrame key={placed.group.id} placed={placed} measure={measure} />
        ))}
      </g>
      <g className="arch-edges">
        {layout.edges
          .filter((e) => visible(pointsBounds(e.points)))
          .map((placed) => (
            <EdgePath
              key={placed.edge.id}
              placed={placed}
              faded={highlight !== null && !highlight.edges.has(placed.edge.id)}
              heatFaded={!!heat?.fadedEdges.has(placed.edge.id) && !highlight?.edges.has(placed.edge.id)}
            />
          ))}
      </g>
      <g className="arch-nodes">
        {layout.nodes.filter(visible).map((placed) => (
          <NodeBox
            key={placed.visual.id}
            placed={placed}
            rows={rows}
            faded={highlight !== null && !highlight.nodes.has(placed.visual.id)}
            pinned={pinned === placed.visual.id}
            heat={heat?.ratios.get(placed.visual.id) ?? null}
            heatFaded={!!heat?.faded.has(placed.visual.id) && !highlight?.nodes.has(placed.visual.id)}
            highlightedRow={highlight?.row?.node === placed.visual.id ? highlight.row.row : null}
            pinnedRow={pinnedRow?.node === placed.visual.id ? pinnedRow.row : null}
            measure={measure}
          />
        ))}
      </g>
    </>
  );
});

function GroupFrame({ placed, measure }: { placed: PlacedGroup; measure: TextMeasure }) {
  const { x, y, width, height, group } = placed;
  const external = group.kind === "external";
  const summary = group.group?.summary;
  const total = summary
    ? summary.added + summary.deleted + summary.modified + summary.relocated + summary.unchanged + summary.unknown
    : 0;
  const changed = summary ? summary.added + summary.deleted + summary.modified + summary.relocated : 0;
  const counts = summary ? t.architecture.summary(changed, total) : "";
  const toggle = !external;
  const labelX = x + (toggle ? 28 : 10);
  const room = Math.max(0, width - (labelX - x) - 10);
  const label = fit(group.label, room, "name", measure);
  const countsRoom = room - measure(label, "name") - 10;
  return (
    <g
      className={`arch-group gk-${group.kind} gs-${group.status}`}
      data-target="group"
      data-id={group.id}
      aria-label={group.label}
    >
      <rect className="frame" x={x} y={y} width={width} height={height} rx={6} />
      {toggle ? (
        <g
          className="arch-toggle"
          data-target="toggle"
          data-id={group.id}
          role="button"
          tabIndex={0}
          aria-label={t.architecture.collapseGroup(group.label)}
        >
          <rect x={x + 8} y={y + 8} width={14} height={14} rx={3} />
          <text x={x + 15} y={y + 19} textAnchor="middle">
            −
          </text>
        </g>
      ) : null}
      <text className="group-label" x={labelX} y={y + 20}>
        {label}
      </text>
      {counts && countsRoom > 40 ? (
        <text className="group-counts" x={labelX + measure(label, "name") + 10} y={y + 20}>
          {fit(counts, countsRoom, "label", measure)}
        </text>
      ) : null}
    </g>
  );
}

function edgePath(points: Point[]): string {
  return points.map((p, i) => `${i === 0 ? "M" : "L"}${p.x},${p.y}`).join("");
}

/** The middle of the polyline's longest segment, where its annotation goes. */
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

function EdgePath({ placed, faded, heatFaded }: { placed: PlacedEdge; faded: boolean; heatFaded: boolean }) {
  const { edge, points, label } = placed;
  const d = edgePath(points);
  const marker = `url(#${markerId(edge.kind, edge.status)})`;
  const glyph = EDGE_GLYPH[edge.status];
  const count = edge.edgeIds.length > 1 ? `×${edge.edgeIds.length}` : "";
  const note = [glyph, count].filter(Boolean).join(" ");
  const at = annotationPoint(points);
  return (
    <g
      className={`arch-edge ek-${edge.kind} es-${edge.status}${faded ? " faded" : heatFaded ? " heat-faded" : ""}`}
      data-target="edge"
      data-id={edge.id}
    >
      <path
        className="line"
        d={d}
        markerStart={atSource(edge.kind) ? marker : undefined}
        markerEnd={atSource(edge.kind) ? undefined : marker}
      />
      <path className="hit" d={d} />
      {note ? (
        <g className="edge-note" transform={`translate(${at.x},${at.y})`}>
          <rect x={-(4 + note.length * 3.5)} y={-8} width={8 + note.length * 7} height={16} rx={8} />
          <text textAnchor="middle" y={4}>
            {note}
          </text>
        </g>
      ) : null}
      {label ? (
        <g className="edge-label">
          <rect x={label.x} y={label.y} width={label.width} height={label.height} rx={3} />
          <text x={label.x + label.width / 2} y={label.y + label.height - 4} textAnchor="middle">
            {label.text}
          </text>
        </g>
      ) : null}
    </g>
  );
}

function topRounded(x: number, y: number, w: number, h: number, r: number): string {
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`;
}

interface NodeBoxProps {
  placed: PlacedNode;
  rows: boolean;
  faded: boolean;
  pinned: boolean;
  /** Position on the heat scale, when heated. */
  heat: number | null;
  heatFaded: boolean;
  highlightedRow: string | null;
  pinnedRow: string | null;
  measure: TextMeasure;
}

function NodeBox(props: NodeBoxProps) {
  const { placed, rows, faded, pinned, heat, heatFaded, highlightedRow, pinnedRow, measure } = props;
  const { x, y, width: w, height: h, visual, box } = placed;
  const status: ChangeStatus =
    visual.type === "symbol" ? visual.node.status : visual.type === "aggregate" ? visual.group.status : "unchanged";
  const classes = ["arch-node", `vt-${visual.type}`, `st-${status}`];
  if (visual.type === "symbol") {
    if (visual.node.renamed) classes.push("renamed");
    if (visual.node.moved) classes.push("moved");
    if (visual.node.partial) classes.push("partial");
    if (visual.node.isAbstract) classes.push("abstract");
  }
  if (faded) classes.push("faded");
  else if (heatFaded) classes.push("heat-faded");
  if (pinned) classes.push("pinned");
  const stereotype = stereotypeLabel(visual);
  const textRoom = w - 2 * BOX.padX - BOX.badge;
  const cx = x + BOX.padX + textRoom / 2;
  const top = y + BOX.headerPad / 2;
  const nameY = top + (stereotype ? BOX.stereotype : 0) + 15;
  const badge = t.architecture.badge[status];
  const name = nameLabel(visual);
  const label =
    visual.type === "aggregate"
      ? t.architecture.expandGroup(visual.group.label)
      : `${name}${stereotype ? ` ${stereotype}` : ""}, ${t.architecture.status[status]}`;
  return (
    <g
      className={classes.join(" ")}
      data-target="node"
      data-id={visual.id}
      role="button"
      tabIndex={0}
      aria-label={label}
      aria-pressed={visual.type === "aggregate" ? undefined : pinned}
    >
      {visual.type === "aggregate" ? (
        <rect className="box outer" x={x - 3} y={y - 3} width={w + 6} height={h + 6} rx={6} />
      ) : null}
      <rect className="box" x={x} y={y} width={w} height={h} rx={4} />
      <path className="header" d={topRounded(x, y, w, box.header, 4)} />
      {heat !== null ? (
        <rect
          className="heat"
          x={x}
          y={y}
          width={w}
          height={h}
          rx={4}
          style={{ "--heat-ratio": heat } as CSSProperties}
        />
      ) : null}
      {stereotype ? (
        <text className="stereotype" x={cx} y={top + 11} textAnchor="middle">
          {fit(stereotype, textRoom, "label", measure)}
        </text>
      ) : null}
      <text className="name" x={cx} y={nameY} textAnchor="middle">
        {fit(name, textRoom, "name", measure)}
      </text>
      {badge ? (
        <g className="badge">
          <rect x={x + w - BADGE - 6} y={y + 6} width={BADGE} height={BADGE} rx={4} />
          <text x={x + w - 6 - BADGE / 2} y={y + 18} textAnchor="middle">
            {badge}
          </text>
        </g>
      ) : null}
      {visual.type === "symbol" && visual.node.partial ? (
        <text className="partial-mark" x={x + 6} y={y + 18}>
          !
        </text>
      ) : null}
      {visual.type === "symbol" ? (
        <Compartments
          placed={placed}
          rows={rows}
          omitted={visual.node.membersOmitted}
          highlightedRow={highlightedRow}
          pinnedRow={pinnedRow}
          measure={measure}
        />
      ) : (
        <text className="summary" x={x + w / 2} y={y + box.header + 13} textAnchor="middle">
          {fit(aggregateLine(visual), w - 2 * BOX.padX, "label", measure)}
        </text>
      )}
      {pinned ? <rect className="pin-ring" x={x - 3} y={y - 3} width={w + 6} height={h + 6} rx={6} /> : null}
    </g>
  );
}

interface CompartmentsProps {
  placed: PlacedNode;
  rows: boolean;
  omitted: boolean;
  highlightedRow: string | null;
  pinnedRow: string | null;
  measure: TextMeasure;
}

function Compartments({ placed, rows, omitted, highlightedRow, pinnedRow, measure }: CompartmentsProps) {
  const { x, y, width: w, box, visual } = placed;
  const attributesTop = y + box.header;
  const operationsTop = attributesTop + box.attributesHeight;
  const room = w - 2 * BOX.padX;
  const drawRows = (list: Row[], top: number) =>
    list.map((row, index) => {
      const rowTop = top + BOX.compartmentPad + index * BOX.row;
      const text = rowLabel(row);
      const classes = ["arch-row", `st-${row.status}`];
      if (row.isStatic) classes.push("static");
      if (row.isAbstract) classes.push("abstract");
      if (row.id === highlightedRow) classes.push("hovered");
      if (row.id === pinnedRow) classes.push("pinned");
      return (
        <g key={row.id} className={classes.join(" ")} data-target="row" data-id={row.id} data-node={visual.id}>
          <rect className="row-hit" x={x + 1} y={rowTop} width={w - 2} height={BOX.row} />
          {rows ? (
            <>
              {ROW_GLYPH[row.status] ? (
                <text className="row-glyph" x={x + 2.5} y={rowTop + 13}>
                  {ROW_GLYPH[row.status]}
                </text>
              ) : null}
              <text className="row-text" x={x + BOX.padX} y={rowTop + 13}>
                {fit(text, room, "row", measure)}
              </text>
            </>
          ) : (
            <rect
              className="greek"
              x={x + BOX.padX}
              y={rowTop + 7}
              width={Math.min(room, measure(text, "row"))}
              height={4}
              rx={2}
            />
          )}
        </g>
      );
    });
  return (
    <>
      <line className="separator" x1={x} y1={attributesTop} x2={x + w} y2={attributesTop} />
      {drawRows(box.attributes, attributesTop)}
      {omitted && rows ? (
        <text
          className="omitted"
          x={x + BOX.padX}
          y={attributesTop + BOX.compartmentPad + box.attributes.length * BOX.row + 13}
        >
          {fit(t.architecture.membersOmitted, room, "row", measure)}
        </text>
      ) : null}
      <line className="separator" x1={x} y1={operationsTop} x2={x + w} y2={operationsTop} />
      {drawRows(box.operations, operationsTop)}
    </>
  );
}
