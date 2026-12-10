import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../../services/ipc";
import type { CommitChangesDto } from "../../types/generated/CommitChangesDto";
import type { CommitComponentDto } from "../../types/generated/CommitComponentDto";
import { diagram, node } from "../architecture/testDiagram";
import { hoveredChanges, matchDiagram, useCommitChanges } from "./commitChanges";

vi.mock("../../services/ipc", () => ({
  ipc: { getCommitChanges: vi.fn() },
  toAppError: (error: unknown) => error,
}));

function component(id: string, patch: Partial<CommitComponentDto> = {}): CommitComponentDto {
  return {
    id,
    target: id,
    name: id,
    qualifiedName: id,
    kind: "class",
    path: "a.py",
    status: "modified",
    ...patch,
  };
}

function changes(components: CommitComponentDto[], patch: Partial<CommitChangesDto> = {}): CommitChangesDto {
  return {
    commit: "c".repeat(40),
    parent: "p".repeat(40),
    components,
    total: components.length,
    added: 0,
    deleted: 0,
    modified: components.length,
    unknown: 0,
    limited: false,
    ...patch,
  };
}

describe("matchDiagram", () => {
  it("finds a commit's declarations in the diagram by either side's identifier", () => {
    const model = diagram({
      nodes: [
        node("a.py#class:User", { base: "a.py#class:User", target: "a.py#class:User" }),
        // Renamed since the commit: A's identifier is the commit's.
        node("a.py#class:Account", { base: "a.py#class:Person", target: "a.py#class:Account" }),
        // Deleted in B: the node keeps A's identifier.
        node("a.py#class:Old", { base: "a.py#class:Old" }),
      ],
    });
    const found = matchDiagram(
      model,
      changes([
        component("a.py#class:User"),
        component("a.py#class:Person"),
        component("a.py#class:Old", { target: null, base: "a.py#class:Old", status: "deleted" }),
        component("b.py#class:Gone"),
      ]),
    );
    expect([...found.nodes].sort()).toEqual(["a.py#class:Account", "a.py#class:Old", "a.py#class:User"]);
    expect(found.unmatched.map((c) => c.id)).toEqual(["b.py#class:Gone"]);
  });

  it("lists everything as unmatched without a diagram", () => {
    const found = matchDiagram(null, changes([component("x")]));
    expect(found.nodes.size).toBe(0);
    expect(found.unmatched).toHaveLength(1);
  });
});

describe("useCommitChanges", () => {
  beforeEach(() => {
    vi.mocked(ipc.getCommitChanges).mockReset();
    useCommitChanges.getState().reset();
  });

  it("asks once per commit and keeps the answer", async () => {
    const answer = changes([component("x")]);
    vi.mocked(ipc.getCommitChanges).mockResolvedValue(answer);
    const { request } = useCommitChanges.getState();
    request("s1", "c1");
    request("s1", "c1");
    expect(ipc.getCommitChanges).toHaveBeenCalledTimes(1);
    expect(useCommitChanges.getState().entries.get("c1")).toEqual({ status: "loading" });
    await vi.waitFor(() => expect(useCommitChanges.getState().entries.get("c1")?.status).toBe("ready"));
    request("s1", "c1");
    expect(ipc.getCommitChanges).toHaveBeenCalledTimes(1);
  });

  it("asks again after a failure, and forgets everything for another repository", async () => {
    vi.mocked(ipc.getCommitChanges).mockRejectedValueOnce({ code: "internal", message: "no" });
    const { request } = useCommitChanges.getState();
    request("s1", "c1");
    await vi.waitFor(() => expect(useCommitChanges.getState().entries.get("c1")?.status).toBe("error"));
    vi.mocked(ipc.getCommitChanges).mockResolvedValue(changes([]));
    request("s1", "c1");
    expect(ipc.getCommitChanges).toHaveBeenCalledTimes(2);

    useCommitChanges.getState().hover("c1");
    request("s2", "c9");
    expect(useCommitChanges.getState().entries.has("c1")).toBe(false);
    expect(useCommitChanges.getState().hovered).toBeNull();
  });

  it("highlights only a hovered commit whose changes are known", () => {
    const known = changes([component("x")]);
    const unknown = changes([], { unavailable: "No parent." });
    const entries = new Map([
      ["c1", { status: "ready" as const, changes: known }],
      ["c2", { status: "ready" as const, changes: unknown }],
      ["c3", { status: "loading" as const }],
    ]);
    expect(hoveredChanges({ entries, hovered: "c1" })).toBe(known);
    expect(hoveredChanges({ entries, hovered: "c2" })).toBeNull();
    expect(hoveredChanges({ entries, hovered: "c3" })).toBeNull();
    expect(hoveredChanges({ entries, hovered: null })).toBeNull();
  });
});
