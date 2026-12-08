import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";

import { DEFAULT_FILTERS } from "./model";
import { ancestorsOf, outlineRows, outlineTree } from "./outline";
import { OutlineView } from "./OutlineView";
import { useArchitectureStore } from "./store";
import { diagram, group, member, node } from "./testDiagram";

const model = diagram({
  groups: [
    group("pkg", { kind: "package", label: "pkg" }),
    group("module:pkg/b.py#", { parent: "pkg", module: "pkg/b.py#", label: "b" }),
    group("module:pkg/a.py#", { parent: "pkg", module: "pkg/a.py#", label: "a" }),
  ],
  nodes: [
    node("pkg/a.py#", { kind: "module", group: "module:pkg/a.py#" }),
    node("pkg/a.py#fn:make", { kind: "function", parent: "pkg/a.py#", group: "module:pkg/a.py#", status: "added" }),
    node("pkg/a.py#class:User", {
      group: "module:pkg/a.py#",
      status: "modified",
      members: [member("field:name"), member("method:rename", { kind: "method", status: "added" })],
    }),
    node("pkg/b.py#class:Audit", { group: "module:pkg/b.py#" }),
  ],
});

const keys = (expanded: string[]) =>
  outlineRows(outlineTree(model, DEFAULT_FILTERS), new Set(expanded)).map((r) => `${r.level}:${r.item.key}`);

describe("outline tree", () => {
  it("nests groups, then declarations by name, then members, without repeating module nodes", () => {
    expect(keys(["g:pkg", "g:module:pkg/a.py#", "n:pkg/a.py#class:User"])).toEqual([
      "1:g:pkg",
      "2:g:module:pkg/a.py#",
      "3:n:pkg/a.py#fn:make",
      "3:n:pkg/a.py#class:User",
      "4:m:pkg/a.py#class:User:field:name",
      "4:m:pkg/a.py#class:User:method:rename",
      "2:g:module:pkg/b.py#",
    ]);
  });

  it("follows the filters and the dependency focus", () => {
    const changed = outlineTree(model, { ...DEFAULT_FILTERS, view: "changed" });
    expect(outlineRows(changed, new Set(["g:pkg"])).map((r) => r.item.key)).toEqual(["g:pkg", "g:module:pkg/a.py#"]);
    const focused = outlineTree(model, DEFAULT_FILTERS, new Set(["pkg/b.py#class:Audit"]));
    expect(outlineRows(focused, new Set(["g:pkg"])).map((r) => r.item.key)).toEqual(["g:pkg", "g:module:pkg/b.py#"]);
  });

  it("lists the groups to open to show a declaration", () => {
    expect(ancestorsOf(model, "pkg/a.py#class:User")).toEqual(["g:module:pkg/a.py#", "g:pkg"]);
    expect(ancestorsOf(model, "missing")).toEqual([]);
  });
});

describe("OutlineView", () => {
  beforeEach(() => {
    useArchitectureStore.getState().reset();
  });

  it("is a keyboard-operable tree whose choice pins the declaration", () => {
    render(<OutlineView diagram={model} filters={DEFAULT_FILTERS} />);
    const tree = screen.getByRole("tree", { name: "Architecture outline" });
    expect(screen.getByRole("treeitem", { name: /^pkg, package/ })).toHaveAttribute("aria-expanded", "true");

    fireEvent.keyDown(tree, { key: "ArrowDown" });
    const moduleA = screen.getByRole("treeitem", { name: /^a, module/ });
    expect(tree).toHaveAttribute("aria-activedescendant", moduleA.id);
    expect(moduleA).toHaveAttribute("aria-expanded", "false");

    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(moduleA).toHaveAttribute("aria-expanded", "true");
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    const user = screen.getByRole("treeitem", { name: /^User, class, Modified/ });
    expect(tree).toHaveAttribute("aria-activedescendant", user.id);
    expect(user).toHaveAttribute("aria-level", "3");

    fireEvent.keyDown(tree, { key: "Enter" });
    expect(useArchitectureStore.getState().pinned).toBe("pkg/a.py#class:User");
    expect(user).toHaveAttribute("aria-selected", "true");

    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(tree).toHaveAttribute("aria-activedescendant", moduleA.id);
  });
});
