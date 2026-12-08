import { t } from "../i18n/en-US";
import type { PathList as Paths } from "../types/generated/PathList";

/** A few example paths, with how many more there are. */
export function PathList({ paths }: { paths: Paths }) {
  const rest = paths.count - paths.examples.length;
  return (
    <ul className="path-list">
      {paths.examples.map((path) => (
        <li key={path}>
          <code>{path}</code>
        </li>
      ))}
      {rest > 0 ? <li className="muted">{t.common.more(rest)}</li> : null}
    </ul>
  );
}
