import { describe, expect, it } from "vitest";

import { DEFAULT_FILTERS, initialCollapsed, visibleGraph, type VisualNode } from "./model";
import { diagram, edge, external, group, member, node } from "./testDiagram";

const ids = (nodes: VisualNode[]) => nodes.map((n) => n.id).sort();

describe("visibleGraph", () => {
  const model = diagram({
    groups: [group("pkg", { kind: "package" }), group("module:m.py#", { parent: "pkg", module: "m.py#" })],
    nodes: [
      // The backend rolls a changed row up into its module.
      node("m.py#", { kind: "module", status: "modified" }),
      node("m.py#fn:helper", { kind: "function", parent: "m.py#", status: "modified", signature: "def helper()" }),
      node("m.py#class:User", {
        parent: "m.py#",
        members: [member("field:name"), member("method:greet", { kind: "method", status: "added" })],
      }),
      node("m.py#class:Role", { parent: "m.py#" }),
    ],
    edges: [edge("m.py#fn:helper", "m.py#class:User"), edge("m.py#class:User", "m.py#class:Role")],
  });

  it("draws free functions as rows of their module's box", () => {
    const graph = visibleGraph(model, DEFAULT_FILTERS, new Set());
    expect(ids(graph.nodes)).toEqual(["m.py#", "m.py#class:Role", "m.py#class:User"]);
    const module = graph.nodes.find((n) => n.id === "m.py#");
    expect(module?.type === "symbol" && module.rows.map((r) => [r.text, r.compartment, r.status])).toEqual([
      ["def helper()", "operations", "modified"],
    ]);
    const user = graph.nodes.find((n) => n.id === "m.py#class:User");
    expect(user?.type === "symbol" && user.rows.map((r) => r.compartment)).toEqual(["attributes", "operations"]);
    // The row's relationship leaves from the module's box.
    expect(graph.edges.map((e) => [e.source, e.target])).toEqual([
      ["m.py#", "m.py#class:User"],
      ["m.py#class:User", "m.py#class:Role"],
    ]);
    expect(graph.groups.map((g) => g.id).sort()).toEqual(["module:m.py#", "pkg"]);
  });

  it("represents a module without rows or relationships by its frame", () => {
    const plain = diagram({
      ...model,
      nodes: model.nodes.filter((n) => n.kind !== "function"),
      edges: [edge("m.py#class:User", "m.py#class:Role")],
    });
    const graph = visibleGraph(plain, DEFAULT_FILTERS, new Set());
    expect(ids(graph.nodes)).toEqual(["m.py#class:Role", "m.py#class:User"]);
    // Its own relationship makes it a box.
    const importing = diagram({ ...plain, edges: [edge("m.py#", "m.py#class:Role")] });
    expect(ids(visibleGraph(importing, DEFAULT_FILTERS, new Set()).nodes)).toContain("m.py#");
  });

  it("shows only changes in the changed view", () => {
    const graph = visibleGraph(model, { ...DEFAULT_FILTERS, view: "changed" }, new Set());
    // The module is shown for its changed row; Role and User are unchanged.
    expect(ids(graph.nodes)).toEqual(["m.py#"]);
    expect(graph.filteredNodes).toBe(2);
    expect(graph.edges).toEqual([]);
  });

  it("aggregates collapsed groups and merges their relationships", () => {
    const two = diagram({
      groups: [group("a", { kind: "directory" }), group("b", { kind: "directory" })],
      nodes: [
        node("a1", { group: "a" }),
        node("a2", { group: "a" }),
        node("b1", { group: "b" }),
      ],
      edges: [edge("a1", "b1"), edge("a2", "b1"), edge("a1", "a2")],
    });
    const graph = visibleGraph(two, DEFAULT_FILTERS, new Set(["a"]));
    expect(ids(graph.nodes)).toEqual(["a", "b1"]);
    const aggregate = graph.nodes.find((n) => n.id === "a");
    expect(aggregate?.type === "aggregate" && aggregate.components).toBe(2);
    // Two edges into b1 become one; the edge inside the group disappears.
    expect(graph.edges).toHaveLength(1);
    expect(graph.edges[0]?.edgeIds).toHaveLength(2);
    expect(graph.groups.map((g) => g.id)).toEqual(["b"]);
  });

  it("groups external placeholders by library and can hide them", () => {
    const withExternals = diagram({
      groups: [group("module:m.py#", { module: "m.py#" })],
      nodes: [node("m.py#class:User")],
      externals: [external("external:python:requests/Session", "requests"), external("external:python:os", "os")],
      edges: [edge("m.py#class:User", "external:python:requests/Session", { external: true })],
    });
    const graph = visibleGraph(withExternals, DEFAULT_FILTERS, new Set());
    const placeholder = graph.nodes.find((n) => n.type === "external");
    expect(placeholder?.id).toBe("external:python:requests/Session");
    expect(graph.groups.find((g) => g.kind === "external")?.label).toBe("requests");
    // Unreferenced externals are not drawn.
    expect(graph.nodes.some((n) => n.id === "external:python:os")).toBe(false);
    const hidden = visibleGraph(withExternals, { ...DEFAULT_FILTERS, showExternals: false }, new Set());
    expect(hidden.nodes.some((n) => n.type === "external")).toBe(false);
    expect(hidden.edges).toEqual([]);
  });

  it("hides filtered relationship kinds and languages", () => {
    const graph = visibleGraph(model, { ...DEFAULT_FILTERS, hiddenRelations: ["dependency"] }, new Set());
    expect(graph.edges).toEqual([]);
    const none = visibleGraph(model, { ...DEFAULT_FILTERS, hiddenLanguages: ["python"] }, new Set());
    expect(none.nodes).toEqual([]);
    expect(none.groups).toEqual([]);
  });

  it("limits the diagram to a group's subtree and to matching paths", () => {
    const scoped = diagram({
      groups: [
        group("app", { kind: "package" }),
        group("app/core", { kind: "package", parent: "app" }),
        group("lib", { kind: "package" }),
      ],
      nodes: [
        node("a#class:A", { group: "app/core", path: "app/core/a.py" }),
        node("b#class:B", { group: "lib", path: "lib/b.py", formerPath: "app/old_b.py" }),
        node("c#class:C", { group: "app", path: "app/c.py" }),
      ],
      edges: [edge("a#class:A", "b#class:B"), edge("a#class:A", "c#class:C")],
    });
    const inApp = visibleGraph(scoped, { ...DEFAULT_FILTERS, scopeGroup: "app" }, new Set());
    expect(ids(inApp.nodes)).toEqual(["a#class:A", "c#class:C"]);
    // Relationships to declarations outside the scope are hidden with them.
    expect(inApp.edges.map((e) => e.target)).toEqual(["c#class:C"]);
    expect(inApp.filteredNodes).toBe(1);
    // Case-insensitive substring, trimmed.
    const byPath = visibleGraph(scoped, { ...DEFAULT_FILTERS, path: " APP/C.py" }, new Set());
    expect(ids(byPath.nodes)).toEqual(["c#class:C"]);
    // A former path matches too, so a moved file stays findable by its old location.
    const former = visibleGraph(scoped, { ...DEFAULT_FILTERS, path: "old_b" }, new Set());
    expect(ids(former.nodes)).toEqual(["b#class:B"]);
  });
});

describe("initialCollapsed", () => {
  it("opens small models and splits large ones at the first branching level", () => {
    const small = diagram({ groups: [group("a")], nodes: [node("x", { group: "a" })] });
    expect(initialCollapsed(small, DEFAULT_FILTERS).size).toBe(0);

    const groups = [group("root", { kind: "package" }), group("a", { parent: "root" }), group("b", { parent: "root" })];
    const nodes = Array.from({ length: 300 }, (_, i) => node(`n${i}`, { group: i % 2 ? "a" : "b" }));
    const large = diagram({ groups, nodes });
    expect([...initialCollapsed(large, DEFAULT_FILTERS)]).toEqual(["a", "b"]);
    // A budget below the split collapses the parent level as well.
    expect([...initialCollapsed(large, DEFAULT_FILTERS, 1)].sort()).toEqual(["a", "b", "root"]);
  });
});
