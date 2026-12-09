import { useCallback, useRef, type ReactNode } from "react";

import { t } from "../i18n/en-US";

interface SidePanelProps {
  side: "left" | "right";
  title: string;
  width: number;
  collapsed: boolean;
  minWidth: number;
  maxWidth: number;
  onResize: (width: number) => void;
  onResizeEnd: (width: number) => void;
  onToggle: () => void;
  children: ReactNode;
}

/**
 * A resizable side panel that collapses to a narrow rail. The collapse control
 * stays visible and keyboard-operable in both states.
 */
export function SidePanel(props: SidePanelProps) {
  const { side, title, width, collapsed, minWidth, maxWidth, onResize, onResizeEnd, onToggle, children } = props;
  const drag = useRef<{ startX: number; startWidth: number; last: number } | null>(null);

  const clamp = useCallback((value: number) => Math.min(maxWidth, Math.max(minWidth, value)), [maxWidth, minWidth]);

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { startX: event.clientX, startWidth: width, last: width };
  };
  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    const delta = event.clientX - drag.current.startX;
    const next = clamp(drag.current.startWidth + (side === "left" ? delta : -delta));
    drag.current.last = next;
    onResize(next);
  };
  const onPointerUp = () => {
    if (drag.current) onResizeEnd(drag.current.last);
    drag.current = null;
  };
  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 48 : 16;
    const grow = side === "left" ? "ArrowRight" : "ArrowLeft";
    const shrink = side === "left" ? "ArrowLeft" : "ArrowRight";
    if (event.key === grow || event.key === shrink) {
      event.preventDefault();
      const next = clamp(width + (event.key === grow ? step : -step));
      onResize(next);
      onResizeEnd(next);
    }
  };

  const toggle = (
    <button
      type="button"
      className="icon-button panel-toggle"
      aria-label={`${collapsed ? t.common.expand : t.common.collapse}: ${title}`}
      aria-expanded={!collapsed}
      onClick={onToggle}
    >
      {(side === "left") === collapsed ? "›" : "‹"}
    </button>
  );

  if (collapsed) {
    return (
      <aside className={`side-panel rail ${side}`} aria-label={title}>
        {toggle}
        <span className="rail-title">{title}</span>
      </aside>
    );
  }
  return (
    <aside className={`side-panel ${side}`} style={{ width }} aria-label={title}>
      <header className="panel-header">
        <h2>{title}</h2>
        {toggle}
      </header>
      <div className="panel-body">{children}</div>
      <div
        className={`panel-resizer ${side}`}
        role="separator"
        aria-orientation="vertical"
        aria-label={t.common.resize(title)}
        aria-valuenow={width}
        aria-valuemin={minWidth}
        aria-valuemax={maxWidth}
        tabIndex={0}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={onKeyDown}
      />
    </aside>
  );
}
