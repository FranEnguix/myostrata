import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { useMainStore } from "../../app/store";
import { ipc } from "../../services/ipc";
import type { SwitchCheck } from "../../types/generated/SwitchCheck";
import { SwitchDialog } from "./SwitchDialog";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(), open: vi.fn() }));
vi.mock("../../services/ipc", () => ({
  ipc: {
    checkBranchSwitch: vi.fn(),
    switchBranch: vi.fn(),
  },
  toAppError: (error: unknown) => error,
}));

const ready: SwitchCheck = {
  currentRef: "refs/heads/main",
  currentCommit: "1111111aaaa",
  destinationRef: "refs/heads/feature",
  destinationCommit: "2222222bbbb",
  changedFiles: 3,
  blockers: [],
};

const refresh = vi.fn(() => Promise.resolve());

const onOpenWorktree = vi.fn();

function open() {
  const onClose = vi.fn();
  render(<SwitchDialog refName="refs/heads/feature" onClose={onClose} onOpenWorktree={onOpenWorktree} />);
  return onClose;
}

beforeEach(() => {
  vi.mocked(ipc.checkBranchSwitch).mockReset();
  vi.mocked(ipc.switchBranch).mockReset();
  refresh.mockClear();
  useMainStore.setState({
    session: { id: "s1" } as never,
    notice: null,
    refresh,
  });
});

describe("SwitchDialog", () => {
  it("shows both refs, switches on confirmation and refreshes", async () => {
    vi.mocked(ipc.checkBranchSwitch).mockResolvedValue(ready);
    vi.mocked(ipc.switchBranch).mockResolvedValue({ outcome: "switched", refName: "refs/heads/feature" });
    const onClose = open();
    expect(screen.getByRole("dialog", { name: "Switch to feature" })).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    await screen.findByText(/Git updates 3 files/);
    expect(screen.getByText("main")).toBeTruthy();
    expect(screen.getByText("feature")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Switch" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(ipc.switchBranch).toHaveBeenCalledWith("s1", "refs/heads/feature");
    expect(useMainStore.getState().notice).toBe("Switched to feature.");
    expect(refresh).toHaveBeenCalled();
  });

  it("lists blockers with example paths and checks again on request", async () => {
    vi.mocked(ipc.checkBranchSwitch).mockResolvedValueOnce({
      ...ready,
      blockers: [
        { kind: "unstagedChanges", paths: { count: 7, examples: ["src/a.rs", "src/b.rs"] } },
        { kind: "operationInProgress", operation: "rebase" },
      ],
    });
    open();
    await screen.findByText("Tracked files have changes that are not staged:");
    expect(screen.getByText("src/a.rs")).toBeTruthy();
    expect(screen.getByText("and 5 more")).toBeTruthy();
    expect(screen.getByText("A rebase is in progress. Finish or abort it first.")).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Switch" }).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Open in temporary worktree" }));
    expect(onOpenWorktree).toHaveBeenCalledWith("2222222bbbb", "feature");

    vi.mocked(ipc.checkBranchSwitch).mockResolvedValueOnce(ready);
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByText(/Git updates 3 files/);
    expect(ipc.checkBranchSwitch).toHaveBeenCalledTimes(2);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Switch" }).disabled).toBe(false);
  });

  it("reports a failed switch with Git's message and where HEAD is", async () => {
    vi.mocked(ipc.checkBranchSwitch).mockResolvedValue(ready);
    vi.mocked(ipc.switchBranch).mockResolvedValue({
      outcome: "failed",
      error: {
        code: "GIT_COMMAND_FAILED",
        message: "Git did not switch branches.",
        retryable: false,
        details: "error: unable to unlink old 'a.txt'",
      },
      currentRef: "refs/heads/main",
    });
    const onClose = open();
    await screen.findByText(/Git updates 3 files/);
    fireEvent.click(screen.getByRole("button", { name: "Switch" }));
    await screen.findByText("Git did not switch branches.");
    expect(screen.getByText("error: unable to unlink old 'a.txt'")).toBeTruthy();
    expect(screen.getByText("HEAD is now main.")).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    expect(refresh).toHaveBeenCalled();
  });

  it("closes on Escape", async () => {
    vi.mocked(ipc.checkBranchSwitch).mockResolvedValue(ready);
    const onClose = open();
    await screen.findByText(/Git updates 3 files/);
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });
});
