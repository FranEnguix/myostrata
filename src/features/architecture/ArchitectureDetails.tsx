/**
 * Right panel in the Architecture view: the pinned declaration's facts,
 * members and relationships, or how to read the diagram.
 */
import { useState } from "react";

import { currentResult, useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { DiagramEdge } from "../../types/generated/DiagramEdge";
import type { DiagramNode } from "../../types/generated/DiagramNode";
import type { EdgeStatus } from "../../types/generated/EdgeStatus";
import type { RelationshipKind } from "../../types/generated/RelationshipKind";
import { ComparisonSummary } from "../comparison/ComparisonDetails";
import { openFileComparison } from "../comparison/windows";
import { compareNode } from "./compare";
import { linesText, statusText } from "./interaction";
import { visibilityMarker } from "./model";
import type { FocusDepth, FocusDirection } from "./neighborhood";
import { useArchitectureStore } from "./store";

const STATUSES: ChangeStatus[] = ["added", "deleted", "modified", "relocated", "unchanged", "unknown"];
const KINDS: RelationshipKind[] = ["generalization", "realization", "association", "dependency", "composition", "aggregation"];
const EDGE_MARK: Record<EdgeStatus, string> = { added: "+", removed: "−", unchanged: "", unknown: "?" };

export function ArchitectureDetails() {
  const diagram = useArchitectureStore((s) => s.shown);
  const pinned = useArchitectureStore((s) => s.pinned);
  const node = pinned ? diagram?.nodes.find((n) => n.id === pinned) : undefined;
  return (
    <div className="details">
      <ComparisonSummary />
      {node && diagram ? <NodeDetails node={node} diagram={diagram} /> : <HowToReadDiagram />}
    </div>
  );
}

function NodeDetails({ node, diagram }: { node: DiagramNode; diagram: ArchitectureDiagram }) {
  const session = useMainStore((s) => s.session);
  const comparison = useMainStore((s) => s.comparison);
  const pin = useArchitectureStore((s) => s.pin);
  const reveal = useArchitectureStore((s) => s.revealResult);
  const result = currentResult(comparison);
  const file = result?.files.find(
    (f) => f.new?.path === node.path || f.old?.path === node.path || (node.formerPath && f.old?.path === node.formerPath),
  );
  const names = new Map(diagram.nodes.map((n) => [n.id, n.name]));
  const externals = new Map(diagram.externals.map((e) => [e.id, e]));
  const outgoing = diagram.edges.filter((e) => e.source === node.id);
  const incoming = diagram.edges.filter((e) => e.target === node.id && !e.external);
  const params = node.typeParameters.length ? `<${node.typeParameters.join(", ")}>` : "";

  const relation = (edge: DiagramEdge, other: string, external: boolean) => {
    const target = external ? externals.get(other) : undefined;
    const label = external ? (target?.path.join(target.language === "rust" ? "::" : ".") ?? other) : (names.get(other) ?? other);
    return (
      <li key={edge.id} className={`relation es-${edge.status}`}>
        <span className="relation-mark" aria-hidden="true">
          {EDGE_MARK[edge.status]}
        </span>
        <span className="muted small">{t.architecture.kinds[edge.kind]}</span>{" "}
        {external ? (
          <span>
            {label} <span className="muted small">{t.architecture.externalStereotype}</span>
          </span>
        ) : (
          <button type="button" className="link-button" onClick={() => reveal(other)}>
            {label}
          </button>
        )}
        {edge.label ? <span className="muted small"> · {edge.label}</span> : null}
        {edge.status !== "unchanged" ? (
          <span className="visually-hidden"> ({t.architecture.edgeStatus[edge.status]})</span>
        ) : null}
      </li>
    );
  };

  return (
    <section aria-labelledby="details-symbol">
      <h2 id="details-symbol" className="symbol-heading">
        {node.status !== "unchanged" ? (
          <span className={`status-badge status-${node.status}`} aria-hidden="true">
            {t.architecture.badge[node.status]}
          </span>
        ) : null}
        <span className="symbol-name">
          {node.name}
          {params}
        </span>
      </h2>
      <dl className="facts">
        <dt>{t.architecture.details.status}</dt>
        <dd>
          {statusText(node).map((line) => (
            <div key={line}>{line}</div>
          ))}
        </dd>
        <dt>{t.architecture.details.kind}</dt>
        <dd>
          {node.stereotypes.length ? node.stereotypes.map((s) => `«${s}»`).join(" ") + " " : ""}
          {node.kind} · {t.architecture.languages[node.language]} · {visibilityMarker(node.visibility)} {node.visibility}
          {node.isAbstract ? " · abstract" : ""}
        </dd>
        <dt>{t.architecture.details.qualifiedName}</dt>
        <dd>
          <code className="path">{node.qualifiedName}</code>
        </dd>
        {node.formerPath && node.formerPath !== node.path ? (
          <>
            <dt>{t.details.pathA}</dt>
            <dd>
              <code className="path">{node.formerPath}</code>
            </dd>
          </>
        ) : null}
        <dt>{node.status === "deleted" ? t.details.pathA : node.formerPath && node.formerPath !== node.path ? t.details.pathB : t.architecture.details.path}</dt>
        <dd>
          <code className="path">{node.path}</code>
        </dd>
        {node.strategy && node.strategy !== "identity" ? (
          <>
            <dt>{t.architecture.details.matchedBy}</dt>
            <dd>
              {t.architecture.details.strategies[node.strategy]}
              {node.similarity != null ? ` (${t.architecture.details.similarity(node.similarity)})` : ""}
            </dd>
          </>
        ) : null}
        {node.status !== "unchanged" && node.status !== "unknown" ? (
          <>
            <dt>{t.architecture.details.lines}</dt>
            <dd>{linesText(node.lines)}</dd>
          </>
        ) : null}
        <dt>{t.architecture.details.relations}</dt>
        <dd>{t.architecture.details.relationsChanged(node.edgesAdded, node.edgesRemoved)}</dd>
        {node.hasDocumentation ? (
          <>
            <dt />
            <dd className="muted small">{t.architecture.details.documented}</dd>
          </>
        ) : null}
      </dl>
      <div className="button-row">
        <button type="button" className="primary" onClick={() => compareNode(node.id)}
          title={t.common.shortcut(t.compare.compareCode, "Shift+Enter")}
        >
          {t.compare.compareCode}
        </button>
        {file && session && result ? (
          <button type="button" onClick={() => void openFileComparison(session.id, result.comparisonId, file.id)}>
            {t.architecture.details.compareFile}
          </button>
        ) : null}
        <button type="button" onClick={() => pin(null)}>
          {t.architecture.details.unpin}
        </button>
      </div>

      <FocusControls nodeId={node.id} />

      <h3>
        {t.architecture.details.members}
        {node.membersChanged > 0 ? (
          <span className="muted small"> · {t.architecture.details.membersChanged(node.membersChanged)}</span>
        ) : null}
      </h3>
      {node.members.length === 0 ? (
        <p className="muted small">{node.membersOmitted ? t.architecture.membersOmitted : t.architecture.details.none}</p>
      ) : (
        <ul className="member-list">
          {node.members.map((member) => (
            <li key={member.id} className={`member st-${member.status}`}>
              {member.status !== "unchanged" ? (
                <span className={`status-badge status-${member.status}`} title={t.architecture.status[member.status]}>
                  {t.architecture.badge[member.status]}
                </span>
              ) : (
                <span className="status-badge placeholder" aria-hidden="true" />
              )}
              <code className={member.isStatic ? "static" : undefined}>
                {visibilityMarker(member.visibility)} {member.signature}
              </code>
              {member.status !== "unchanged" && member.status !== "unknown" && member.lines ? (
                <span className="muted small"> {linesText(member.lines)}</span>
              ) : null}{" "}
              <button
                type="button"
                className="link-button small"
                aria-label={t.compare.compareMember(member.name)}
                onClick={() => compareNode(node.id, { id: member.id, deleted: member.status === "deleted" })}
              >
                {t.compare.compareShort}
              </button>
            </li>
          ))}
        </ul>
      )}

      <h3>{t.architecture.details.outgoing}</h3>
      {outgoing.length === 0 ? (
        <p className="muted small">{t.architecture.details.none}</p>
      ) : (
        <ul className="relation-list">{outgoing.map((e) => relation(e, e.target, e.external))}</ul>
      )}
      <h3>{t.architecture.details.incoming}</h3>
      {incoming.length === 0 ? (
        <p className="muted small">{t.architecture.details.none}</p>
      ) : (
        <ul className="relation-list">{incoming.map((e) => relation(e, e.source, false))}</ul>
      )}
    </section>
  );
}

const DIRECTIONS: FocusDirection[] = ["both", "incoming", "outgoing"];
const DEPTHS: FocusDepth[] = [1, 2, "all"];

/** Shows only the pinned declaration's dependency neighborhood. */
function FocusControls({ nodeId }: { nodeId: string }) {
  const focus = useArchitectureStore((s) => s.focus);
  const setFocus = useArchitectureStore((s) => s.setFocus);
  const clearFocus = useArchitectureStore((s) => s.clearFocus);
  const [direction, setDirection] = useState<FocusDirection>(focus?.direction ?? "both");
  const [depth, setDepth] = useState<FocusDepth>(focus?.depth ?? 1);
  return (
    <>
      <h3>{t.architecture.focus.title}</h3>
      <div className="focus-controls">
        <label>
          <span className="small muted">{t.architecture.focus.direction}</span>
          <select value={direction} onChange={(event) => setDirection(event.target.value as FocusDirection)}>
            {DIRECTIONS.map((d) => (
              <option key={d} value={d}>
                {t.architecture.focus.directions[d]}
              </option>
            ))}
          </select>
        </label>
        <label>
          <span className="small muted">{t.architecture.focus.depth}</span>
          <select
            value={String(depth)}
            onChange={(event) => setDepth(event.target.value === "all" ? "all" : (Number(event.target.value) as 1 | 2))}
          >
            {DEPTHS.map((d) => (
              <option key={d} value={String(d)}>
                {t.architecture.focus.depths[d]}
              </option>
            ))}
          </select>
        </label>
        <button type="button" onClick={() => setFocus({ nodeId, direction, depth })}>
          {t.architecture.focus.show}
        </button>
        {focus ? (
          <button type="button" onClick={clearFocus}>
            {t.architecture.focus.exit}
          </button>
        ) : null}
      </div>
    </>
  );
}

function HowToReadDiagram() {
  return (
    <section aria-labelledby="how-to-read-diagram">
      <h2 id="how-to-read-diagram">{t.details.howToRead}</h2>
      <ul className="help-list">
        {t.architecture.help.map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
      <h3>{t.architecture.statusLegend}</h3>
      <ul className="legend">
        {STATUSES.map((status) => (
          <li key={status}>
            <span className={`status-badge status-${status}`} aria-hidden="true">
              {t.architecture.badge[status]}
            </span>{" "}
            {t.architecture.status[status]}
          </li>
        ))}
      </ul>
      <h3>{t.architecture.notation}</h3>
      <ul className="legend notation">
        {KINDS.map((kind) => (
          <li key={kind}>
            <NotationSample kind={kind} /> {t.architecture.kinds[kind]}
          </li>
        ))}
      </ul>
    </section>
  );
}

function NotationSample({ kind }: { kind: RelationshipKind }) {
  const dashed = kind === "realization" || kind === "dependency";
  const end =
    kind === "generalization" || kind === "realization" ? (
      <path className="hollow" d="M34,2 L46,8 L34,14 Z" />
    ) : kind === "composition" ? (
      <path className="solid" d="M2,8 L9,4 L16,8 L9,12 Z" />
    ) : kind === "aggregation" ? (
      <path className="hollow" d="M2,8 L9,4 L16,8 L9,12 Z" />
    ) : (
      <path className="open" d="M37,3 L46,8 L37,13" />
    );
  return (
    <svg className="notation-sample" width="48" height="16" viewBox="0 0 48 16" aria-hidden="true">
      <line
        x1={kind === "composition" || kind === "aggregation" ? 16 : 2}
        y1={8}
        x2={kind === "generalization" || kind === "realization" ? 34 : 45}
        y2={8}
        strokeDasharray={dashed ? "5 3" : undefined}
      />
      {end}
    </svg>
  );
}
