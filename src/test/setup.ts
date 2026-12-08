import "@testing-library/jest-dom/vitest";
import { vi } from "vitest";

// Tests never reach a real backend: every IPC call must be mocked explicitly.
// (Testing Library unmounts rendered trees after each test by itself.)
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.reject(new Error("IPC is not available in tests"))),
}));

// jsdom has no canvas; text measurement falls back to its estimate.
HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
