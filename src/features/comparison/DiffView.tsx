import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
  type RefObject,
} from "react";

import { t } from "../../i18n/en-US";
import type { DiffRow } from "../../types/generated/DiffRow";
import type { Excerpt } from "../../types/generated/Excerpt";
import type { ExcerptSide } from "../../types/generated/ExcerptSide";
import type { FileDiffContent } from "../../types/generated/FileDiffContent";
import type { TextSideDto } from "../../types/generated/TextSideDto";
import type { UnavailableReason } from "../../types/generated/UnavailableReason";
import { highlightLines, languageForPath, type Token } from "./highlight";

export type DiffMode = "split" | "left" | "right";

/** Rows per render block; only blocks near the viewport are rendered. */
const BLOCK_SIZE = 100;
/** Estimated row height (px) for blocks that have not been measured yet. */
const ROW_ESTIMATE = 18;
/** How far outside the viewport blocks stay rendered. */
const RENDER_MARGIN = "1200px 0px";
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

/**
 * The text of separate excerpts of one side, one after another, each with
 * its original line endings. A last line without a newline (the end of a
 * file) is followed by one so the next excerpt starts on its own line.
 */
export function excerptSource(side: TextSideDto, counts: number[]): string {
  const terminators = { lf: "\n", crLf: "\r\n", none: "" } as const;
  let text = "";
  let line = 0;
  counts.forEach((count, index) => {
    for (let i = line; i < line + count; i++) {
      const terminator = side.terminators[i] ?? "none";
      const last = i === line + count - 1;
      text += (side.lines[i] ?? "") + (terminator === "none" && last && index < counts.length - 1 ? "\n" : terminators[terminator]);
    }
    line += count;
  });
  return text;
}

/** Where each excerpt's side starts relative to the previous excerpt on that side. */
export type ExcerptBoundary = "file" | "gap" | "contiguous" | "absent";

export function excerptBoundaries(excerpts: Excerpt[], side: "left" | "right"): ExcerptBoundary[] {
  let previous: ExcerptSide | null = null;
  return excerpts.map((excerpt) => {
    const current = excerpt[side] ?? null;
    if (!current) return "absent";
    const before = previous;
    previous = current;
    if (!before || before.path !== current.path) return "file";
    return before.firstLine + before.lineCount === current.firstLine ? "contiguous" : "gap";
  });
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
  /** What an absent side shows in a single-pane view (default: not present). */
  leftMissing?: string;
  rightMissing?: string;
  mode: DiffMode;
  wrap: boolean;
  /** Width of the left pane in split mode, in percent (20–80). */
  ratio: number;
  onRatioChange: (ratio: number) => void;
  /** Whether Alt+Up/Down hunk navigation listens on the whole window. */
  globalShortcuts?: boolean;
  /** Repository paths of each side, used to choose syntax highlighting. */
  leftPath?: string | null;
  rightPath?: string | null;
  /** Original line numbers of each side's lines (excerpts); otherwise 1, 2, 3… */
  numbers?: { left: number[]; right: number[] } | null;
  /** Separate excerpts laid out one after another, labeled where each starts. */
  excerpts?: Excerpt[] | null;
  /** Offers Edit A / Edit B, opening that side at `line` (1-based) when known. */
  onEdit?: ((side: "A" | "B", line: number | null) => void) | null;
  /** An edit request is in progress. */
  editBusy?: boolean;
}

type TextContent = Extract<FileDiffContent, { type: "text" }>;

/**
 * The line (1-based) to open a side at: where the selected change, or the
 * first one, starts on that side, or the nearest line before it.
 */
export function editLine(
  content: TextContent,
  hunk: number | null,
  side: "left" | "right",
  numbers?: { left: number[]; right: number[] } | null,
): number | null {
  const chosen = content.hunks[hunk ?? 0];
  if (!chosen) return null;
  let index: number | null = null;
  for (let row = chosen.firstRow; row < content.rows.length && index === null; row++) {
    index = content.rows[row]?.[side] ?? null;
  }
  for (let row = chosen.firstRow - 1; row >= 0 && index === null; row--) {
    index = content.rows[row]?.[side] ?? null;
  }
  if (index === null) return null;
  return numbers?.[side][index] ?? index + 1;
}

/** Edit A / Edit B buttons. */
function EditButtons({
  onEdit,
  busy,
  leftPresent,
  rightPresent,
  line,
}: {
  onEdit: (side: "A" | "B", line: number | null) => void;
  busy: boolean;
  leftPresent: boolean;
  rightPresent: boolean;
  line: (side: "left" | "right") => number | null;
}) {
  return (
    <>
      <button
        type="button"
        onClick={() => onEdit("A", line("left"))}
        disabled={busy || !leftPresent}
        title={t.diff.editHint("A")}
      >
        {t.diff.edit("A")}
      </button>
      <button
        type="button"
        onClick={() => onEdit("B", line("right"))}
        disabled={busy || !rightPresent}
        title={t.diff.editHint("B")}
      >
        {t.diff.edit("B")}
      </button>
    </>
  );
}

export function DiffView(props: DiffViewProps) {
  const { content } = props;
  if (content.type === "noText") {
    return <NoTextDiff {...props} content={content} />;
  }
  return <TextDiff {...props} content={content} />;
}

function NoTextDiff(props: DiffViewProps & { content: Extract<FileDiffContent, { type: "noText" }> }) {
  const { content, onEdit } = props;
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
      {onEdit ? (
        <p className="button-row">
          <EditButtons
            onEdit={onEdit}
            busy={props.editBusy ?? false}
            leftPresent={props.leftPresent}
            rightPresent={props.rightPresent}
            line={() => null}
          />
        </p>
      ) : null}
    </div>
  );
}

function TextDiff(props: DiffViewProps & { content: TextContent }) {
  const { content, mode, wrap, ratio, onRatioChange, leftLabel, rightLabel, leftPresent, rightPresent } = props;
  const { leftPath, rightPath, numbers } = props;
  const excerpts = props.excerpts ?? null;
  const frame = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const anchorRow = useRef<number | null>(null);
  const pendingHunk = useRef<number | null>(null);
  const [forcedBlock, setForcedBlock] = useState<number | null>(null);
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
  // Excerpts by the row they start at, with how each side continues the previous one.
  const excerptStarts = useMemo(() => {
    const starts = new Map<number, { excerpt: Excerpt; left: ExcerptBoundary; right: ExcerptBoundary }[]>();
    if (!excerpts) return starts;
    const left = excerptBoundaries(excerpts, "left");
    const right = excerptBoundaries(excerpts, "right");
    excerpts.forEach((excerpt, i) => {
      const entry = { excerpt, left: left[i] ?? "absent", right: right[i] ?? "absent" };
      starts.set(excerpt.firstRow, [...(starts.get(excerpt.firstRow) ?? []), entry]);
    });
    return starts;
  }, [excerpts]);
  const copyCounts = useMemo(
    () =>
      excerpts
        ? {
            left: excerpts.filter((e) => e.left).map((e) => e.left?.lineCount ?? 0),
            right: excerpts.filter((e) => e.right).map((e) => e.right?.lineCount ?? 0),
          }
        : null,
    [excerpts],
  );
  const leftTokens = useMemo(
    () => highlightLines(content.left.lines, languageForPath(leftPath ?? rightPath)),
    [content.left.lines, leftPath, rightPath],
  );
  const rightTokens = useMemo(
    () => highlightLines(content.right.lines, languageForPath(rightPath ?? leftPath)),
    [content.right.lines, leftPath, rightPath],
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
      const hunk = content.hunks[next];
      if (!hunk) return;
      // Render the hunk's block even if it is far away, then scroll after layout.
      pendingHunk.current = next;
      setForcedBlock(Math.floor(hunk.firstRow / BLOCK_SIZE));
      setHunkSelection({ content, index: next });
    },
    [content, hunkCount, selectedHunk],
  );

  useLayoutEffect(() => {
    const index = pendingHunk.current;
    pendingHunk.current = null;
    const hunk = index === null ? undefined : content.hunks[index];
    const host = body.current;
    if (!hunk || !host) return;
    const rows = [...host.querySelectorAll<HTMLElement>("[data-row]")];
    const inHunk = rows.filter((el) => {
      const row = Number(el.dataset.row);
      return row >= hunk.firstRow && row < hunk.endRow;
    });
    // A hunk may have no rows in a single-pane view (pure additions in Left):
    // show where it would be instead.
    const first = inHunk[0] ?? rows.find((el) => Number(el.dataset.row) >= hunk.firstRow);
    if (!first) return;
    const last = inHunk[inHunk.length - 1] ?? first;
    const lastBlock = Math.floor((hunk.endRow - 1) / BLOCK_SIZE);
    const complete =
      lastBlock === Math.floor(hunk.firstRow / BLOCK_SIZE) ||
      host.querySelector(`[data-block="${lastBlock}"] [data-row]`) !== null;
    const view = host.getBoundingClientRect();
    const top = first.getBoundingClientRect().top;
    const bottom = last.getBoundingClientRect().bottom;
    // Scroll only when the hunk is not fully visible; keep ~3 lines of context,
    // or align its start when it is taller than the viewport.
    if (top < view.top || bottom > view.bottom || !complete) {
      const context = 3 * first.getBoundingClientRect().height;
      const fits = complete && bottom - top + 2 * context <= view.height;
      host.scrollTop += top - view.top - (fits ? context : 0);
    }
  }, [content, hunkSelection, forcedBlock]);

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
        <CopyButton side="A" text={content.left} counts={copyCounts?.left ?? null} disabled={!leftPresent} />
        <CopyButton side="B" text={content.right} counts={copyCounts?.right ?? null} disabled={!rightPresent} />
        {props.onEdit ? (
          <EditButtons
            onEdit={props.onEdit}
            busy={props.editBusy ?? false}
            leftPresent={leftPresent}
            rightPresent={rightPresent}
            line={(side) => editLine(content, selectedHunk, side, numbers)}
          />
        ) : null}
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
          {mode === "left" && !leftPresent ? <p className="muted pad">{props.leftMissing ?? t.diff.notPresent("A")}</p> : null}
          {mode === "right" && !rightPresent ? <p className="muted pad">{props.rightMissing ?? t.diff.notPresent("B")}</p> : null}
          {blocks.map((block, blockIndex) => {
            // Single-pane views drop filler rows but keep original numbering;
            // excerpt labels stay, even before a dropped row.
            const items = block.flatMap((row, offset) => {
              const index = blockIndex * BLOCK_SIZE + offset;
              const visible = mode === "left" ? row.left != null : mode === "right" ? row.right != null : true;
              const starts = excerptStarts.get(index) ?? [];
              return [
                ...starts.map((start, n) => ({ kind: "excerpt" as const, key: `e${index}-${n}`, start })),
                ...(visible ? [{ kind: "row" as const, key: `r${index}`, row, index }] : []),
              ];
            });
            return (
              <DiffBlock
                key={blockIndex}
                index={blockIndex}
                rowCount={items.length}
                forced={forcedBlock === blockIndex}
                root={body}
              >
                {() =>
                  items.map((item) =>
                    item.kind === "excerpt" ? (
                      <ExcerptLabel key={item.key} {...item.start} showLeft={showLeft} showRight={showRight} />
                    ) : (
                      <div key={item.key} data-row={item.index} className={`diff-row${hunkClass(item.index)}`}>
                        {showLeft ? (
                          <Cell
                            tokens={item.row.left == null ? undefined : leftTokens[item.row.left]}
                            line={item.row.left}
                            number={item.row.left == null ? null : (numbers?.left[item.row.left] ?? item.row.left + 1)}
                            changed={item.row.hunk != null}
                            kind="removed"
                            pane="left"
                          />
                        ) : null}
                        {showRight ? (
                          <Cell
                            tokens={item.row.right == null ? undefined : rightTokens[item.row.right]}
                            line={item.row.right}
                            number={item.row.right == null ? null : (numbers?.right[item.row.right] ?? item.row.right + 1)}
                            changed={item.row.hunk != null}
                            kind="added"
                            pane="right"
                          />
                        ) : null}
                      </div>
                    ),
                  )
                }
              </DiffBlock>
            );
          })}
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

/** Copies one side: the exact source, or clearly labeled separate excerpts. */
function CopyButton({
  side,
  text,
  counts,
  disabled,
}: {
  side: "A" | "B";
  text: TextSideDto;
  counts: number[] | null;
  disabled: boolean;
}) {
  const excerpts = counts !== null && counts.length > 1;
  return (
    <button
      type="button"
      onClick={() => void navigator.clipboard.writeText(excerpts ? excerptSource(text, counts) : exactSource(text))}
      disabled={disabled}
      title={excerpts ? t.diff.copyExcerptsHint : undefined}
    >
      {excerpts ? t.diff.copyExcerpts(side) : t.diff.copySource(side)}
    </button>
  );
}

/** Where an excerpt comes from: a labeled file boundary, or an ellipsis for skipped lines. */
function ExcerptLabel({
  excerpt,
  left,
  right,
  showLeft,
  showRight,
}: {
  excerpt: Excerpt;
  left: ExcerptBoundary;
  right: ExcerptBoundary;
  showLeft: boolean;
  showRight: boolean;
}) {
  const pane = (side: ExcerptSide | null | undefined, boundary: ExcerptBoundary, marker: "A" | "B") => {
    if (!side) {
      return <div className="diff-excerpt-side muted">{t.diff.notPresent(marker)}</div>;
    }
    const lines = t.diff.excerptLines(side.firstLine, side.lineCount);
    return (
      <div className={`diff-excerpt-side ${boundary}`} title={boundary === "gap" ? t.diff.excerptGap : side.path}>
        {boundary === "gap" ? (
          <span aria-hidden="true">⋯ </span>
        ) : null}
        {boundary === "file" ? <span className="diff-excerpt-path">{side.path}</span> : null}
        {boundary === "file" ? " · " : null}
        <span>{lines}</span>
      </div>
    );
  };
  const describe = (side: ExcerptSide | null | undefined, marker: "A" | "B") =>
    side ? t.diff.excerptRegion(marker, `${side.path}, ${t.diff.excerptLines(side.firstLine, side.lineCount)}`) : t.diff.notPresent(marker);
  return (
    <div
      className="diff-row diff-excerpt"
      role="note"
      aria-label={[showLeft ? describe(excerpt.left, "A") : null, showRight ? describe(excerpt.right, "B") : null]
        .filter(Boolean)
        .join("; ")}
    >
      {showLeft ? pane(excerpt.left, left, "A") : null}
      {showRight ? pane(excerpt.right, right, "B") : null}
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

/**
 * A block of rows rendered only while near the viewport; elsewhere it keeps
 * its measured (or estimated) height so the scroll extent stays stable.
 */
function DiffBlock({
  index,
  rowCount,
  forced,
  root,
  children,
}: {
  index: number;
  rowCount: number;
  forced: boolean;
  root: RefObject<HTMLDivElement | null>;
  children: () => ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<{ visible: boolean; height: number | null }>(() => ({
    visible: typeof IntersectionObserver === "undefined",
    height: null,
  }));
  useEffect(() => {
    const element = ref.current;
    if (!element || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry) return;
        setView((current) =>
          current.visible === entry.isIntersecting
            ? current
            : {
                visible: entry.isIntersecting,
                // Leaving the render window: remember the real rendered height.
                height: entry.isIntersecting ? current.height : entry.boundingClientRect.height,
              },
        );
      },
      { root: root.current, rootMargin: RENDER_MARGIN },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [root]);
  const show = view.visible || forced;
  return (
    <div
      ref={ref}
      className="diff-block"
      data-block={index}
      style={show ? undefined : { height: view.height ?? rowCount * ROW_ESTIMATE }}
    >
      {show ? children() : null}
    </div>
  );
}

function Cell({
  tokens,
  line,
  number,
  changed,
  kind,
  pane,
}: {
  tokens: Token[] | undefined;
  line: number | null | undefined;
  /** The line's original number. */
  number: number | null;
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
        {number}
      </span>
      <span className="line-marker" aria-hidden="true">
        {marker}
      </span>
      <span className="line-text">
        {(tokens ?? []).map((token, i) =>
          token.kind === "plain" ? (
            token.text
          ) : (
            <span key={i} className={`tok-${token.kind}`}>
              {token.text}
            </span>
          ),
        )}
      </span>
    </div>
  );
}
