/**
 * Outline: the diagram's groups, declarations and members as an accessible
 * tree (WAI-ARIA tree pattern with an active descendant), windowed for long
 * lists. Choosing a declaration pins it, exactly as in the diagram.
 */
import { useEffect, useMemo, useRef, useState } from "react";

import { t } from "../../i18n/en-US";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { DiagramFilters } from "./model";
import { compareNode } from "./compare";
import { ancestorsOf, nodeKey, outlineRows, outlineTree, type OutlineRow } from "./outline";
import { useArchitectureStore } from "./store";

const ROW_HEIGHT = 26;
/** Rows drawn before the first scroll event reports the real height. */
const INITIAL_HEIGHT = 1200;
const OVERSCAN = 12;

export function OutlineView({
  diagram,
  filters,
  only,
}: {
  diagram: ArchitectureDiagram;
  filters: DiagramFilters;
  only?: ReadonlySet<string>;
}) {
  const pinned = useArchitectureStore((s) => s.pinned);
  const pin = useArchitectureStore((s) => s.pin);
  const tree = useMemo(() => outlineTree(diagram, filters, only), [diagram, filters, only]);
  // Top-level groups start open; a pinned declaration's groups too.
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => {
    const open = new Set(tree.roots.filter((r) => r.type === "group").map((r) => r.key));
    if (pinned) for (const key of ancestorsOf(diagram, pinned)) open.add(key);
    return open;
  });
  const rows = useMemo(() => outlineRows(tree, expanded), [tree, expanded]);
  const [active, setActive] = useState<string | null>(() => (pinned ? nodeKey(pinned) : null));
  const activeIndex = Math.max(
    0,
    rows.findIndex((r) => r.item.key === active),
  );
  const current = rows[activeIndex];

  const listRef = useRef<HTMLDivElement>(null);
  const [scroll, setScroll] = useState({ top: 0, height: INITIAL_HEIGHT });

  // Keep the active row in view.
  useEffect(() => {
    const element = listRef.current;
    if (!element) return;
    const top = activeIndex * ROW_HEIGHT;
    if (top < element.scrollTop) element.scrollTop = top;
    else if (top + ROW_HEIGHT > element.scrollTop + element.clientHeight) {
      element.scrollTop = top + ROW_HEIGHT - element.clientHeight;
    }
  }, [activeIndex]);

  const first = Math.max(0, Math.floor(scroll.top / ROW_HEIGHT) - OVERSCAN);
  const last = Math.min(rows.length, Math.ceil((scroll.top + scroll.height) / ROW_HEIGHT) + OVERSCAN);

  const toggle = (key: string, open?: boolean) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (open ?? !next.has(key)) next.add(key);
      else next.delete(key);
      return next;
    });
  };

  const choose = (row: OutlineRow) => {
    setActive(row.item.key);
    if (row.item.type === "group") {
      if (row.expandable) toggle(row.item.key);
      const module = row.item.group.module;
      if (module && diagram.nodes.some((n) => n.id === module)) pin(module);
    } else {
      pin(row.item.node.id);
    }
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (!current) return;
    const move = (index: number) => {
      const row = rows[Math.min(rows.length - 1, Math.max(0, index))];
      if (row) setActive(row.item.key);
    };
    switch (event.key) {
      case "ArrowDown":
        move(activeIndex + 1);
        break;
      case "ArrowUp":
        move(activeIndex - 1);
        break;
      case "Home":
        move(0);
        break;
      case "End":
        move(rows.length - 1);
        break;
      case "PageDown":
        move(activeIndex + Math.floor(scroll.height / ROW_HEIGHT));
        break;
      case "PageUp":
        move(activeIndex - Math.floor(scroll.height / ROW_HEIGHT));
        break;
      case "ArrowRight":
        if (current.expandable && !expanded.has(current.item.key)) toggle(current.item.key, true);
        else if (current.expandable) move(activeIndex + 1);
        break;
      case "ArrowLeft":
        if (current.expandable && expanded.has(current.item.key)) toggle(current.item.key, false);
        else if (current.parent) setActive(current.parent);
        break;
      case "Enter":
        if (event.shiftKey) {
          if (!compare(current)) return;
        } else {
          choose(current);
        }
        break;
      case " ":
        choose(current);
        break;
      default:
        return;
    }
    event.preventDefault();
  };

  /** Opens a row's source comparison (pinning a declaration); false when it has none. */
  const compare = (row: OutlineRow): boolean => {
    const { item } = row;
    if (item.type === "member") {
      compareNode(item.node.id, { id: item.member.id, deleted: item.member.status === "deleted" });
      return true;
    }
    const id = item.type === "group" ? item.group.module : item.node.id;
    if (!id || !diagram.nodes.some((n) => n.id === id)) return false;
    pin(id);
    compareNode(id);
    return true;
  };

  return (
    <div
      ref={listRef}
      className="outline"
      role="tree"
      aria-label={t.architecture.outline.label}
      tabIndex={0}
      aria-activedescendant={current ? domId(current.item.key) : undefined}
      onKeyDown={onKeyDown}
      onContextMenu={(event) => {
        // The context-menu key acts on the active row; a click on a row's own.
        const key = (event.target as Element).closest<HTMLElement>("[data-key]")?.dataset.key;
        const row = rows.find((r) => r.item.key === key) ?? current;
        if (row && compare(row)) event.preventDefault();
      }}
      onScroll={(event) => setScroll({ top: event.currentTarget.scrollTop, height: event.currentTarget.clientHeight })}
    >
      {rows.length === 0 ? <p className="muted pad">{t.architecture.allFiltered}</p> : null}
      <div style={{ height: rows.length * ROW_HEIGHT, position: "relative" }}>
        {rows.slice(first, last).map((row, offset) => (
          <OutlineRowView
            key={row.item.key}
            row={row}
            top={(first + offset) * ROW_HEIGHT}
            active={row === current}
            pinned={row.item.type === "node" && row.item.node.id === pinned}
            expanded={expanded.has(row.item.key)}
            onClick={() => choose(row)}
            onToggle={() => toggle(row.item.key)}
          />
        ))}
      </div>
    </div>
  );
}

/** A DOM identifier for a tree key (keys may contain any character). */
function domId(key: string): string {
  let hash = 0;
  for (let i = 0; i < key.length; i += 1) hash = (Math.imul(31, hash) + key.charCodeAt(i)) | 0;
  return `outline-${(hash >>> 0).toString(36)}-${key.length}`;
}

function OutlineRowView({
  row,
  top,
  active,
  pinned,
  expanded,
  onClick,
  onToggle,
}: {
  row: OutlineRow;
  top: number;
  active: boolean;
  pinned: boolean;
  expanded: boolean;
  onClick: () => void;
  onToggle: () => void;
}) {
  const { item } = row;
  const status = item.type === "group" ? item.group.status : item.type === "node" ? item.node.status : item.member.status;
  const name = item.type === "group" ? item.group.label : item.type === "node" ? item.node.name : item.member.signature;
  const kind = item.type === "group" ? item.group.kind : item.type === "node" ? item.node.kind : item.member.kind;
  const detail = item.type === "node" ? item.node.path : null;
  return (
    <div
      id={domId(item.key)}
      data-key={item.key}
      role="treeitem"
      aria-level={row.level}
      aria-posinset={row.position}
      aria-setsize={row.siblings}
      aria-expanded={row.expandable ? expanded : undefined}
      aria-selected={pinned}
      aria-label={[name, kind, t.architecture.status[status], detail].filter(Boolean).join(", ")}
      className={`outline-row${active ? " active" : ""}${pinned ? " pinned" : ""}`}
      style={{ top, paddingLeft: 8 + (row.level - 1) * 18 }}
      onClick={onClick}
    >
      <span
        className="outline-twisty"
        aria-hidden="true"
        onClick={(event) => {
          event.stopPropagation();
          if (row.expandable) onToggle();
        }}
      >
        {row.expandable ? (expanded ? "▾" : "▸") : ""}
      </span>
      {status !== "unchanged" ? (
        <span className={`status-badge status-${status}`} aria-hidden="true">
          {t.architecture.badge[status]}
        </span>
      ) : (
        <span className="status-badge placeholder" aria-hidden="true" />
      )}
      <span className={item.type === "member" ? "outline-name code" : "outline-name"}>{name}</span>
      <span className="muted small" aria-hidden="true">
        {kind}
        {detail ? ` · ${detail}` : ""}
      </span>
    </div>
  );
}

