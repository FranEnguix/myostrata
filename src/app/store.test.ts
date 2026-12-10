import { ask } from "@tauri-apps/plugin-dialog";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../services/ipc";
import type { ComparisonDto } from "../types/generated/ComparisonDto";
import type { RefSnapshot } from "../types/generated/RefSnapshot";
import type { RepositorySummary } from "../types/generated/RepositorySummary";
import type { Selection } from "../types/generated/Selection";
import { currentResult, endpointKey, sameEndpoint, useMainStore } from "./store";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn() }));
vi.mock("../services/ipc", () => ({
  ipc: {
    compareSelection: vi.fn(),
    refreshRefs: vi.fn(),
    getHistoryPage: vi.fn(),
    setUpdatesPaused: vi.fn(),
    listCompareWindows: vi.fn(),
    openRepository: vi.fn(),
    getEnvironment: vi.fn(),
  },
}));

describe("endpoint identity", () => {
  it("distinguishes refs at the same commit", () => {
    expect(
      sameEndpoint({ kind: "localBranch", refName: "refs/heads/a" }, { kind: "localBranch", refName: "refs/heads/b" }),
    ).toBe(false);
  });

  it("distinguishes a branch from a tag with the same short name", () => {
    expect(endpointKey({ kind: "localBranch", refName: "refs/heads/v1" })).not.toBe(
      endpointKey({ kind: "tag", refName: "refs/tags/v1" }),
    );
  });

  it("treats special points as singletons", () => {
    expect(sameEndpoint({ kind: "workingTree" }, { kind: "workingTree" })).toBe(true);
    expect(sameEndpoint({ kind: "index" }, { kind: "head" })).toBe(false);
  });
});

describe("currentResult", () => {
  it("keeps showing the previous result while loading", () => {
    expect(currentResult({ status: "idle" })).toBeNull();
    expect(currentResult({ status: "loading", previous: null })).toBeNull();
  });
});

describe("automatic updates", () => {
  const refs = { head: { state: "branch", refName: "refs/heads/main" } } as unknown as RefSnapshot;
  const result = { comparisonId: 2, files: [] } as unknown as ComparisonDto;
  const event = (changes: Partial<{ worktree: boolean; index: boolean; refs: boolean }>) => ({
    sessionId: "s1",
    revision: 1,
    changes: { worktree: false, index: false, refs: false, rescan: false, ...changes },
  });
  const open = (selection: Selection, paused = false) =>
    useMainStore.setState({
      session: { id: "s1", repository: {} as RepositorySummary, refs },
      selection: { selection, effective: { base: selection.a, target: selection.b, samePoint: false } },
      live: { paused, pending: false, mode: "events" },
      comparison: { status: "idle" },
    });

  beforeEach(() => {
    vi.mocked(ipc.compareSelection).mockReset().mockResolvedValue(result);
    vi.mocked(ipc.refreshRefs).mockReset().mockResolvedValue(refs);
    vi.mocked(ipc.getHistoryPage).mockReset().mockResolvedValue({ offset: 0, total: 0, rows: [] });
  });

  it("compares again when a change affects A or B", async () => {
    open({ a: { kind: "head" }, b: { kind: "workingTree" } });
    await useMainStore.getState().repositoryChanged(event({ worktree: true }));
    expect(ipc.compareSelection).toHaveBeenCalledTimes(1);
    expect(useMainStore.getState().comparison).toEqual({ status: "ready", result });
  });

  it("ignores changes while paused and changes of another repository", async () => {
    open({ a: { kind: "head" }, b: { kind: "workingTree" } }, true);
    await useMainStore.getState().repositoryChanged(event({ worktree: true }));
    open({ a: { kind: "head" }, b: { kind: "workingTree" } });
    await useMainStore.getState().repositoryChanged({ ...event({ worktree: true }), sessionId: "s0" });
    expect(ipc.compareSelection).not.toHaveBeenCalled();
  });

  it("only updates the refs when the compared commits cannot change", async () => {
    const commit = (c: string) => ({ kind: "commit" as const, id: c.repeat(40) });
    open({ a: commit("a"), b: commit("b") });
    const moved = { head: { state: "branch", refName: "refs/heads/topic" } } as unknown as RefSnapshot;
    vi.mocked(ipc.refreshRefs).mockResolvedValue(moved);
    await useMainStore.getState().repositoryChanged(event({ worktree: true }));
    expect(ipc.refreshRefs).not.toHaveBeenCalled();
    await useMainStore.getState().repositoryChanged(event({ refs: true }));
    expect(ipc.compareSelection).not.toHaveBeenCalled();
    expect(useMainStore.getState().session?.refs).toBe(moved);
    expect(ipc.getHistoryPage).toHaveBeenCalled();
  });

  it("finishes a running update, then runs one more for everything that changed meanwhile", async () => {
    open({ a: { kind: "head" }, b: { kind: "workingTree" } });
    const releases: (() => void)[] = [];
    vi.mocked(ipc.compareSelection).mockImplementation(
      () => new Promise((resolve) => releases.push(() => resolve(result))),
    );
    const first = useMainStore.getState().repositoryChanged(event({ worktree: true }));
    await useMainStore.getState().repositoryChanged(event({ index: true }));
    await useMainStore.getState().repositoryChanged(event({ worktree: true }));
    expect(ipc.compareSelection).toHaveBeenCalledTimes(1);
    releases[0]?.();
    await vi.waitFor(() => expect(ipc.compareSelection).toHaveBeenCalledTimes(2));
    releases[1]?.();
    await first;
    expect(ipc.compareSelection).toHaveBeenCalledTimes(2);
  });
});

describe("switching repositories", () => {
  const open = { id: "s1", repository: { displayName: "first" } as RepositorySummary, refs: {} as RefSnapshot };

  beforeEach(() => {
    vi.mocked(ask).mockReset();
    vi.mocked(ipc.openRepository).mockReset();
    vi.mocked(ipc.listCompareWindows).mockReset();
    useMainStore.setState({ session: open });
  });

  it("keeps the repository and its comparison windows when the switch is cancelled", async () => {
    vi.mocked(ipc.listCompareWindows).mockResolvedValue([{}, {}] as never);
    vi.mocked(ask).mockResolvedValue(false);
    await useMainStore.getState().openRepository("/other");
    expect(ask).toHaveBeenCalledWith(expect.stringContaining("2"), expect.anything());
    expect(ipc.openRepository).not.toHaveBeenCalled();
    expect(useMainStore.getState().session).toBe(open);
  });

  it("opens the other repository once the windows may close, and asks nothing without windows", async () => {
    vi.mocked(ipc.listCompareWindows).mockResolvedValue([{}] as never);
    vi.mocked(ask).mockResolvedValue(true);
    vi.mocked(ipc.openRepository).mockRejectedValue({ code: "NOT_A_REPOSITORY", message: "No." });
    await useMainStore.getState().openRepository("/other");
    expect(ipc.openRepository).toHaveBeenCalledWith("/other");

    vi.mocked(ask).mockClear();
    vi.mocked(ipc.listCompareWindows).mockResolvedValue([]);
    await useMainStore.getState().openRepository("/third");
    expect(ask).not.toHaveBeenCalled();
    expect(ipc.openRepository).toHaveBeenCalledWith("/third");
  });
});
