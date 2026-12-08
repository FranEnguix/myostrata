import { describe, expect, it } from "vitest";

import { DEFAULT_FILTERS } from "./model";
import { filtersRevealing, groupTree, searchDiagram } from "./search";
import { diagram, group, member, node } from "./testDiagram";

const model = diagram({
  nodes: [
    node("a.py#class:UserStore", { path: "a.py", qualifiedName: "a.UserStore" }),
    node("b.py#class:User", {
      path: "b.py",
      qualifiedName: "b.User",
      status: "relocated",
      renamed: true,
      formerName: "Person",
      formerQualifiedName: "b.Person",
    }),
    node("c.py#class:User", { path: "c.py", qualifiedName: "c.User", status: "deleted" }),
    node("d.py#class:Session", {
      path: "src/auth/d.py",
      members: [member("field:user"), member("method:users_of", { kind: "method", status: "added" })],
    }),
    node("e.py#fn:load", { kind: "function", path: "e.py", language: "rust" }),
  ],
});

const ids = (query: string) => searchDiagram(model, query).map((r) => `${r.nodeId}${r.memberId ? `/${r.memberId}` : ""}`);

describe("searchDiagram", () => {
  it("puts exact names first, then prefixes, then members, with paths disambiguating", () => {
    expect(ids("user")).toEqual([
      "b.py#class:User",
      "c.py#class:User",
      "a.py#class:UserStore",
      "d.py#class:Session/field:user",
      "d.py#class:Session/method:users_of",
    ]);
    const [first, second] = searchDiagram(model, "USER");
    expect(first?.detail).toBe("b.py");
    expect(second?.detail).toBe("c.py");
  });

  it("finds historical names, paths, kinds and change states", () => {
    expect(ids("person")).toEqual(["b.py#class:User"]);
    expect(ids("src/auth")).toEqual(["d.py#class:Session"]);
    expect(ids("function")).toEqual(["e.py#fn:load"]);
    expect(ids("deleted")).toEqual(["c.py#class:User"]);
    expect(ids("renamed")).toEqual(["b.py#class:User"]);
  });

  it("returns nothing for a blank query and respects the limit", () => {
    expect(searchDiagram(model, "   ")).toEqual([]);
    expect(searchDiagram(model, "user", 2)).toHaveLength(2);
  });
});

describe("filtersRevealing", () => {
  it("leaves filters alone when the declaration is shown", () => {
    expect(filtersRevealing(node("x"), DEFAULT_FILTERS, new Map())).toBeNull();
  });

  it("changes exactly the filters that hide a declaration and describes them", () => {
    const hidden = node("x", { language: "rust", status: "unchanged" });
    const change = filtersRevealing(hidden, {
      ...DEFAULT_FILTERS,
      view: "changed",
      hiddenLanguages: ["rust", "python"],
      hiddenStatuses: ["unchanged", "added"],
    }, new Map());
    expect(change?.filters).toEqual({
      ...DEFAULT_FILTERS,
      view: "combined",
      hiddenLanguages: ["python"],
      hiddenStatuses: ["added"],
    });
    expect(change?.changes).toEqual(["Switched to Combined", "Showing Rust", "Showing Unchanged"]);
  });

  it("clears a group or path scope that hides a declaration", () => {
    const groups = new Map([
      ["g:app", group("g:app", { label: "app" })],
      ["g:lib", group("g:lib", { label: "lib" })],
      ["g:lib/io", group("g:lib/io", { label: "io", parent: "g:lib" })],
    ]);
    const inside = node("x", { group: "g:lib/io", path: "lib/io/read.py" });
    expect(filtersRevealing(inside, { ...DEFAULT_FILTERS, scopeGroup: "g:lib", path: "IO/" }, groups)).toBeNull();
    const change = filtersRevealing(inside, { ...DEFAULT_FILTERS, scopeGroup: "g:app", path: "app/" }, groups);
    expect(change?.filters).toEqual(DEFAULT_FILTERS);
    expect(change?.changes).toEqual(["Cleared the group filter “app”", "Cleared the path filter “app/”"]);
  });
});

describe("groupTree", () => {
  it("lists groups depth-first by label", () => {
    const tree = groupTree([
      group("b", { label: "b" }),
      group("a/z", { label: "z", parent: "a" }),
      group("a", { label: "a" }),
      group("a/m", { label: "m", parent: "a" }),
    ]);
    expect(tree.map(({ group: g, depth }) => `${depth}:${g.id}`)).toEqual(["0:a", "1:a/m", "1:a/z", "0:b"]);
  });
});
