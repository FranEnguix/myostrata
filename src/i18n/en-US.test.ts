import { describe, expect, it } from "vitest";

import { t } from "./en-US";

describe("sizes", () => {
  it("uses binary units and drops a needless decimal", () => {
    const MiB = 1024 * 1024;
    expect(t.common.size(512)).toBe("512 bytes");
    expect(t.common.size(1536)).toBe("1.5 KiB");
    expect(t.common.size(10 * MiB)).toBe("10 MiB");
    expect(t.common.size(384 * MiB)).toBe("384 MiB");
    expect(t.common.size(1.5 * 1024 * MiB)).toBe("1.5 GiB");
  });
});
