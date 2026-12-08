import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";

import "./styles/tokens.css";
import "./styles/app.css";
import { App } from "./app/App";
import { CompareApp } from "./compare/CompareApp";

const container = document.getElementById("root");
if (container) {
  // One bundle serves every window; the window label selects the UI.
  const label = getCurrentWindow().label;
  createRoot(container).render(
    <StrictMode>{label.startsWith("compare-") ? <CompareApp label={label} /> : <App />}</StrictMode>,
  );
}
