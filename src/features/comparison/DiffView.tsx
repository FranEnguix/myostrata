import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";

import { t } from "../../i18n/en-US";
import type { DiffRow } from "../../types/generated/DiffRow";
import type { FileDiffContent } from "../../types/generated/FileDiffContent";
import type { TextSideDto } from "../../types/generated/TextSideDto";
import type { UnavailableReason } from "../../types/generated/UnavailableReason";

export type DiffMode = "split" | "left" | "right";

/** Rows per render block; offscreen blocks are skipped by the browser. */
const BLOCK_SIZE = 100;
const MIN_RATIO = 20;
const MAX_RATIO = 80;
const TAB_WIDTH = 4;
const BOM = String.fromCharCode(0xfeff);

/** Rebuilds the exact source text of one side (original line endings, BOM). */
export function exactSource(side: TextSideDto): string {
  const terminators = { lf: "\n", crLf: "\r\n", none: "" } as const;
  const body = side.lines.map((line, i) => line + terminators[side.terminators[i] ?? "none"]).join("");
  return side.bom ? BOM + body : body;
}

export function unavailableText(reason: UnavailableReason | null | undefined): string {
  return reason ? t.unavailable[reason] : t.common.unavailable;
}

/** Display width of the longest line, in monospace character cells. */
export function maxColumns(side: TextSideDto): number {
  let max = 0;
  for (const line of side.lines) {
    let width = line.length;
    for (let i = 0; i < line.length; i++) if (line.charCodeAt(i) === 9) width += TAB_WIDTH - 1;
    if (width > max) max = width;
  }
  return max;
}

export interface DiffViewProps {
  content: FileDiffContent;
  leftLabel: string;
  rightLabel: string;
  leftPresent: boolean;
  rightPresent: boolean;
  mode: DiffMode;
  wrap: boolean;
  /** Width of the left pane in split mode, in percent (20–80). */
  ratio: number;
  onRatioChange: (ratio: number) => void;
  /** Whether Alt+Up/Down hunk navigation listens on the whole window. */
  globalShortcuts?: boolean;
}

export function DiffView(props: DiffViewProps) {
  const { content } = props;
  if (content.type === "noText") {
    return <NoTextDiff content={content} />;
  }
  return <TextDiff {...props} content={content} />;
}

function NoTextDiff({ content }: { content: Extract<FileDiffContent, { type: "noText" }> }) {
  const reasons: string[] = [];
  if (content.limit === "tooManyLines") reasons.push(t.diff.tooManyLines);
  if (content.leftKind === "binary" || content.rightKind === "binary") reasons.push(t.diff.binary);
  if (content.leftKind === "unsupportedEncoding" || content.rightKind === "unsupportedEncoding") {
    reasons.push(t.diff.unsupportedEncoding);
  }
  if (content.leftUnavailable) reasons.push(`A: ${unavailableText(content.leftUnavailable)}`);
  if (content.rightUnavailable) reasons.push(`B: ${unavailableText(content.rightUnavailable)}`);
  return (
    <div className="empty-state" role="status">
      {reasons.map((reason) => (
        <p key={reason}>{reason}</p>
      ))}
    </div>
  );
}

type TextContent = Extract<FileDiffContent, { type: "text" }>;

function TextDiff(props: DiffViewProps & { content: TextContent }) {
  const { content, mode, wrap, ratio, onRatioChange, leftLabel, rightLabel, leftPresent, rightPresent } = props;
  const frame = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const anchorRow = useRef<number | null>(null);
  // The selection belongs to one content generation; new content starts unselected.
  const [hunkSelection, setHunkSelection] = useState<{ content: TextContent; index: number } | null>(null);
  const selectedHunk = hunkSelection?.content === content ? hunkSelection.index : null;
  const [scrollX, setScrollX] = useState({ left: 0, right: 0 });
  const hunkCount = content.hunks.length;
  const showLeft = mode !== "right";
  const showRight = mode !== "left";

  const blocks = useMemo(() => {
    const result: DiffRow[][] = [];
    for (let i = 0; i < content.rows.length; i += BLOCK_SIZE) {
      result.push(content.rows.slice(i, i + BLOCK_SIZE));
    }
    return result;
  }, [content.rows]);
  const columns = useMemo(
    () => ({ left: maxColumns(content.left), right: maxColumns(content.right) }),
    [content.left, content.right],
  );

  const goToHunk = useCallback(
    (direction: 1 | -1) => {
      if (hunkCount === 0) return;
      const next =
        selectedHunk === null
          ? direction === 1
            ? 0
            : hunkCount - 1
          : (selectedHunk + direction + hunkCount) % hunkCount;
      setHunkSelection({ content, index: next });
      const hunk = content.hunks[next];
      const host = body.current;
      if (!hunk || !host) return;
      const rendered = [...host.querySelectorAll<HTMLElement>("[data-row]")].filter((el) => {
        const row = Number(el.dataset.row);
        return row >= hunk.firstRow && row < hunk.endRow;
      });
      const first = rendered[0];
      const last = rendered[rendered.length - 1];
      if (!first || !last) return;
      const view = host.getBoundingClientRect();
      const top = first.getBoundingClientRect().top;
      const bottom = last.getBoundingClientRect().bottom;
      // Scroll only when the hunk is not fully visible; keep ~3 lines of context,
      // or align its start when it is taller than the viewport.
      if (top < view.top || bottom > view.bottom) {
        const context = 3 * first.getBoundingClientRect().height;
        const fits = bottom - top + 2 * context <= view.height;
        host.scrollTop += top - view.top - (fits ? context : 0);
      }
    },
    [content, hunkCount, selectedHunk],
  );

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.key === "ArrowDown") {
        event.preventDefault();
        goToHunk(1);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        goToHunk(-1);
      }
    };
    const target: Window | HTMLElement | null = props.globalShortcuts ? window : frame.current;
    target?.addEventListener("keydown", onKey as EventListener);
    return () => target?.removeEventListener("keydown", onKey as EventListener);
  }, [goToHunk, props.globalShortcuts]);

  // Remember the first visible row so a layout change keeps the same source in view.
  const onScroll = () => {
    const host = body.current;
    if (!host) return;
    const top = host.getBoundingClientRect().top;
    for (const el of host.querySelectorAll<HTMLElement>("[data-row]")) {
      if (el.getBoundingClientRect().bottom > top) {
        anchorRow.current = Number(el.dataset.row);
        return;
      }
    }
  };

  useLayoutEffect(() => {
    const host = body.current;
    const anchor = anchorRow.current;
    if (!host || anchor === null) return;
    // The anchor row may be filler in a single-pane view: use the next rendered row.
    for (const el of host.querySelectorAll<HTMLElement>("[data-row]")) {
      if (Number(el.dataset.row) >= anchor) {
        host.scrollTop += el.getBoundingClientRect().top - host.getBoundingClientRect().top;
        return;
      }
    }
  }, [mode, wrap]);

  const selected = selectedHunk === null ? undefined : content.hunks[selectedHunk];
  const hunkClass = (rowIndex: number) => {
    if (!selected || rowIndex < selected.firstRow || rowIndex >= selected.endRow) return "";
    const start = rowIndex === selected.firstRow ? " hunk-start" : "";
    const end = rowIndex === selected.endRow - 1 ? " hunk-end" : "";
    return ` selected-hunk${start}${end}`;
  };

  const style = {
    "--diff-columns": mode === "split" ? `${ratio}% ${100 - ratio}%` : "100%",
    "--hscroll-left": `${-scrollX.left}px`,
    "--hscroll-right": `${-scrollX.right}px`,
  } as CSSProperties;

  return (
    <div className="diff" style={style} ref={frame}>
      <div className="diff-toolbar">
        <span className="diff-counts">
          <span className="added-text">+{content.added}</span>{" "}
          <span className="deleted-text">−{content.removed}</span>
        </span>
        <button
          type="button"
          onClick={() => goToHunk(-1)}
          disabled={hunkCount === 0}
          title={`${t.diff.previousHunk} (Alt+Up)`}
        >
          ↑ <span className="visually-hidden">{t.diff.previousHunk}</span>
        </button>
        <button
          type="button"
          onClick={() => goToHunk(1)}
          disabled={hunkCount === 0}
          title={`${t.diff.nextHunk} (Alt+Down)`}
        >
          ↓ <span className="visually-hidden">{t.diff.nextHunk}</span>
        </button>
        <span className="muted small" aria-live="polite">
          {selectedHunk === null ? t.diff.changes(hunkCount) : t.diff.position(selectedHunk + 1, hunkCount)}
        </span>
        {content.eol.onlyLineEndingsDiffer ? <span className="badge">{t.diff.lineEndingsOnly}</span> : null}
        <EolSummaryText content={content} />
        <span className="toolbar-spacer" />
        <button
          type="button"
          onClick={() => void navigator.clipboard.writeText(exactSource(content.left))}
          disabled={!leftPresent}
        >
          {t.diff.copySource("A")}
        </button>
        <button
          type="button"
          onClick={() => void navigator.clipboard.writeText(exactSource(content.right))}
          disabled={!rightPresent}
        >
          {t.diff.copySource("B")}
        </button>
      </div>
      <div className="diff-frame">
        <div className="diff-header">
          {showLeft ? <div className="diff-pane-header">{leftLabel}</div> : null}
          {showRight ? <div className="diff-pane-header">{rightLabel}</div> : null}
        </div>
        {mode === "split" ? <SplitHandle ratio={ratio} onChange={onRatioChange} /> : null}
        <div
          ref={body}
          className={`diff-body ${wrap ? "wrap" : "nowrap"}`}
          tabIndex={0}
          role="region"
          aria-label={t.diff.region}
          onScroll={onScroll}
        >
          {mode === "left" && !leftPresent ? <p className="muted pad">{t.diff.notPresent("A")}</p> : null}
          {mode === "right" && !rightPresent ? <p className="muted pad">{t.diff.notPresent("B")}</p> : null}
          {blocks.map((block, blockIndex) => (
            <div
              key={blockIndex}
              className="diff-block"
              style={{ containIntrinsicSize: `auto ${block.length * 18}px` }}
            >
              {block.map((row, offset) => {
                const rowIndex = blockIndex * BLOCK_SIZE + offset;
                // Single-pane views drop filler rows but keep original numbering.
                if (mode === "left" && row.left == null) return null;
                if (mode === "right" && row.right == null) return null;
                return (
                  <div key={rowIndex} data-row={rowIndex} className={`diff-row${hunkClass(rowIndex)}`}>
                    {showLeft ? (
                      <Cell side={content.left} line={row.left} changed={row.hunk != null} kind="removed" pane="left" />
                    ) : null}
                    {showRight ? (
                      <Cell
                        side={content.right}
                        line={row.right}
                        changed={row.hunk != null}
                        kind="added"
                        pane="right"
                      />
                    ) : null}
                  </div>
                );
              })}
            </div>
          ))}
          {content.eol.leftMissingFinalNewline || content.eol.rightMissingFinalNewline ? (
            <p className="muted small pad">
              {t.diff.noNewline}
              {content.eol.leftMissingFinalNewline ? " (A)" : ""}
              {content.eol.rightMissingFinalNewline ? " (B)" : ""}
            </p>
          ) : null}
        </div>
        {!wrap ? (
          <div className="hscroll-bar">
            {showLeft ? (
              <HorizontalScroller
                columns={columns.left}
                label={t.diff.scrollSide("A")}
                onScroll={(left) => setScrollX((s) => ({ ...s, left }))}
              />
            ) : null}
            {showRight ? (
              <HorizontalScroller
                columns={columns.right}
                label={t.diff.scrollSide("B")}
                onScroll={(right) => setScrollX((s) => ({ ...s, right }))}
              />
            ) : null}
          </div>
        ) : null}
      </div>
    </div>
  );
}

function EolSummaryText({ content }: { content: TextContent }) {
  const { eol } = content;
  const describe = (lf: number, crlf: number) => {
    if (lf > 0 && crlf > 0) return t.diff.eolMixed;
    if (crlf > 0) return "CRLF";
    if (lf > 0) return "LF";
    return null;
  };
  const left = describe(eol.leftLf, eol.leftCrlf);
  const right = describe(eol.rightLf, eol.rightCrlf);
  if (!left && !right) return null;
  if (left === right) return <span className="muted small">{left}</span>;
  return (
    <span className="muted small" title={t.diff.eolTitle}>
      A {left ?? "—"} · B {right ?? "—"}
    </span>
  );
}

/** Draggable, keyboard-operable separator between the two panes. */
function SplitHandle({ ratio, onChange }: { ratio: number; onChange: (ratio: number) => void }) {
  const clamp = (value: number) => Math.min(MAX_RATIO, Math.max(MIN_RATIO, Math.round(value)));
  return (
    <div
      className="split-handle"
      style={{ left: `${ratio}%` }}
      role="separator"
      aria-orientation="vertical"
      aria-valuemin={MIN_RATIO}
      aria-valuemax={MAX_RATIO}
      aria-valuenow={ratio}
      aria-label={t.diff.splitHandle}
      tabIndex={0}
      onPointerDown={(event) => {
        const container = event.currentTarget.parentElement;
        if (!container) return;
        const handle = event.currentTarget;
        handle.setPointerCapture(event.pointerId);
        const rect = container.getBoundingClientRect();
        const move = (e: PointerEvent) => onChange(clamp(((e.clientX - rect.left) / rect.width) * 100));
        const up = () => {
          handle.removeEventListener("pointermove", move);
          handle.removeEventListener("pointerup", up);
        };
        handle.addEventListener("pointermove", move);
        handle.addEventListener("pointerup", up);
      }}
      onKeyDown={(event) => {
        if (event.key === "ArrowLeft") onChange(clamp(ratio - 5));
        else if (event.key === "ArrowRight") onChange(clamp(ratio + 5));
        else if (event.key === "Home") onChange(MIN_RATIO);
        else if (event.key === "End") onChange(MAX_RATIO);
        else return;
        event.preventDefault();
      }}
    />
  );
}

/** A native horizontal scrollbar for one pane, kept visible below the rows. */
function HorizontalScroller({
  columns,
  label,
  onScroll,
}: {
  columns: number;
  label: string;
  onScroll: (offset: number) => void;
}) {
  return (
    <div className="hscroll" aria-label={label} onScroll={(e) => onScroll(e.currentTarget.scrollLeft)}>
      <div style={{ width: `calc(${columns}ch + var(--gutter-width) + 2em)`, height: 1 }} />
    </div>
  );
}

function Cell({
  side,
  line,
  changed,
  kind,
  pane,
}: {
  side: TextSideDto;
  line: number | null | undefined;
  changed: boolean;
  kind: "added" | "removed";
  pane: "left" | "right";
}) {
  if (line == null) {
    return <div className="diff-cell filler" aria-hidden="true" />;
  }
  const marker = changed ? (kind === "added" ? "+" : "−") : " ";
  return (
    <div className={`diff-cell pane-${pane}${changed ? ` ${kind}` : ""}`}>
      <span className="line-number" aria-hidden="true">
        {line + 1}
      </span>
      <span className="line-marker" aria-hidden="true">
        {marker}
      </span>
      <span className="line-text">{side.lines[line]}</span>
    </div>
  );
}
