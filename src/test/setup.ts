import "@testing-library/jest-dom/vitest";
import { vi } from "vitest";

// Tests never reach a real backend: every IPC call must be mocked explicitly.
// (Testing Library unmounts rendered trees after each test by itself.)
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.reject(new Error("IPC is not available in tests"))),
}));
