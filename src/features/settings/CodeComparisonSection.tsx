import { open } from "@tauri-apps/plugin-dialog";
import { useId, useState } from "react";

import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import type { CompareViewMode } from "../../types/generated/CompareViewMode";
import type { EditorSettings } from "../../types/generated/EditorSettings";

const LAYOUTS: CompareViewMode[] = ["left", "split", "right"];
const CODE_SIZES = [9, 10, 11, 12, 13, 14, 16, 18, 20, 24];

function systemEditorHint(platform: string | undefined): string {
  if (platform === "windows") return t.codeComparison.systemEditorHint.windows;
  if (platform === "macos") return t.codeComparison.systemEditorHint.macos;
  return t.codeComparison.systemEditorHint.linux;
}

/** Arguments as typed, one per line; blank lines are dropped. */
export function parseArguments(text: string): string[] {
  return text.split(/\r?\n/).filter((line) => line.trim().length > 0);
}

/** How source comparisons look, and which editor Edit A / Edit B use. */
export function CodeComparisonSection() {
  const settings = useMainStore((s) => s.settings);
  const platform = useMainStore((s) => s.environment?.platform);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const ids = useId();
  // Text fields are saved when they lose focus, not on every keystroke.
  const [program, setProgram] = useState<string | null>(null);
  const [argumentsText, setArgumentsText] = useState<string | null>(null);
  if (!settings) return null;
  const editor = settings.editor;
  const setEditor = (patch: Partial<EditorSettings>) => void updateSettings({ editor: { ...editor, ...patch } });
  const custom = editor.kind === "custom";

  const choose = async () => {
    const chosen = await open({
      title: t.codeComparison.chooseTitle,
      multiple: false,
      directory: false,
      filters: platform === "windows" ? [{ name: t.codeComparison.program, extensions: ["exe"] }] : undefined,
    });
    if (typeof chosen === "string") {
      setProgram(null);
      setEditor({ executable: chosen });
    }
  };

  return (
    <>
      <section className="settings-group" aria-labelledby={`${ids}-view`}>
        <h3 id={`${ids}-view`}>{t.codeComparison.viewTitle}</h3>
        <div className="settings-form">
          <label htmlFor={`${ids}-layout`}>{t.codeComparison.defaultLayout}</label>
          <select
            id={`${ids}-layout`}
            value={settings.compareView}
            onChange={(e) => void updateSettings({ compareView: e.target.value as CompareViewMode })}
          >
            {LAYOUTS.map((layout) => (
              <option key={layout} value={layout}>
                {t.diff[layout]}
              </option>
            ))}
          </select>
          <label htmlFor={`${ids}-font`}>{t.codeComparison.fontSize}</label>
          <select
            id={`${ids}-font`}
            value={String(settings.codeFontSize)}
            onChange={(e) => void updateSettings({ codeFontSize: Number(e.target.value) })}
          >
            {(CODE_SIZES.includes(settings.codeFontSize)
              ? CODE_SIZES
              : [...CODE_SIZES, settings.codeFontSize].sort((a, b) => a - b)
            ).map((size) => (
              <option key={size} value={String(size)}>
                {t.codeComparison.pixels(size)}
              </option>
            ))}
          </select>
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={settings.wordWrap}
              onChange={(e) => void updateSettings({ wordWrap: e.target.checked })}
            />
            {t.codeComparison.wordWrap}
          </label>
        </div>
      </section>

      <section className="settings-group" aria-labelledby={`${ids}-editor`}>
        <h3 id={`${ids}-editor`}>{t.codeComparison.editorTitle}</h3>
        <p className="muted">{t.codeComparison.editorIntro}</p>
        <div role="radiogroup" aria-labelledby={`${ids}-editor`} className="settings-choices">
          <label className="checkbox-row">
            <input type="radio" name={`${ids}-kind`} checked={!custom} onChange={() => setEditor({ kind: "system" })} />
            <span>
              {t.codeComparison.systemEditor} <span className="muted">{systemEditorHint(platform)}</span>
            </span>
          </label>
          <label className="checkbox-row">
            <input type="radio" name={`${ids}-kind`} checked={custom} onChange={() => setEditor({ kind: "custom" })} />
            {t.codeComparison.customEditor}
          </label>
        </div>
        {custom ? (
          <div className="settings-form">
            <label htmlFor={`${ids}-program`}>{t.codeComparison.program}</label>
            <div className="input-with-button">
              <input
                id={`${ids}-program`}
                type="text"
                spellCheck={false}
                value={program ?? editor.executable}
                aria-describedby={`${ids}-program-hint`}
                onChange={(e) => setProgram(e.target.value)}
                onBlur={() => {
                  if (program !== null) setEditor({ executable: program.trim() });
                  setProgram(null);
                }}
              />
              <button type="button" onClick={() => void choose()}>
                {t.codeComparison.choose}
              </button>
            </div>
            <p id={`${ids}-program-hint`} className="hint settings-wide">
              {t.codeComparison.programHint}
            </p>
            <label htmlFor={`${ids}-arguments`}>{t.codeComparison.arguments}</label>
            <textarea
              id={`${ids}-arguments`}
              rows={3}
              spellCheck={false}
              value={argumentsText ?? editor.arguments.join("\n")}
              aria-describedby={`${ids}-arguments-hint`}
              onChange={(e) => setArgumentsText(e.target.value)}
              onBlur={() => {
                if (argumentsText !== null) setEditor({ arguments: parseArguments(argumentsText) });
                setArgumentsText(null);
              }}
            />
            <div id={`${ids}-arguments-hint`} className="hint settings-wide">
              <p>{t.codeComparison.argumentsHint}</p>
              <p>{t.codeComparison.argumentsExample}</p>
            </div>
            <div className="form-actions">
              <button
                type="button"
                onClick={() => {
                  setArgumentsText(null);
                  setEditor({ arguments: ["{file}"] });
                }}
              >
                {t.codeComparison.reset}
              </button>
            </div>
          </div>
        ) : null}
      </section>
    </>
  );
}
