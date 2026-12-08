import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { useMainStore } from "../../app/store";
import { ipc } from "../../services/ipc";
import type { ManagedWorktree } from "../../types/generated/ManagedWorktree";
import { OpenWorktreeDialog } from "./OpenWorktreeDialog";
import { WorktreesDialog } from "./WorktreesDialog";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(), open: vi.fn() }));
vi.mock("../../services/ipc", () => ({
  ipc: {
    openWorktree: vi.fn(),
    listWorktrees: vi.fn(),
    removeWorktree: vi.fn(),
    revealWorktree: vi.fn(),
  },
  toAppError: (error: unknown) => error,
}));

const commit = "abcdef0123456789abcdef0123456789abcdef01";

const clean: ManagedWorktree = {
  id: "w1",
  path: "C:/data/worktrees/w1/demo",
  commonDir: "C:/repo/.git",
  repositoryName: "demo",
  commit,
  label: "main",
  createdAtMs: 0,
  state: "clean",
  note: null,
  thisSession: true,
};

const updateSettings = vi.fn(() => Promise.resolve());

function setIntroSeen(seen: boolean) {
  useMainStore.setState({
    session: { id: "s1" } as never,
    settings: { worktreeIntroSeen: seen } as never,
    updateSettings,
  });
}

beforeEach(() => {
  vi.mocked(ipc.openWorktree).mockReset();
  vi.mocked(ipc.listWorktrees).mockReset();
  vi.mocked(ipc.removeWorktree).mockReset();
  vi.mocked(ipc.revealWorktree).mockReset();
  updateSettings.mockClear();
});

describe("OpenWorktreeDialog", () => {
  it("explains worktrees the first time before creating one", async () => {
    setIntroSeen(false);
    vi.mocked(ipc.openWorktree).mockResolvedValue({ worktree: clean, reused: false, unconverted: null });
    render(<OpenWorktreeDialog commit={commit} label="main" onClose={vi.fn()} />);
    expect(screen.getByRole("dialog", { name: "Temporary worktrees" })).toBeTruthy();
    expect(screen.getByText(/It is not a sandbox/)).toBeTruthy();
    expect(ipc.openWorktree).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Create worktree" }));
    expect(updateSettings).toHaveBeenCalledWith({ worktreeIntroSeen: true });
    await screen.findByText("The worktree is ready.");
    expect(ipc.openWorktree).toHaveBeenCalledWith("s1", commit, "main");
    expect(screen.getByText(clean.path)).toBeTruthy();

    vi.mocked(ipc.revealWorktree).mockResolvedValue(null);
    fireEvent.click(screen.getByRole("button", { name: "Show in file manager" }));
    expect(ipc.revealWorktree).toHaveBeenCalledWith("w1");
  });

  it("creates directly once explained, and lists unconverted files", async () => {
    setIntroSeen(true);
    vi.mocked(ipc.openWorktree).mockResolvedValue({
      worktree: clean,
      reused: true,
      unconverted: { count: 3, examples: ["assets/a.png"] },
    });
    render(<OpenWorktreeDialog commit={commit} label="main" onClose={vi.fn()} />);
    await screen.findByText("An unchanged worktree of this commit was reused.");
    expect(screen.getByText("assets/a.png")).toBeTruthy();
    expect(screen.getByText("and 2 more")).toBeTruthy();
  });

  it("shows why a worktree could not be created", async () => {
    setIntroSeen(true);
    vi.mocked(ipc.openWorktree).mockRejectedValue({
      code: "UNSUPPORTED_REPOSITORY",
      message: "This commit has files that need a content filter program.",
      retryable: false,
      details: "data.bin",
    });
    render(<OpenWorktreeDialog commit={commit} label="v1" onClose={vi.fn()} />);
    await screen.findByText("This commit has files that need a content filter program.");
    expect(screen.getByText("data.bin")).toBeTruthy();
  });
});

describe("WorktreesDialog", () => {
  it("lists worktrees, removes unchanged ones and explains kept ones", async () => {
    const kept: ManagedWorktree = {
      ...clean,
      id: "w2",
      path: "C:/data/worktrees/w2/demo",
      state: "protected",
      note: "It has untracked or ignored files.",
      thisSession: false,
    };
    vi.mocked(ipc.listWorktrees).mockResolvedValueOnce([clean, kept]).mockResolvedValueOnce([kept]);
    vi.mocked(ipc.removeWorktree).mockResolvedValue(clean);
    render(<WorktreesDialog onClose={vi.fn()} />);
    await screen.findByText(clean.path);
    expect(screen.getByText("It has untracked or ignored files.")).toBeTruthy();
    expect(screen.getByText("From an earlier session")).toBeTruthy();
    expect(screen.getByText(/git worktree remove "C:\/data\/worktrees\/w2\/demo"/)).toBeTruthy();
    // Only the unchanged worktree can be removed here.
    const remove = screen.getAllByRole("button", { name: "Remove" });
    expect(remove).toHaveLength(1);

    fireEvent.click(remove[0] as HTMLElement);
    await waitFor(() => expect(ipc.listWorktrees).toHaveBeenCalledTimes(2));
    await screen.findByText(kept.path);
    expect(screen.queryByText(clean.path)).toBeNull();
    expect(ipc.removeWorktree).toHaveBeenCalledWith("w1");
  });

  it("says when there are none", async () => {
    vi.mocked(ipc.listWorktrees).mockResolvedValue([]);
    render(<WorktreesDialog onClose={vi.fn()} />);
    await screen.findByText("There are no temporary worktrees.");
  });
});
