/**
 * Positions the user gave diagram components, per repository. Changes show
 * at once and are saved in the background: one save at a time, and only the
 * latest positions once a save finishes, so a burst of moves (e.g. arrow
 * keys held down) writes little.
 */
import { create } from "zustand";

import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { SavedPosition } from "../../types/generated/SavedPosition";
import type { Positions } from "./arrange";

interface ArrangementState {
  sessionId: string | null;
  positions: Positions;
  /** Moving components with the pointer or keyboard instead of panning. */
  moving: boolean;
  /** The positions before the last reset, until undone or dismissed. */
  undo: { positions: Positions; count: number } | null;
  /** Why the last load or save failed. */
  error: string | null;

  /** Loads the session's positions; none closes them. */
  open: (sessionId: string | null) => Promise<void>;
  place: (id: string, position: SavedPosition) => void;
  /** Lets the automatic layout place these components again. */
  forget: (ids: readonly string[]) => void;
  /** Forgets every position saved for the repository; can be undone. */
  resetAll: () => void;
  undoReset: () => void;
  dismissUndo: () => void;
  dismissError: () => void;
  setMoving: (moving: boolean) => void;
}

let generation = 0;
let saving = false;
let queued: { sessionId: string; positions: Positions } | null = null;

export const useArrangementStore = create<ArrangementState>((set, get) => {
  async function persist() {
    if (saving) return;
    saving = true;
    while (queued) {
      const job = queued;
      queued = null;
      try {
        await ipc.saveArrangement(job.sessionId, job.positions);
      } catch (error) {
        if (get().sessionId === job.sessionId) set({ error: t.architecture.arrange.saveFailed(toAppError(error).message) });
      }
    }
    saving = false;
  }

  function save(positions: Positions) {
    const { sessionId } = get();
    set({ positions });
    if (sessionId === null) return;
    queued = { sessionId, positions };
    void persist();
  }

  return {
    sessionId: null,
    positions: {},
    moving: false,
    undo: null,
    error: null,

    async open(sessionId) {
      if (sessionId === get().sessionId) return;
      const current = ++generation;
      set({ sessionId, positions: {}, undo: null, error: null, moving: false });
      if (sessionId === null) return;
      try {
        const positions = await ipc.getArrangement(sessionId);
        if (current === generation) set({ positions });
      } catch (error) {
        if (current === generation) set({ error: t.architecture.arrange.loadFailed(toAppError(error).message) });
      }
    },

    place(id, position) {
      save({ ...get().positions, [id]: position });
    },

    forget(ids) {
      const next = { ...get().positions };
      let changed = false;
      for (const id of ids) {
        if (next[id]) {
          delete next[id];
          changed = true;
        }
      }
      if (changed) save(next);
    },

    resetAll() {
      const { positions } = get();
      const count = Object.keys(positions).length;
      if (count === 0) return;
      save({});
      set({ undo: { positions, count } });
    },

    undoReset() {
      const { undo } = get();
      if (!undo) return;
      set({ undo: null });
      save({ ...undo.positions, ...get().positions });
    },

    dismissUndo() {
      set({ undo: null });
    },

    dismissError() {
      set({ error: null });
    },

    setMoving(moving) {
      set({ moving });
    },
  };
});
