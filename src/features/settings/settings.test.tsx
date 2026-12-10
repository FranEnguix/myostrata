import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { useMainStore } from "../../app/store";
import { ipc } from "../../services/ipc";
import type { AccountsDto } from "../../types/generated/AccountsDto";
import type { Settings } from "../../types/generated/Settings";
import type { StorageInfoDto } from "../../types/generated/StorageInfoDto";
import { useArrangementStore } from "../architecture/arrangementStore";
import type { SignInSetup } from "../../types/generated/SignInSetup";
import type { TokenAccount } from "../../types/generated/TokenAccount";
import { SettingsDialog } from "./SettingsDialog";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(), open: vi.fn() }));
vi.mock("../../services/ipc", () => ({
  ipc: {
    detectSignIn: vi.fn(),
    signInWithBrowser: vi.fn(),
    cancelSignIn: vi.fn(),
    signOutOfCredentialManager: vi.fn(),
    getAccounts: vi.fn(),
    saveToken: vi.fn(),
    removeToken: vi.fn(),
    getStorageInfo: vi.fn(),
    clearDiskCache: vi.fn(),
    getArrangement: vi.fn(),
    saveArrangement: vi.fn(),
    listWorktrees: vi.fn(),
    setWorktreeFolder: vi.fn(),
    getWorktreeUsage: vi.fn(),
    getLegalText: vi.fn(),
    openOfficialLink: vi.fn(),
    checkForUpdates: vi.fn(),
    getDiagnosticReport: vi.fn(),
  },
  recentErrors: () => [{ command: "fetch_remote", code: "GIT_TIMEOUT", secondsAgo: 5 }],
  toAppError: (error: unknown) => error,
}));

const withGcm: SignInSetup = {
  gcm: { version: "3.1.0", browserSignIn: true, configured: true, accounts: [] },
  helpers: ["manager", "store"],
  githubCli: false,
};

const saved: TokenAccount = {
  id: "t1",
  host: "github.com",
  repository: "octo/repo",
  username: "x-access-token",
  storage: "secure",
  status: "rejected",
  savedAtMs: 0,
  usedAtMs: Date.UTC(2026, 0, 2),
};

const noTokens: AccountsDto = { tokens: [], secureStorageProblem: null };

function open() {
  render(<SettingsDialog section="accounts" />);
}

beforeEach(() => {
  for (const fn of Object.values(ipc)) vi.mocked(fn).mockReset();
  vi.mocked(ask).mockReset();
  vi.mocked(ipc.detectSignIn).mockResolvedValue(withGcm);
  vi.mocked(ipc.getAccounts).mockResolvedValue(noTokens);
  vi.mocked(ipc.cancelSignIn).mockResolvedValue(null);
  useMainStore.setState({ settingsSection: "accounts" });
});

describe("Settings → Accounts", () => {
  it("signs in with the browser through Git Credential Manager and can stop waiting", async () => {
    let finish: (accounts: string[]) => void = () => undefined;
    vi.mocked(ipc.signInWithBrowser).mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    open();
    expect(await screen.findByText("Git Credential Manager 3.1.0")).toBeTruthy();
    expect(screen.getByText(/Git uses it to sign in to GitHub.com/)).toBeTruthy();
    expect(screen.getByText(/“store”/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Sign in with GitHub in the browser" }));
    expect(ipc.signInWithBrowser).toHaveBeenCalledWith(null);
    await screen.findByText(/Finish signing in in your browser/);
    fireEvent.click(screen.getByRole("button", { name: "Stop waiting" }));
    expect(ipc.cancelSignIn).toHaveBeenCalled();

    finish(["octocat"]);
    const row = (await screen.findByText(/octocat/)).closest("li");
    expect(row).toBeTruthy();
    expect(within(row as HTMLElement).getByText(/Browser sign-in/)).toBeTruthy();
  });

  it("signs out of Git Credential Manager only after confirmation", async () => {
    vi.mocked(ipc.detectSignIn).mockResolvedValue({
      ...withGcm,
      gcm: { ...withGcm.gcm!, accounts: ["octocat"] },
    });
    vi.mocked(ipc.signOutOfCredentialManager).mockResolvedValue([]);
    open();
    const signOut = await screen.findByRole("button", { name: "Sign out…" });
    vi.mocked(ask).mockResolvedValueOnce(false);
    fireEvent.click(signOut);
    await waitFor(() => expect(ask).toHaveBeenCalledTimes(1));
    expect(ipc.signOutOfCredentialManager).not.toHaveBeenCalled();

    vi.mocked(ask).mockResolvedValueOnce(true);
    fireEvent.click(signOut);
    await waitFor(() => expect(ipc.signOutOfCredentialManager).toHaveBeenCalledWith("octocat"));
    await waitFor(() => expect(screen.queryByText(/octocat/)).toBeNull());
  });

  it("explains the alternatives when no browser sign-in is available", async () => {
    vi.mocked(ipc.detectSignIn).mockResolvedValue({ gcm: null, helpers: [], githubCli: false });
    open();
    expect(await screen.findByText(/Browser sign-in needs Git Credential Manager/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Sign in with GitHub in the browser" })).toBeNull();
  });

  it("lists saved tokens without verifying the account and shows when one was rejected", async () => {
    vi.mocked(ipc.getAccounts).mockResolvedValue({ tokens: [saved], secureStorageProblem: null });
    vi.mocked(ipc.removeToken).mockResolvedValue(null);
    open();
    const row = (await screen.findByText(/octo\/repo/)).closest("li") as HTMLElement;
    expect(within(row).getByText(/Not verified · Personal access token/)).toBeTruthy();
    expect(within(row).getByText(/Rejected .*Replace it to fetch again/)).toBeTruthy();

    vi.mocked(ask).mockResolvedValueOnce(true);
    vi.mocked(ipc.getAccounts).mockResolvedValue(noTokens);
    fireEvent.click(within(row).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(ipc.removeToken).toHaveBeenCalledWith("t1"));
    await screen.findByText("No tokens are saved in Myostrata.");
  });

  it("saves a token and forgets it once saved", async () => {
    vi.mocked(ipc.saveToken).mockResolvedValue(saved);
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Add token…" }));
    const token = screen.getByLabelText<HTMLInputElement>("Token");
    expect(token.type).toBe("password");
    expect(screen.getByLabelText<HTMLInputElement>("Host").value).toBe("github.com");
    fireEvent.change(screen.getByLabelText("Repository"), { target: { value: "octo/repo" } });
    fireEvent.change(token, { target: { value: "github_pat_X" } });
    fireEvent.click(screen.getByRole("button", { name: "Save token" }));
    await waitFor(() =>
      expect(ipc.saveToken).toHaveBeenCalledWith({
        host: "github.com",
        repository: "octo/repo",
        username: "",
        token: "github_pat_X",
        sessionOnly: false,
      }),
    );
    await waitFor(() => expect(screen.queryByLabelText("Token")).toBeNull());
    expect(ipc.getAccounts).toHaveBeenCalledTimes(2);
  });

  it("offers to keep the token for the session when secure storage fails", async () => {
    vi.mocked(ipc.saveToken)
      .mockRejectedValueOnce({
        code: "SECURE_STORAGE_UNAVAILABLE",
        message: "The token could not be saved in the system's secure storage.",
        retryable: false,
      })
      .mockResolvedValueOnce({ ...saved, storage: "session" });
    open();
    fireEvent.click(await screen.findByRole("button", { name: "Add token…" }));
    fireEvent.change(screen.getByLabelText("Token"), { target: { value: "github_pat_X" } });
    fireEvent.click(screen.getByRole("button", { name: "Save token" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keep it for this session only" }));
    await waitFor(() => expect(ipc.saveToken).toHaveBeenLastCalledWith(expect.objectContaining({ sessionOnly: true })));
    await waitFor(() => expect(screen.queryByLabelText("Token")).toBeNull());
  });

  it("keeps tokens for the session only when there is no secure storage", async () => {
    vi.mocked(ipc.getAccounts).mockResolvedValue({ tokens: [], secureStorageProblem: "no keychain" });
    open();
    await screen.findByText(/secure storage is not available/);
    fireEvent.click(screen.getByRole("button", { name: "Add token…" }));
    const sessionOnly = screen.getByRole<HTMLInputElement>("checkbox", { name: "Keep for this session only" });
    expect(sessionOnly.checked).toBe(true);
    expect(sessionOnly.disabled).toBe(true);
  });

  it("closes from its footer", async () => {
    open();
    await screen.findByText("Git Credential Manager 3.1.0");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(useMainStore.getState().settingsSection).toBeNull();
  });
});

describe("Settings → Code comparison", () => {
  const initial = {
    compareView: "split",
    wordWrap: true,
    codeFontSize: 12,
    editor: { kind: "system", executable: "", arguments: ["{file}"] },
  } as unknown as Settings;
  const updateSettings = vi.fn((patch: Partial<Settings>) => {
    const current = useMainStore.getState().settings;
    useMainStore.setState({ settings: { ...current, ...patch } as Settings });
    return Promise.resolve();
  });
  const editor = () => useMainStore.getState().settings?.editor;

  beforeEach(() => {
    updateSettings.mockClear();
    vi.mocked(openDialog).mockReset();
    useMainStore.setState({
      settings: initial,
      environment: { platform: "windows" } as never,
      updateSettings,
      settingsSection: "codeComparison",
    });
  });

  it("uses the system editor until another program is chosen by its full path", async () => {
    render(<SettingsDialog section="codeComparison" />);
    expect(screen.getByRole("button", { name: "Code comparison", current: "page" })).toBeInTheDocument();
    expect(screen.getByText("Notepad.")).toBeInTheDocument();
    expect(screen.queryByLabelText("Program")).toBeNull();

    fireEvent.click(screen.getByRole("radio", { name: "Another program" }));
    expect(editor()?.kind).toBe("custom");

    const program = screen.getByLabelText("Program");
    fireEvent.change(program, { target: { value: "  C:/Tools/Code.exe " } });
    expect(updateSettings).toHaveBeenCalledTimes(1);
    fireEvent.blur(program);
    expect(editor()?.executable).toBe("C:/Tools/Code.exe");

    vi.mocked(openDialog).mockResolvedValue("C:/Apps/editor.exe");
    fireEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await waitFor(() => expect(editor()?.executable).toBe("C:/Apps/editor.exe"));
    expect(vi.mocked(openDialog).mock.calls[0]?.[0]).toMatchObject({ filters: [{ extensions: ["exe"] }] });

    const args = screen.getByLabelText("Arguments");
    fireEvent.change(args, { target: { value: ["--goto", "", "{file}:{line}", ""].join("\n") } });
    fireEvent.blur(args);
    expect(editor()?.arguments).toEqual(["--goto", "{file}:{line}"]);
    fireEvent.click(screen.getByRole("button", { name: "Use {file} only" }));
    expect(editor()?.arguments).toEqual(["{file}"]);
  });

  it("sets how new comparison windows start", () => {
    render(<SettingsDialog section="codeComparison" />);
    fireEvent.change(screen.getByLabelText("New comparison windows start in"), { target: { value: "right" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Wrap long lines" }));
    expect(useMainStore.getState().settings).toMatchObject({ compareView: "right", wordWrap: false });
  });
});

describe("Settings → other sections", () => {
  const MiB = 1024 * 1024;
  const storage: StorageInfoDto = {
    settingsFile: "/config/settings.json",
    worktreesDir: "/data/worktrees",
    cacheDir: "/data/cache/models",
    cacheUsedBytes: 1.5 * MiB,
    limits: {
      diffFileBytes: 10 * MiB,
      hashFileBytes: 256 * MiB,
      parseFileBytes: 5 * MiB,
      contentMemoryBytes: 256 * MiB,
      analysisMemoryBytes: 384 * MiB,
    },
  };
  const initial = {
    theme: "system",
    uiScale: 1,
    highlightFrozenFrames: true,
    automaticUpdates: true,
    showExternalPlaceholders: true,
    reduceDimming: false,
    heatMapEnabled: false,
    heatMetric: "changedLines",
    diskCacheEnabled: true,
    diskCacheMib: 512,
    visibleBudget: 1000,
    recentRepositories: ["/a", "/b"],
    updateChecks: false,
    panels: { leftWidth: 500, rightWidth: 600, leftCollapsed: true, rightCollapsed: false },
  } as unknown as Settings;
  const updateSettings = vi.fn((patch: Partial<Settings>) => {
    const current = useMainStore.getState().settings;
    useMainStore.setState({ settings: { ...current, ...patch } as Settings });
    return Promise.resolve();
  });
  const forgetRecent = vi.fn(() => {
    const current = useMainStore.getState().settings;
    useMainStore.setState({ settings: { ...current, recentRepositories: [] } as unknown as Settings });
    return Promise.resolve();
  });
  const settings = () => useMainStore.getState().settings;

  beforeEach(() => {
    updateSettings.mockClear();
    forgetRecent.mockClear();
    vi.mocked(ipc.getStorageInfo).mockResolvedValue(storage);
    vi.mocked(ipc.clearDiskCache).mockResolvedValue(null);
    useMainStore.setState({
      settings: initial,
      session: null,
      environment: { git: { versionText: "2.47.1" } } as never,
      updateSettings,
      forgetRecent,
    });
  });

  it("changes the theme, size and frozen-frame highlight, and resets panels", () => {
    render(<SettingsDialog section="appearance" />);
    fireEvent.change(screen.getByLabelText("Theme"), { target: { value: "dark" } });
    fireEvent.change(screen.getByLabelText("Text and controls size"), { target: { value: "1.25" } });
    fireEvent.click(screen.getByRole("checkbox", { name: /Highlight the frame/ }));
    fireEvent.click(screen.getByRole("button", { name: "Reset panel sizes" }));
    expect(settings()).toMatchObject({
      theme: "dark",
      uiScale: 1.25,
      highlightFrozenFrames: false,
      panels: { leftWidth: 300, rightWidth: 380, leftCollapsed: false, rightCollapsed: false },
    });
  });

  it("turns automatic updates off and says fetching is manual", () => {
    render(<SettingsDialog section="git" />);
    expect(screen.getByText("Git 2.47.1")).toBeInTheDocument();
    expect(screen.getByText(/never fetches on its own/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: /Update automatically/ }));
    expect(settings()?.automaticUpdates).toBe(false);
  });

  it("sets diagram defaults and resets the open repository's layout", async () => {
    const { unmount } = render(<SettingsDialog section="architecture" />);
    expect(screen.getByText("Open a repository to reset its layout.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: /external dependencies/ }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Show the change heat map" }));
    fireEvent.change(screen.getByLabelText("Heat map measures"), { target: { value: "changedRelations" } });
    expect(settings()).toMatchObject({
      showExternalPlaceholders: false,
      heatMapEnabled: true,
      heatMetric: "changedRelations",
    });
    unmount();

    vi.mocked(ipc.getArrangement).mockResolvedValue({ "app::User": { x: 1, y: 2 } } as never);
    vi.mocked(ipc.saveArrangement).mockResolvedValue(null);
    useMainStore.setState({ session: { id: "s1" } as never });
    render(<SettingsDialog section="architecture" />);
    fireEvent.click(screen.getByRole("button", { name: "Reset this repository's layout" }));
    expect(await screen.findByRole("status")).toHaveTextContent("The layout was reset.");
    expect(useArrangementStore.getState().positions).toEqual({});
    await waitFor(() => expect(ipc.saveArrangement).toHaveBeenCalledWith("s1", {}));
  });

  it("shows the disk cache, its size and limits, and clears it", async () => {
    render(<SettingsDialog section="performance" />);
    expect(await screen.findByText("In use: 1.5 MiB")).toBeInTheDocument();
    expect(screen.getByText("Files larger than 10 MiB are not compared line by line.")).toBeInTheDocument();
    expect(screen.getByText(/256 MiB of file contents and 384 MiB of analysis results/)).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Disk cache size"), { target: { value: "1024" } });
    expect(settings()?.diskCacheMib).toBe(1024);
    fireEvent.change(screen.getByLabelText("Most components drawn at once"), { target: { value: "2000" } });
    expect(settings()?.visibleBudget).toBe(2000);
    fireEvent.click(screen.getByRole("button", { name: "Clear the disk cache" }));
    expect(await screen.findByText("The disk cache was cleared.")).toBeInTheDocument();
    // The reload runs in an effect after the message renders.
    await waitFor(() => expect(ipc.getStorageInfo).toHaveBeenCalledTimes(2));
    fireEvent.click(screen.getByRole("checkbox", { name: /Keep analysis results on disk/ }));
    expect(screen.getByLabelText("Disk cache size")).toBeDisabled();
  });

  it("shows where worktrees live and changes the folder only as the backend accepts it", async () => {
    vi.mocked(ipc.getWorktreeUsage).mockResolvedValue({ count: 3, kept: 1, bytes: 1.5 * 1024 * MiB, partial: false });
    render(<SettingsDialog section="worktrees" />);
    expect(await screen.findByText("/data/worktrees")).toBeInTheDocument();
    expect(await screen.findByText("3 temporary worktrees, 1 kept, using 1.5 GiB.")).toBeInTheDocument();
    expect(screen.getByText(/Unchanged temporary worktrees are removed when you quit/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Use the default folder" })).toBeNull();

    vi.mocked(openDialog).mockResolvedValueOnce("/inside/repo");
    vi.mocked(ipc.setWorktreeFolder).mockRejectedValueOnce({
      code: "ACTION_BLOCKED",
      message: "The folder chosen for temporary worktrees is inside a Git repository or worktree.",
      retryable: false,
    });
    fireEvent.click(screen.getByRole("button", { name: "Choose folder…" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/inside a Git repository/);
    expect(settings()?.worktreeFolder).toBeUndefined();

    vi.mocked(openDialog).mockResolvedValueOnce("/work/trees");
    vi.mocked(ipc.setWorktreeFolder).mockResolvedValueOnce({ ...initial, worktreeFolder: "/work/trees" });
    vi.mocked(ipc.getStorageInfo).mockResolvedValue({ ...storage, worktreesDir: "/work/trees" });
    fireEvent.click(screen.getByRole("button", { name: "Choose folder…" }));
    expect(await screen.findByText("/work/trees")).toBeInTheDocument();
    expect(ipc.setWorktreeFolder).toHaveBeenLastCalledWith("/work/trees");
    expect(vi.mocked(openDialog).mock.calls.at(-1)?.[0]).toMatchObject({ directory: true });
    expect(screen.getByRole("status")).toHaveTextContent("New temporary worktrees will be created in this folder.");

    vi.mocked(ipc.setWorktreeFolder).mockResolvedValueOnce({ ...initial, worktreeFolder: null });
    fireEvent.click(screen.getByRole("button", { name: "Use the default folder" }));
    await waitFor(() => expect(ipc.setWorktreeFolder).toHaveBeenLastCalledWith(null));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Use the default folder" })).toBeNull());
  });

  it("states that nothing is sent anywhere and clears recent repositories", async () => {
    render(<SettingsDialog section="privacy" />);
    expect(screen.getByText(/no telemetry/)).toBeInTheDocument();
    expect(screen.getByText(/No repository or remote is trusted permanently/)).toBeInTheDocument();
    expect(screen.getByText(/are never run/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open Accounts" }));
    expect(useMainStore.getState().settingsSection).toBe("accounts");
    expect(await screen.findByText("/config/settings.json")).toBeInTheDocument();
    expect(screen.getByText("2 repositories are listed.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clear the list" }));
    expect(await screen.findByText("The list of recent repositories was cleared.")).toBeInTheDocument();
    expect(forgetRecent).toHaveBeenCalledWith(null);
    expect(screen.getByRole("button", { name: "Clear the list" })).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox", { name: /Check for a new release/ }));
    expect(settings()?.updateChecks).toBe(true);
  });

  it("previews the diagnostic report before copying it, and sends nothing", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const report = ["Myostrata diagnostic report", "Version: 0.1.0"].join("\n");
    vi.mocked(ipc.getDiagnosticReport).mockResolvedValue({ text: report });
    vi.mocked(ipc.openOfficialLink).mockResolvedValue(null);
    render(<SettingsDialog section="privacy" />);
    fireEvent.click(screen.getByRole("button", { name: "Preview diagnostic report…" }));
    const dialog = await screen.findByRole("dialog", { name: "Diagnostic report" });
    const errors = [{ command: "fetch_remote", code: "GIT_TIMEOUT", secondsAgo: 5 }];
    expect(ipc.getDiagnosticReport).toHaveBeenCalledWith(errors);
    expect(within(dialog).getByText(/best effort: read the report before you share it/)).toBeInTheDocument();
    expect(await within(dialog).findByText(/Version: 0.1.0/)).toBeInTheDocument();
    expect(writeText).not.toHaveBeenCalled();
    expect(ipc.openOfficialLink).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "Copy report" }));
    expect(await within(dialog).findByText("Copied.")).toBeInTheDocument();
    expect(writeText).toHaveBeenCalledWith(report);
    fireEvent.click(within(dialog).getByRole("button", { name: "Open GitHub Issues" }));
    expect(ipc.openOfficialLink).toHaveBeenCalledWith("issues");
  });

  it("shows who makes Myostrata, its licenses and official links, and checks for updates on request", async () => {
    useMainStore.setState({ environment: { appVersion: "0.1.0" } as never });
    vi.mocked(ipc.getLegalText).mockResolvedValue(["# Third-party notices", "", "react 19.3.1 MIT"].join("\n"));
    vi.mocked(ipc.openOfficialLink).mockResolvedValue(null);
    vi.mocked(ipc.checkForUpdates)
      .mockResolvedValueOnce({ current: "0.1.0", latest: null, newer: false })
      .mockResolvedValueOnce({ current: "0.1.0", latest: "0.2.0", newer: true });
    render(<SettingsDialog section="about" />);
    expect(screen.getByText("Version 0.1.0")).toBeInTheDocument();
    expect(screen.getByText(/Apache License 2.0/)).toBeInTheDocument();
    expect(ipc.checkForUpdates).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Third-party notices" }));
    const dialog = await screen.findByRole("dialog", { name: "Third-party notices" });
    expect(await within(dialog).findByText(/react 19.3.1 MIT/)).toBeInTheDocument();
    expect(ipc.getLegalText).toHaveBeenCalledWith("thirdParty");
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));

    fireEvent.click(screen.getByRole("button", { name: "Report an issue" }));
    expect(ipc.openOfficialLink).toHaveBeenCalledWith("issues");

    fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText("No release has been published yet.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    expect(await screen.findByText(/Myostrata 0.2.0 is available/)).toBeInTheDocument();
  });
});
