import { invoke } from "@tauri-apps/api/core";
import { describe, expect, it, vi } from "vitest";

import { ipc, recentErrors } from "./ipc";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const fail = (code: string) => ({ code, message: "C:/secret/repository failed", retryable: false });

describe("recentErrors", () => {
  it("remembers the last failures by command and code only, and skips expected outcomes", async () => {
    const start = Date.now();
    vi.mocked(invoke).mockRejectedValueOnce(fail("CANCELLED"));
    await expect(ipc.listWorktrees()).rejects.toMatchObject({ code: "CANCELLED" });
    vi.mocked(invoke).mockRejectedValueOnce(fail("STALE_GENERATION"));
    await expect(ipc.listWorktrees()).rejects.toMatchObject({ code: "STALE_GENERATION" });
    expect(recentErrors()).toEqual([]);

    vi.mocked(invoke).mockRejectedValueOnce(fail("GIT_TIMEOUT"));
    await expect(ipc.fetchRemote("s1", "origin")).rejects.toMatchObject({ code: "GIT_TIMEOUT" });
    expect(recentErrors(start + 3000)).toEqual([{ command: "fetch_remote", code: "GIT_TIMEOUT", secondsAgo: 3 }]);
    expect(JSON.stringify(recentErrors())).not.toContain("secret");

    for (let i = 0; i < 25; i += 1) {
      vi.mocked(invoke).mockRejectedValueOnce(fail("IO"));
      await expect(ipc.listWorktrees()).rejects.toMatchObject({ code: "IO" });
    }
    const errors = recentErrors();
    expect(errors).toHaveLength(20);
    expect(errors.every((error) => error.command === "list_worktrees")).toBe(true);
  });
});
