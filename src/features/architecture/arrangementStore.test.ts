import { beforeEach, describe, expect, it, vi } from "vitest";

import { ipc } from "../../services/ipc";
import { useArrangementStore } from "./arrangementStore";

vi.mock("../../services/ipc", () => ({
  ipc: { getArrangement: vi.fn(), saveArrangement: vi.fn() },
  toAppError: (error: unknown) => error,
}));

const getArrangement = vi.mocked(ipc.getArrangement);
const saveArrangement = vi.mocked(ipc.saveArrangement);

const at = (dx: number) => ({ frame: null, dx, dy: 30 });

beforeEach(() => {
  getArrangement.mockReset();
  saveArrangement.mockReset();
  saveArrangement.mockResolvedValue(null);
  useArrangementStore.setState({ sessionId: null, positions: {}, moving: false, undo: null, error: null });
});

describe("useArrangementStore", () => {
  it("loads a session's positions once and clears them when it closes", async () => {
    getArrangement.mockResolvedValue({ a: at(1) });
    await useArrangementStore.getState().open("s1");
    await useArrangementStore.getState().open("s1");
    expect(getArrangement).toHaveBeenCalledTimes(1);
    expect(useArrangementStore.getState().positions).toEqual({ a: at(1) });
    await useArrangementStore.getState().open(null);
    expect(useArrangementStore.getState().positions).toEqual({});
  });

  it("ignores positions that arrive after another repository opened", async () => {
    let finish: (value: Record<string, ReturnType<typeof at>>) => void = () => {};
    getArrangement.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    getArrangement.mockResolvedValueOnce({ b: at(2) });
    const first = useArrangementStore.getState().open("s1");
    await useArrangementStore.getState().open("s2");
    finish({ a: at(1) });
    await first;
    expect(useArrangementStore.getState()).toMatchObject({ sessionId: "s2", positions: { b: at(2) } });
  });

  it("saves one change at a time, then only the latest positions", async () => {
    getArrangement.mockResolvedValue({});
    await useArrangementStore.getState().open("s1");
    let release: (value: null) => void = () => {};
    saveArrangement.mockImplementationOnce(() => new Promise((resolve) => (release = resolve)));
    const { place } = useArrangementStore.getState();
    place("a", at(1));
    place("a", at(2));
    place("a", at(3));
    expect(saveArrangement).toHaveBeenCalledTimes(1);
    release(null);
    await vi.waitFor(() => expect(saveArrangement).toHaveBeenCalledTimes(2));
    expect(saveArrangement).toHaveBeenLastCalledWith("s1", { a: at(3) });
    expect(useArrangementStore.getState().positions).toEqual({ a: at(3) });
  });

  it("reports a failed save", async () => {
    getArrangement.mockResolvedValue({});
    await useArrangementStore.getState().open("s1");
    saveArrangement.mockRejectedValueOnce({ code: "IO", message: "Saving a file failed." });
    useArrangementStore.getState().place("a", at(1));
    await vi.waitFor(() =>
      expect(useArrangementStore.getState().error).toBe("Positions could not be saved: Saving a file failed."),
    );
  });
});
