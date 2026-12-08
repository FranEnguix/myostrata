/**
 * Diagram search (Ctrl+K) and `Go to group`. Selecting a result reveals,
 * centers and pins it, changing the filters that hid it and saying so.
 */
import { useId, useMemo, useState } from "react";

import { t } from "../../i18n/en-US";
import { SEARCH_LIMIT, groupTree, searchDiagram, type SearchResult } from "./search";
import { useArchitectureStore } from "./store";

export const SEARCH_INPUT_ID = "architecture-search";

export function SearchBox() {
  const diagram = useArchitectureStore((s) => s.shown);
  const revealResult = useArchitectureStore((s) => s.revealResult);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const listId = useId();
  const results = useMemo(() => (diagram ? searchDiagram(diagram, query) : []), [diagram, query]);
  const showing = open && query.trim().length > 0;
  const current = Math.min(active, Math.max(0, results.length - 1));

  const choose = (result: SearchResult | undefined) => {
    if (!result) return;
    revealResult(result.nodeId, result.memberId);
    setOpen(false);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    switch (event.key) {
      case "ArrowDown":
        setOpen(true);
        setActive(Math.min(results.length - 1, current + 1));
        break;
      case "ArrowUp":
        setActive(Math.max(0, current - 1));
        break;
      case "Enter":
        choose(results[current]);
        break;
      case "Escape":
        if (showing) setOpen(false);
        else if (query) setQuery("");
        else event.currentTarget.blur();
        break;
      default:
        return;
    }
    event.preventDefault();
  };

  return (
    <div className="search-box">
      <input
        id={SEARCH_INPUT_ID}
        type="search"
        role="combobox"
        aria-label={t.architecture.search.label}
        aria-expanded={showing}
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={showing && results.length > 0 ? `${listId}-${current}` : undefined}
        placeholder={t.architecture.search.placeholder}
        value={query}
        disabled={!diagram}
        onChange={(event) => {
          setQuery(event.target.value);
          setActive(0);
          setOpen(true);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onKeyDown={onKeyDown}
      />
      {showing ? (
        <div className="search-results">
          <div className="muted small search-count" aria-live="polite">
            {results.length === 0 ? t.architecture.search.none : t.architecture.search.results(results.length)}
          </div>
          <ul id={listId} role="listbox" aria-label={t.architecture.search.label}>
            {results.map((result, index) => (
              <li
                key={`${result.nodeId}|${result.memberId ?? ""}`}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={index === current}
                className={index === current ? "active" : undefined}
                // Keep the input focused so the list stays open until a choice.
                onMouseDown={(event) => {
                  event.preventDefault();
                  choose(result);
                }}
                onMouseEnter={() => setActive(index)}
              >
                {result.status !== "unchanged" ? (
                  <span className={`status-badge status-${result.status}`} title={t.architecture.status[result.status]}>
                    {t.architecture.badge[result.status]}
                  </span>
                ) : (
                  <span className="status-badge placeholder" aria-hidden="true" />
                )}
                <span className="search-label">{result.label}</span>
                <span className="muted small search-detail">
                  {result.memberId ? `${t.architecture.search.member} · ` : `${result.kind} · `}
                  {result.detail}
                </span>
              </li>
            ))}
          </ul>
          {results.length === SEARCH_LIMIT ? (
            <div className="muted small search-count">{t.architecture.search.more(SEARCH_LIMIT)}</div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

export function GoToGroup() {
  const diagram = useArchitectureStore((s) => s.shown);
  const revealGroup = useArchitectureStore((s) => s.revealGroup);
  const tree = useMemo(() => groupTree(diagram?.groups ?? []), [diagram]);
  return (
    <select
      className="go-to-group"
      aria-label={t.architecture.goToGroupLabel}
      value=""
      disabled={tree.length === 0}
      onChange={(event) => {
        if (event.target.value) revealGroup(event.target.value);
      }}
    >
      <option value="">{t.architecture.goToGroup}</option>
      {tree.map(({ group, depth }) => (
        <option key={group.id} value={group.id}>
          {`${"  ".repeat(depth)}${group.label}`}
        </option>
      ))}
    </select>
  );
}
