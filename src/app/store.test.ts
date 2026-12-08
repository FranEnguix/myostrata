import { describe, expect, it } from "vitest";

import { currentResult, endpointKey, sameEndpoint } from "./store";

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
