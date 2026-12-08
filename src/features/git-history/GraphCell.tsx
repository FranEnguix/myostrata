import type { HistoryRowDto } from "../../types/generated/HistoryRowDto";

export const ROW_HEIGHT = 30;
export const LANE_WIDTH = 12;
const NODE_RADIUS = 4;

const laneX = (lane: number) => LANE_WIDTH / 2 + lane * LANE_WIDTH + 2;
const laneColor = (color: number) => `var(--lane-${color % 8})`;

/** Draws one row of the commit DAG from the backend's lane segments. */
export function GraphCell({ row, width }: { row: HistoryRowDto; width: number }) {
  const mid = ROW_HEIGHT / 2;
  const svgWidth = Math.max(1, width) * LANE_WIDTH + 4;
  return (
    <svg className="graph-cell" width={svgWidth} height={ROW_HEIGHT} aria-hidden="true" focusable="false">
      {row.segments.map((segment, index) => {
        switch (segment.type) {
          case "pass":
            return (
              <line
                key={index}
                x1={laneX(segment.lane)}
                y1={0}
                x2={laneX(segment.lane)}
                y2={ROW_HEIGHT}
                stroke={laneColor(segment.color)}
                strokeWidth={2}
              />
            );
          case "in":
            return (
              <line
                key={index}
                x1={laneX(segment.fromLane)}
                y1={0}
                x2={laneX(row.lane)}
                y2={mid}
                stroke={laneColor(segment.color)}
                strokeWidth={2}
              />
            );
          case "out":
            return (
              <line
                key={index}
                x1={laneX(row.lane)}
                y1={mid}
                x2={laneX(segment.toLane)}
                y2={ROW_HEIGHT}
                stroke={laneColor(segment.color)}
                strokeWidth={2}
              />
            );
        }
      })}
      {row.isMerge ? (
        <circle
          cx={laneX(row.lane)}
          cy={mid}
          r={NODE_RADIUS}
          fill="var(--bg-surface)"
          stroke={laneColor(row.color)}
          strokeWidth={2}
        />
      ) : (
        <circle cx={laneX(row.lane)} cy={mid} r={NODE_RADIUS} fill={laneColor(row.color)} />
      )}
      {row.shallowBoundary ? (
        <line
          x1={laneX(row.lane)}
          y1={mid + NODE_RADIUS}
          x2={laneX(row.lane)}
          y2={ROW_HEIGHT}
          stroke={laneColor(row.color)}
          strokeWidth={2}
          strokeDasharray="2 3"
        />
      ) : null}
    </svg>
  );
}
