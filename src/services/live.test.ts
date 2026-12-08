import { describe, expect, it } from "vitest";

import type { ChangeSet } from "../types/generated/ChangeSet";
import { endpointAffected, selectionAffected } from "./live";

const none: ChangeSet = { worktree: false, index: false, refs: false, rescan: false };

describe("endpointAffected", () => {
  it("ties each endpoint to the changes that can move it", () => {
    const worktree = { ...none, worktree: true };
    const index = { ...none, index: true };
    const refs = { ...none, refs: true };
    expect(endpointAffected({ kind: "workingTree" }, worktree)).toBe(true);
    expect(endpointAffected({ kind: "workingTree" }, index)).toBe(true);
    expect(endpointAffected({ kind: "workingTree" }, refs)).toBe(false);
    expect(endpointAffected({ kind: "index" }, worktree)).toBe(false);
    expect(endpointAffected({ kind: "index" }, index)).toBe(true);
    expect(endpointAffected({ kind: "head" }, refs)).toBe(true);
    expect(endpointAffected({ kind: "localBranch", refName: "refs/heads/main" }, worktree)).toBe(false);
    expect(endpointAffected({ kind: "tag", refName: "refs/tags/v1" }, refs)).toBe(true);
    expect(endpointAffected({ kind: "commit", id: "a".repeat(40) }, { ...none, rescan: true, refs: true })).toBe(
      false,
    );
  });

  it("treats lost events as a change of every live endpoint", () => {
    expect(endpointAffected({ kind: "index" }, { ...none, rescan: true })).toBe(true);
  });
});

describe("selectionAffected", () => {
  it("is affected when either side is", () => {
    const selection = { a: { kind: "head" as const }, b: { kind: "workingTree" as const } };
    expect(selectionAffected(selection, { ...none, worktree: true })).toBe(true);
    expect(selectionAffected(selection, { ...none, refs: true })).toBe(true);
    expect(selectionAffected({ a: { kind: "index" }, b: { kind: "index" } }, { ...none, refs: true })).toBe(false);
  });
});
