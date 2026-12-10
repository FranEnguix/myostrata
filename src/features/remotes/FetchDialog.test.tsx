import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { useMainStore } from "../../app/store";
import { ipc } from "../../services/ipc";
import type { FetchResult } from "../../types/generated/FetchResult";
import type { RemoteDto } from "../../types/generated/RemoteDto";
import { FetchDialog } from "./FetchDialog";

vi.mock("../../services/ipc", () => ({
  ipc: {
    listRemotes: vi.fn(),
    fetchRemote: vi.fn(),
    cancelFetch: vi.fn(),
  },
  toAppError: (error: unknown) => error,
}));

const remotes: RemoteDto[] = [
  { name: "backup", url: "git@example.com:me/repo.git", transport: "ssh" },
  {
    name: "origin",
    url: "https://example.com/me/repo.git",
    transport: "https",
  },
  {
    name: "mirror",
    url: "http://example.com/repo.git",
    transport: null,
    problem: "The remote uses an unencrypted protocol. Use HTTPS or SSH.",
  },
];

const refresh = vi.fn(() => Promise.resolve());

function open() {
  const onClose = vi.fn();
  render(<FetchDialog onClose={onClose} />);
  return onClose;
}

beforeEach(() => {
  vi.mocked(ipc.listRemotes).mockReset();
  vi.mocked(ipc.fetchRemote).mockReset();
  vi.mocked(ipc.cancelFetch).mockReset();
  vi.mocked(ipc.cancelFetch).mockResolvedValue(null);
  refresh.mockClear();
  useMainStore.setState({
    session: { id: "s1" } as never,
    refresh,
    fetchStatus: { succeededAt: null, failedRemote: null },
  });
});

describe("FetchDialog", () => {
  it("prefers origin, refuses unsafe remotes and shows what changed", async () => {
    vi.mocked(ipc.listRemotes).mockResolvedValue(remotes);
    const result: FetchResult = {
      remote: "origin",
      updates: [
        {
          change: "fastForward",
          refName: "refs/remotes/origin/main",
          old: "1111111aaaa",
          new: "2222222bbbb",
        },
        {
          change: "new",
          refName: "refs/remotes/origin/topic",
          old: null,
          new: "3333333cccc",
        },
      ],
    };
    vi.mocked(ipc.fetchRemote).mockResolvedValue(result);
    open();
    const origin = await screen.findByRole<HTMLInputElement>("radio", {
      name: /origin/,
    });
    expect(origin.checked).toBe(true);
    expect(screen.getByRole<HTMLInputElement>("radio", { name: /mirror/ }).disabled).toBe(true);
    expect(screen.getByText(/unencrypted protocol/)).toBeTruthy();
    expect(screen.getByText("https://example.com/me/repo.git")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Fetch" }));
    await screen.findByText("Fetched from origin: 2 refs updated.");
    expect(ipc.fetchRemote).toHaveBeenCalledWith("s1", "origin");
    expect(screen.getByText("origin/main")).toBeTruthy();
    expect(screen.getByText("1111111 → 2222222")).toBeTruthy();
    expect(screen.getByText("origin/topic")).toBeTruthy();
    await waitFor(() => expect(refresh).toHaveBeenCalled());
  });

  it("fetches the remote the user picks and reports when nothing is new", async () => {
    vi.mocked(ipc.listRemotes).mockResolvedValue(remotes);
    vi.mocked(ipc.fetchRemote).mockResolvedValue({
      remote: "backup",
      updates: [],
      tokenScope: "example.com",
    });
    open();
    fireEvent.click(await screen.findByRole("radio", { name: /backup/ }));
    fireEvent.click(screen.getByRole("button", { name: "Fetch" }));
    await screen.findByText("backup has nothing new.");
    expect(screen.getByText("Git used the token saved for example.com.")).toBeTruthy();
    expect(ipc.fetchRemote).toHaveBeenCalledWith("s1", "backup");
    expect(useMainStore.getState().fetchStatus.succeededAt).not.toBeNull();
  });

  it("stops a fetch in progress and allows another attempt", async () => {
    vi.mocked(ipc.listRemotes).mockResolvedValue(remotes);
    let reject: (error: unknown) => void = () => undefined;
    vi.mocked(ipc.fetchRemote).mockReturnValue(
      new Promise<FetchResult>((_, fail) => {
        reject = fail;
      }),
    );
    const onClose = open();
    await screen.findByRole("radio", { name: /origin/ });
    fireEvent.click(screen.getByRole("button", { name: "Fetch" }));
    await screen.findByText("Fetching from origin…");
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(ipc.cancelFetch).toHaveBeenCalled();
    reject({
      code: "CANCELLED",
      message: "The operation was cancelled.",
      retryable: false,
    });
    await screen.findByText(/The fetch was stopped/);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Fetch again" }).disabled).toBe(false);
    expect(refresh).not.toHaveBeenCalled();
    // A stopped fetch neither succeeded nor failed.
    expect(useMainStore.getState().fetchStatus).toEqual({ succeededAt: null, failedRemote: null });
  });

  it("explains failures with Git's details", async () => {
    vi.mocked(ipc.listRemotes).mockResolvedValue(remotes);
    vi.mocked(ipc.fetchRemote).mockRejectedValue({
      code: "AUTHENTICATION_REQUIRED",
      message: "The remote needs credentials that Git does not have.",
      details: "fatal: could not read Username",
      retryable: true,
    });
    open();
    await screen.findByRole("radio", { name: /origin/ });
    fireEvent.click(screen.getByRole("button", { name: "Fetch" }));
    expect((await screen.findByRole("alert")).textContent).toContain("needs credentials");
    expect(screen.getByText("fatal: could not read Username")).toBeTruthy();
    expect(useMainStore.getState().fetchStatus.failedRemote).toBe("origin");
    fireEvent.click(screen.getByRole("button", { name: "Open Accounts" }));
    expect(useMainStore.getState().settingsSection).toBe("accounts");
  });

  it("says when there is nothing to fetch from", async () => {
    vi.mocked(ipc.listRemotes).mockResolvedValue([]);
    open();
    await screen.findByText("This repository has no remotes.");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Fetch" }).disabled).toBe(true);
  });
});
