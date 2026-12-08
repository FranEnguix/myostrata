/** Builders for small diagrams in tests. */
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { DiagramEdge } from "../../types/generated/DiagramEdge";
import type { DiagramExternal } from "../../types/generated/DiagramExternal";
import type { DiagramGroup } from "../../types/generated/DiagramGroup";
import type { DiagramMember } from "../../types/generated/DiagramMember";
import type { DiagramNode } from "../../types/generated/DiagramNode";

export function member(id: string, patch: Partial<DiagramMember> = {}): DiagramMember {
  const [kind, name] = id.split(":") as [DiagramMember["kind"], string];
  return {
    id,
    kind,
    name,
    signature: `${name}()`,
    visibility: "public",
    isStatic: false,
    isAbstract: false,
    status: "unchanged",
    ...patch,
  };
}

export function node(id: string, patch: Partial<DiagramNode> = {}): DiagramNode {
  const name = id.includes(":") ? (id.split(":").pop() ?? id) : id;
  return {
    id,
    language: "python",
    kind: "class",
    name,
    qualifiedName: name,
    signature: `class ${name}`,
    visibility: "public",
    stereotypes: [],
    isAbstract: false,
    typeParameters: [],
    group: "module:m.py#",
    path: "m.py",
    hasDocumentation: false,
    status: "unchanged",
    renamed: false,
    moved: false,
    structural: false,
    partial: false,
    membersChanged: 0,
    edgesAdded: 0,
    edgesRemoved: 0,
    members: [],
    membersOmitted: false,
    ...patch,
  };
}

export function group(id: string, patch: Partial<DiagramGroup> = {}): DiagramGroup {
  return {
    id,
    kind: "module",
    label: id,
    status: "unchanged",
    summary: { added: 0, deleted: 0, modified: 0, relocated: 0, unchanged: 0, unknown: 0, lines: null },
    ...patch,
  };
}

export function edge(source: string, target: string, patch: Partial<DiagramEdge> = {}): DiagramEdge {
  const kind = patch.kind ?? "dependency";
  return {
    id: `${kind}|${source}|${target}|`,
    kind,
    source,
    target,
    external: false,
    provenance: "declared",
    status: "unchanged",
    evidenceCount: 1,
    ...patch,
  };
}

export function external(id: string, library: string): DiagramExternal {
  return { id, language: "python", library, path: id.split("/"), standard: false, status: "unchanged" };
}

export function diagram(patch: Partial<ArchitectureDiagram>): ArchitectureDiagram {
  const coverage = { files: 1, complete: 1, partial: 0, notAnalyzed: 0, diagnostics: 0 };
  return {
    perspective: "combined",
    matchingVersion: 1,
    nodes: [],
    groups: [],
    edges: [],
    externals: [],
    totals: {
      added: 0,
      deleted: 0,
      modified: 0,
      unchanged: 0,
      relocated: 0,
      unknown: 0,
      renamed: 0,
      moved: 0,
      membersChanged: 0,
      edgesAdded: 0,
      edgesRemoved: 0,
      edgesUnknown: 0,
    },
    baseCoverage: coverage,
    targetCoverage: coverage,
    limited: false,
    membersOmitted: false,
    ...patch,
  };
}
