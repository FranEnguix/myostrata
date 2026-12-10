import { describe, expect, it } from "vitest";

import { describe as describeTarget, highlightOf, nodesHighlight, pinnedTarget, targetOf } from "./interaction";
import { layoutDiagram } from "./layout";
import type { TextMeasure } from "./measure";
import { DEFAULT_FILTERS, visibleGraph } from "./model";
import { diagram, edge, group, member, node } from "./testDiagram";

const measure: TextMeasure = (text) => text.length * 7;

const model = diagram({
  groups: [group("module:a.py#", { module: "a.py#" }), group("module:b.py#", { module: "b.py#" })],
  nodes: [
    node("a.py#", { kind: "module", group: "module:a.py#" }),
    node("a.py#fn:make", { kind: "function", parent: "a.py#", group: "module:a.py#", status: "added" }),
    node("a.py#class:User", {
      group: "module:a.py#",
      status: "modified",
      renamed: true,
      formerName: "Person",
      formerQualifiedName: "Person",
      lines: { added: 3, removed: 1 },
      members: [member("field:name", { status: "added" })],
      membersChanged: 1,
    }),
    node("b.py#class:Admin", { group: "module:b.py#" }),
    node("b.py#class:Audit", { group: "module:b.py#" }),
  ],
  edges: [
    edge("b.py#class:Admin", "a.py#class:User", { kind: "generalization", status: "added" }),
    edge("a.py#fn:make", "a.py#class:User"),
    edge("b.py#class:Audit", "b.py#class:Admin", { kind: "association", label: "subject", evidenceCount: 2 }),
  ],
});

async function arrange() {
  return layoutDiagram(visibleGraph(model, DEFAULT_FILTERS, new Set()), measure);
}

describe("targets", () => {
  it("reads the nearest drawn element from the DOM", () => {
    document.body.innerHTML = `
      <svg>
        <g data-target="node" data-id="n1">
          <g data-target="row" data-id="r1" data-node="n1"><text id="inside-row">x</text></g>
          <rect id="inside-node" />
        </g>
        <rect id="outside" />
      </svg>`;
    expect(targetOf(document.getElementById("inside-row"))).toEqual({ type: "row", node: "n1", row: "r1" });
    expect(targetOf(document.getElementById("inside-node"))).toEqual({ type: "node", id: "n1" });
    expect(targetOf(document.getElementById("outside"))).toBeNull();
    expect(targetOf(null)).toBeNull();
  });

  it("finds a pinned function as a row of its module's box", async () => {
    const layout = await arrange();
    expect(pinnedTarget(layout, "a.py#class:User")).toEqual({ type: "node", id: "a.py#class:User" });
    expect(pinnedTarget(layout, "a.py#fn:make")).toEqual({ type: "row", node: "a.py#", row: "a.py#fn:make" });
    expect(pinnedTarget(layout, "missing")).toBeNull();
  });
});

describe("highlightOf", () => {
  it("keeps a node, its neighbors and their relationships", async () => {
    const layout = await arrange();
    const highlight = highlightOf(layout, { type: "node", id: "a.py#class:User" });
    expect([...(highlight?.nodes ?? [])].sort()).toEqual(["a.py#", "a.py#class:User", "b.py#class:Admin"]);
    expect(highlight?.edges.size).toBe(2);
    expect(highlight?.nodes.has("b.py#class:Audit")).toBe(false);
  });

  it("keeps a relationship with its two endpoints", async () => {
    const layout = await arrange();
    const association = layout.edges.find((e) => e.edge.kind === "association");
    const highlight = highlightOf(layout, { type: "edge", id: association?.edge.id ?? "" });
    expect([...(highlight?.nodes ?? [])].sort()).toEqual(["b.py#class:Admin", "b.py#class:Audit"]);
  });

  it("keeps the boxes of a set of declarations and the relationships between them", async () => {
    const layout = await arrange();
    // A function drawn as a row highlights its module's box.
    const highlight = nodesHighlight(layout, new Set(["a.py#fn:make", "a.py#class:User", "gone"]));
    expect([...(highlight?.nodes ?? [])].sort()).toEqual(["a.py#", "a.py#class:User"]);
    expect([...(highlight?.edges ?? [])].length).toBe(1);
    expect(nodesHighlight(layout, new Set(["gone"]))).toBeNull();
    expect(nodesHighlight(layout, new Set())).toBeNull();
  });

  it("does not fade anything for groups or nothing", async () => {
    const layout = await arrange();
    expect(highlightOf(layout, null)).toBeNull();
    expect(highlightOf(layout, { type: "group", id: "module:b.py#" })).toBeNull();
  });
});

describe("tooltips", () => {
  it("describes a renamed, modified declaration with its counts", async () => {
    const layout = await arrange();
    const tip = describeTarget({ type: "node", id: "a.py#class:User" }, model, layout);
    expect(tip?.title).toBe("User");
    expect(tip?.status).toBe("modified");
    expect(tip?.lines).toEqual(["Modified", "Renamed from Person", "+3 −1", "1 member changed"]);
    expect(tip?.code).toBe("m.py");
  });

  it("describes a module row with the declaration's own facts", async () => {
    const layout = await arrange();
    const tip = describeTarget({ type: "row", node: "a.py#", row: "a.py#fn:make" }, model, layout);
    expect(tip?.title).toBe("make");
    expect(tip?.status).toBe("added");
    expect(tip?.lines[0]).toBe("Added");
  });

  it("describes a relationship with its endpoints, label and evidence", async () => {
    const layout = await arrange();
    const association = layout.edges.find((e) => e.edge.kind === "association");
    const tip = describeTarget({ type: "edge", id: association?.edge.id ?? "" }, model, layout);
    expect(tip?.title).toBe("Audit → Admin");
    expect(tip?.subtitle).toBe("Association");
    expect(tip?.lines).toEqual(["Unchanged", "subject", "2 occurrences in the source"]);
  });
});
