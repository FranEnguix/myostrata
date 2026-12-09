/**
 * Diagram colors for exports, resolved for a theme. They mirror the design
 * tokens in tokens.css (a test keeps them equal), because an exported file
 * cannot read CSS variables and must look the same in any viewer.
 */
export type ExportTheme = "current" | "light" | "dark";

export interface Palette {
  page: string;
  surface: string;
  textPrimary: string;
  textSecondary: string;
  border: string;
  umlLine: string;
  nodeBody: string;
  nodeHeader: string;
  added: string;
  addedFill: string;
  modified: string;
  modifiedFill: string;
  deleted: string;
  deletedFill: string;
  unchangedFill: string;
  renamed: string;
  moved: string;
  unknown: string;
  groupFill: string;
  groupStroke: string;
  groupExternalFill: string;
  groupExternalStroke: string;
  heat: string;
  heatFloor: number;
  heatCeiling: number;
}

/** The design token each palette entry copies. */
export const TOKENS: Record<keyof Palette, string> = {
  page: "--bg-page",
  surface: "--bg-surface",
  textPrimary: "--text-primary",
  textSecondary: "--text-secondary",
  border: "--border",
  umlLine: "--uml-line",
  nodeBody: "--node-body",
  nodeHeader: "--node-header",
  added: "--added-text",
  addedFill: "--added-fill",
  modified: "--modified-text",
  modifiedFill: "--modified-fill",
  deleted: "--deleted-text",
  deletedFill: "--deleted-fill",
  unchangedFill: "--unchanged-fill",
  renamed: "--renamed-text",
  moved: "--moved-text",
  unknown: "--unknown-text",
  groupFill: "--group-fill",
  groupStroke: "--group-stroke",
  groupExternalFill: "--group-external-fill",
  groupExternalStroke: "--group-external-stroke",
  heat: "--heat",
  heatFloor: "--heat-floor",
  heatCeiling: "--heat-ceiling",
};

export const PALETTES: Record<"light" | "dark", Palette> = {
  light: {
    page: "#f6f7f9",
    surface: "#ffffff",
    textPrimary: "#1f2328",
    textSecondary: "#5f6368",
    border: "#d0d7de",
    umlLine: "#57606a",
    nodeBody: "#ffffff",
    nodeHeader: "#f6f8fa",
    added: "#137333",
    addedFill: "#e6f4ea",
    modified: "#a05a00",
    modifiedFill: "#fef3dc",
    deleted: "#a52620",
    deletedFill: "#fce8e6",
    unchangedFill: "#eef1f4",
    renamed: "#6f42c1",
    moved: "#0b63c4",
    unknown: "#5f6368",
    groupFill: "#eaf1fb",
    groupStroke: "#9db8e0",
    groupExternalFill: "#fdf1e6",
    groupExternalStroke: "#e3b48a",
    heat: "#f47230",
    heatFloor: 0.22,
    heatCeiling: 0.62,
  },
  dark: {
    page: "#16181c",
    surface: "#1f2227",
    textPrimary: "#e6e8eb",
    textSecondary: "#9aa1a9",
    border: "#3a3f46",
    umlLine: "#9aa1a9",
    nodeBody: "#23272d",
    nodeHeader: "#2b3037",
    added: "#81c995",
    addedFill: "#1e3a29",
    modified: "#f2b866",
    modifiedFill: "#3d2d12",
    deleted: "#ff9b95",
    deletedFill: "#3a1f22",
    unchangedFill: "#2b3037",
    renamed: "#c8a7ff",
    moved: "#8ab4f8",
    unknown: "#9aa1a9",
    groupFill: "#1b2533",
    groupStroke: "#3d5a85",
    groupExternalFill: "#2e2419",
    groupExternalStroke: "#8a6440",
    heat: "#e76624",
    heatFloor: 0.16,
    heatCeiling: 0.62,
  },
};

export function paletteFor(theme: ExportTheme, current: "light" | "dark"): Palette {
  return PALETTES[theme === "current" ? current : theme];
}
