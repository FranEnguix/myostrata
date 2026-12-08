import { useEffect, useRef, useState } from "react";

import { t } from "../../i18n/en-US";
import { ipc } from "../../services/ipc";
import type { CompareWindowSummary } from "../../types/generated/CompareWindowSummary";

/** Toolbar menu listing open comparison windows, to focus or close them. */
export function CompareWindowsMenu() {
  const [open, setOpen] = useState(false);
  const [windows, setWindows] = useState<CompareWindowSummary[]>([]);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  const reload = () =>
    ipc
      .listCompareWindows()
      .then(setWindows)
      .catch(() => setWindows([]));

  useEffect(() => {
    if (!open) return;
    void reload();
    const onPointer = (event: PointerEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setOpen(false);
        button.current?.focus();
      }
    };
    window.addEventListener("pointerdown", onPointer);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onPointer);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div className="menu-root" ref={root}>
      <button
        ref={button}
        type="button"
        aria-haspopup="true"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        title={t.compare.windows}
      >
        ⧉ <span className="visually-hidden">{t.compare.windows}</span>
      </button>
      {open ? (
        <div className="menu-popover" role="group" aria-label={t.compare.windows}>
          <h2 className="menu-title">{t.compare.windows}</h2>
          {windows.length === 0 ? <p className="muted small pad">{t.compare.noWindows}</p> : null}
          <ul className="menu-list">
            {windows.map((w) => (
              <li key={w.label} className="menu-item">
                <button
                  type="button"
                  className="link-button"
                  aria-label={t.compare.focus(w.path)}
                  onClick={() => {
                    void ipc.focusCompareWindow(w.label);
                    setOpen(false);
                  }}
                >
                  {w.frozen ? <span aria-hidden="true">❄ </span> : null}
                  {w.path}
                  <span className="muted small">
                    {" "}
                    · {w.frozen ? t.compare.frozen : w.mode === "follow" ? t.compare.follow : t.compare.independent}
                  </span>
                </button>
                <button
                  type="button"
                  aria-label={t.compare.closeOne(w.path)}
                  onClick={() => void ipc.closeCompareWindows(w.label).then(reload)}
                >
                  ×
                </button>
              </li>
            ))}
          </ul>
          {windows.length > 1 ? (
            <button type="button" onClick={() => void ipc.closeCompareWindows(null).then(reload)}>
              {t.compare.closeAll}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
