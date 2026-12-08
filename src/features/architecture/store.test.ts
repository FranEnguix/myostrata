import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../../services/ipc";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import { DEFAULT_FILTERS } from "./model";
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
  useArchitectureStore.setState({ filters: DEFAULT_FILTERS });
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

  it("keeps the pin only while its declaration exists", async () => {
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().pin("a.py#class:User");
    getArchitecture.mockResolvedValueOnce({ ...model, nodes: [node("other", { group: "module:a.py#" })] });
    await useArchitectureStore.getState().request("s", 2);
    expect(useArchitectureStore.getState().pinned).toBeNull();
  });

  it("reveals a declaration by expanding the groups around it", async () => {
    getArchitecture.mockResolvedValueOnce(model);
    await useArchitectureStore.getState().request("s", 1);
    useArchitectureStore.getState().setCollapsed(new Set(["pkg", "module:a.py#"]));
    useArchitectureStore.getState().reveal("a.py#class:User");
    const state = useArchitectureStore.getState();
    expect(state.pinned).toBe("a.py#class:User");
    expect([...(state.collapsed ?? [])]).toEqual([]);
    expect(state.revealRequest).toEqual({ id: "a.py#class:User", sequence: 1 });
  });
});
