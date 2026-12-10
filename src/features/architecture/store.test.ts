import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../../services/ipc";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import { DEFAULT_FILTERS, DEFAULT_VISIBLE_BUDGET } from "./model";
import { useArchitectureStore } from "./store";
import { diagram, group, node } from "./testDiagram";

vi.mock("../../services/ipc", () => ({
  ipc: { getArchitecture: vi.fn() },
  events: { architectureProgress: "architecture-progress" },
}));

const getArchitecture = vi.mocked(ipc.getArchitecture);

const model = diagram({
  groups: [group("pkg", { kind: "package" }), group("module:a.py#", { parent: "pkg", module: "a.py#" })],
  nodes: [node("a.py#class:User", { group: "module:a.py#" })],
});

function deferred() {
  let resolve: (value: ArchitectureDiagram) => void = () => undefined;
  const promise = new Promise<ArchitectureDiagram>((r) => (resolve = r));
  return { promise, resolve };
}

beforeEach(() => {
  getArchitecture.mockReset();
  useArchitectureStore.getState().reset();
  useArchitectureStore.setState({ filters: DEFAULT_FILTERS, budget: DEFAULT_VISIBLE_BUDGET });
});

describe("architecture store", () => {
  it("never lets an older response replace a newer one", async () => {
    const first = deferred();
    const second = deferred();
    getArchitecture.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const older = useArchitectureStore.getState().request("s", 1);
    const newer = useArchitectureStore.getState().request("s", 2);
    second.resolve({ ...model, nodes: [node("new")] });
    await newer;
    first.resolve(model);
    await older;
    const { load } = useArchitectureStore.getState();
    expect(load.status === "ready" && load.comparisonId).toBe(2);
    expect(useArchitectureStore.getState().shown?.nodes[0]?.id).toBe("new");
  });

  it("ignores a superseded generation and keeps waiting for the newer comparison", async () => {
    getArchitecture.mockRejectedValueOnce({ code: "STALE_GENERATION", message: "Superseded." });
    await useArchitectureStore.getState().request("s", 1);
    expect(useArchitectureStore.getState().load.status).toBe("loading");
  });

  it("keeps the pin only while its declaration exists, and says when it is gone", async () => {
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().pin("a.py#class:User");
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 2);
    expect(useArchitectureStore.getState()).toMatchObject({ pinned: "a.py#class:User", pinNotice: null });
    getArchitecture.mockResolvedValueOnce({ ...model, nodes: [node("other", { group: "module:a.py#" })] });
    await useArchitectureStore.getState().request("s", 3);
    expect(useArchitectureStore.getState().pinned).toBeNull();
    expect(useArchitectureStore.getState().pinNotice).toBe(
      "The pinned component User is no longer in this comparison, so the pin was cleared.",
    );
    useArchitectureStore.getState().pin("other");
    expect(useArchitectureStore.getState().pinNotice).toBeNull();
  });

  it("reveals a declaration by expanding the groups around it", async () => {
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().setCollapsed(new Set(["pkg", "module:a.py#"]));
    useArchitectureStore.getState().reveal("a.py#class:User");
    const state = useArchitectureStore.getState();
    expect(state.pinned).toBe("a.py#class:User");
    expect([...(state.collapsed ?? [])]).toEqual([]);
    expect(state.revealRequest).toEqual({ kind: "node", id: "a.py#class:User", sequence: 1 });
  });

  it("reveals a search result's member and clears it with the next pin", async () => {
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().setFilters({ hiddenLanguages: ["python"] });
    useArchitectureStore.getState().revealResult("a.py#class:User", "field:name");
    let state = useArchitectureStore.getState();
    expect(state.filters.hiddenLanguages).toEqual([]);
    expect(state.revealNotice).toEqual(["Showing Python"]);
    expect(state.pinnedMember).toBe("field:name");
    useArchitectureStore.getState().pin("a.py#class:User");
    state = useArchitectureStore.getState();
    expect(state.pinnedMember).toBeNull();
  });

  it("collapses groups again to stay within the budget, and says so", async () => {
    const big = diagram({
      groups: [group("p1"), group("p2")],
      nodes: [
        node("a", { group: "p1" }),
        node("b", { group: "p1" }),
        node("c", { group: "p2" }),
        node("d", { group: "p2" }),
      ],
    });
    getArchitecture.mockResolvedValueOnce(big);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.setState({ budget: 3 });
    useArchitectureStore.getState().setCollapsed(new Set());
    expect([...(useArchitectureStore.getState().collapsed ?? [])]).toEqual(["p1"]);
    expect(useArchitectureStore.getState().budgetNotice).toBe(1);

    // Expanding a group keeps it open and collapses another instead.
    useArchitectureStore.getState().toggleGroup("p1");
    expect([...(useArchitectureStore.getState().collapsed ?? [])]).toEqual(["p2"]);
    useArchitectureStore.getState().dismissBudgetNotice();
    expect(useArchitectureStore.getState().budgetNotice).toBeNull();
  });

  it("collapses more groups when the budget is lowered, and says so", async () => {
    const big = diagram({
      groups: [group("p1"), group("p2")],
      nodes: [
        node("a", { group: "p1" }),
        node("b", { group: "p1" }),
        node("c", { group: "p2" }),
        node("d", { group: "p2" }),
      ],
    });
    getArchitecture.mockResolvedValueOnce(big);
    await useArchitectureStore.getState().request("s", 1);
    expect(useArchitectureStore.getState().collapsed?.size).toBe(0);
    useArchitectureStore.getState().setBudget(3);
    const state = useArchitectureStore.getState();
    expect(state.budget).toBe(3);
    expect(state.collapsed?.size).toBe(1);
    expect(state.budgetNotice).toBe(1);
  });

  it("goes to a group by expanding it and its ancestors", async () => {
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().setCollapsed(new Set(["pkg", "module:a.py#", "other"]));
    useArchitectureStore.getState().revealGroup("module:a.py#");
    const state = useArchitectureStore.getState();
    expect([...(state.collapsed ?? [])]).toEqual(["other"]);
    expect(state.revealRequest).toEqual({ kind: "group", id: "module:a.py#", sequence: 1 });
    expect(state.pinned).toBeNull();
  });

  it("clears a group filter that excludes the group to go to, or that no longer exists", async () => {
    const two = diagram({
      groups: [...model.groups, group("lib", { kind: "package" })],
      nodes: [...model.nodes, node("lib.py#class:Io", { group: "lib" })],
    });
    getArchitecture.mockResolvedValueOnce(two);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().setFilters({ scopeGroup: "pkg" });
    // Inside the scope (or around it): kept.
    useArchitectureStore.getState().revealGroup("module:a.py#");
    expect(useArchitectureStore.getState().filters.scopeGroup).toBe("pkg");
    // Outside: cleared, with a notice.
    useArchitectureStore.getState().revealGroup("lib");
    expect(useArchitectureStore.getState().filters.scopeGroup).toBeNull();
    expect(useArchitectureStore.getState().revealNotice).toEqual(["Cleared the group filter “pkg”"]);

    useArchitectureStore.getState().setFilters({ scopeGroup: "lib" });
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 2);
    expect(useArchitectureStore.getState().filters.scopeGroup).toBeNull();
  });
});
