import { listen } from "@tauri-apps/api/event";
import { useEffect, useId, useMemo, useRef, useState } from "react";

import { effectiveTheme } from "../../app/theme";
import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { events, ipc, toAppError } from "../../services/ipc";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ExportFormat } from "../../types/generated/ExportFormat";
import type { ExportOptions } from "../../types/generated/ExportOptions";
import type { ExportPlan } from "../../types/generated/ExportPlan";
import type { ExportProgress } from "../../types/generated/ExportProgress";
import type { HeatMetric } from "../../types/generated/HeatMetric";
import type { Orientation } from "../../types/generated/Orientation";
import type { Pagination } from "../../types/generated/Pagination";
import type { Paper } from "../../types/generated/Paper";
import type { Heat } from "../architecture/heat";
import { LayoutRunner, LayoutSuperseded, type DiagramLayout, type Rect } from "../architecture/layout";
import type { TextMeasure } from "../architecture/measure";
import { drawExport } from "./draw";
import { paletteFor, type ExportTheme } from "./palette";
import {
  COMPLETE_LIMIT,
  completeLayout,
  metadataLines,
  scopeLines,
  warningLines,
  type CompleteLayout,
  type ExportScope,
  type Revisions,
  type ViewState,
} from "./source";

/** The diagram as displayed when the dialog opened: the generation an export shows. */
export interface ExportSource {
  diagram: ArchitectureDiagram;
  /** The layout on screen, with the user's arrangement. */
  layout: DiagramLayout;
  /** The part of the layout in view, in its coordinates. */
  visible: Rect | null;
  heat: Heat | null;
  heatMetric: HeatMetric | null;
  reduceDimming: boolean;
  view: ViewState;
  revisions: Revisions | null;
  /** A newer diagram is being prepared, or updates are paused. */
  stale: boolean;
  measure: TextMeasure;
}

const SCOPES: ExportScope[] = ["current", "visible", "complete"];
const FORMATS: ExportFormat[] = ["svg", "png", "pdf"];
const THEMES: ExportTheme[] = ["current", "light", "dark"];
const SCALES = [1, 2, 4];
const PAGINATIONS: Pagination[] = ["fit", "tiled"];
const PAPERS: Paper[] = ["a4", "letter"];
const ORIENTATIONS: Orientation[] = ["auto", "portrait", "landscape"];
/** Changes are batched before the backend plans and previews them again. */
const SETTLE_MS = 200;
const SUGGESTED_NAME = "architecture";

type Complete = { status: "idle" } | { status: "error"; message: string } | CompleteLayout;

type Busy = null | { done: number; total: number };

interface Planned {
  svg: string;
  options: ExportOptions;
  plan: ExportPlan | null;
  error: string | null;
}

export function ExportDialog({ source, onClose }: { source: ExportSource; onClose: () => void }) {
  const ids = useId();
  const [scope, setScope] = useState<ExportScope>("current");
  const [format, setFormat] = useState<ExportFormat>("svg");
  const [theme, setTheme] = useState<ExportTheme>("current");
  const [legend, setLegend] = useState(true);
  const [metadata, setMetadata] = useState(false);
  const [transparent, setTransparent] = useState(false);
  const [pngScale, setPngScale] = useState(2);
  const [pagination, setPagination] = useState<Pagination>("fit");
  const [paper, setPaper] = useState<Paper>("a4");
  const [orientation, setOrientation] = useState<Orientation>("auto");
  const [now] = useState(() => new Date());
  const [complete, setComplete] = useState<Complete>({ status: "idle" });
  const runner = useRef<LayoutRunner | null>(null);

  // The complete architecture is laid out once, on first request, apart from the view.
  useEffect(() => {
    if (scope !== "complete" || runner.current) return;
    const own = new LayoutRunner();
    runner.current = own;
    completeLayout(source.diagram, source.measure, own, source.heatMetric).then(
      (result) => setComplete(result),
      (failure: unknown) => {
        if (failure instanceof LayoutSuperseded) return;
        setComplete({ status: "error", message: failure instanceof Error ? failure.message : String(failure) });
      },
    );
  }, [scope, source]);
  useEffect(() => () => runner.current?.stop(), []);

  const options: ExportOptions = useMemo(
    () => ({ format, pngScale, pagination, paper, orientation }),
    [format, pngScale, pagination, paper, orientation],
  );
  const background = format === "pdf" ? false : transparent;

  const drawn = useMemo(() => {
    const layout = scope === "complete" ? (complete.status === "ready" ? complete.layout : null) : source.layout;
    if (!layout || layout.nodes.length === 0) return null;
    const heat = scope === "complete" ? (complete.status === "ready" ? complete.heat : null) : source.heat;
    return drawExport({
      layout,
      area: scope === "visible" ? source.visible : null,
      palette: paletteFor(theme, effectiveTheme()),
      measure: source.measure,
      heat,
      reduceDimming: source.reduceDimming,
      legend,
      scope: scopeLines(scope, source.diagram, source.view, layout),
      metadata: metadata && source.revisions ? metadataLines(source.revisions, now) : [],
      warnings: warningLines(source.diagram, layout),
      transparent: background,
      title: t.exportDiagram.drawingTitle,
    });
  }, [scope, complete, source, theme, legend, metadata, background, now]);
  const svg = drawn?.svg ?? null;

  // The backend checks, plans and previews what will be exported. Each
  // answer is kept with the drawing and options it is for, so an outdated
  // one is never shown.
  const [planned, setPlanned] = useState<Planned | null>(null);
  useEffect(() => {
    if (!svg) return;
    let active = true;
    const timer = window.setTimeout(() => {
      ipc.planExport(svg, options).then(
        (plan) => {
          if (active) setPlanned({ svg, options, plan, error: null });
        },
        (failure: unknown) => {
          if (active) setPlanned({ svg, options, plan: null, error: toAppError(failure).message });
        },
      );
    }, SETTLE_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [svg, options]);
  const current = planned && planned.svg === svg && planned.options === options ? planned : null;
  const plan = current?.plan ?? null;
  const planError = current?.error ?? null;

  const [previewed, setPreviewed] = useState<{ svg: string; url: string } | null>(null);
  useEffect(() => {
    if (!svg) return;
    let active = true;
    let url: string | null = null;
    const timer = window.setTimeout(() => {
      ipc.previewExport(svg).then(
        (bytes) => {
          if (!active) return;
          url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
          setPreviewed({ svg, url });
        },
        () => undefined,
      );
    }, SETTLE_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
      if (url) URL.revokeObjectURL(url);
    };
  }, [svg]);
  const preview = previewed && previewed.svg === svg ? previewed.url : null;

  const [busy, setBusy] = useState<Busy>(null);
  const [result, setResult] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const busyRef = useRef(false);
  useEffect(() => {
    const stop = listen<ExportProgress>(events.exportProgress, (event) => {
      if (busyRef.current) setBusy({ done: event.payload.done, total: event.payload.total });
    });
    return () => {
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  const over = plan !== null && ((format === "png" && !plan.png.fits) || (format === "pdf" && !plan.pdf.fits));
  const exportNow = () => {
    if (!svg || busyRef.current) return;
    busyRef.current = true;
    setBusy({ done: 0, total: 0 });
    setResult(null);
    setError(null);
    ipc
      .saveExport(svg, options, SUGGESTED_NAME)
      .then(
        (outcome) => {
          if (outcome.type === "saved") {
            const lines = [t.exportDiagram.saved(outcome.fileName, t.common.size(outcome.bytes))];
            if (outcome.textAsShapes) lines.push(t.exportDiagram.textAsShapes);
            setResult(lines);
          }
        },
        (failure: unknown) => setError(toAppError(failure).message),
      )
      .finally(() => {
        busyRef.current = false;
        setBusy(null);
      });
  };
  const close = () => {
    if (busyRef.current) void ipc.cancelExport().catch(() => undefined);
    onClose();
  };

  const notes = planNotes(plan, format, paper);
  const waiting = scope === "complete" && complete.status === "idle" ? t.exportDiagram.laying : null;
  const scopeProblem =
    scope === "complete" && complete.status === "tooLarge"
      ? t.exportDiagram.completeTooLarge(complete.count, COMPLETE_LIMIT)
      : scope === "complete" && complete.status === "error"
        ? complete.message
        : null;

  return (
    <Modal
      title={t.exportDiagram.title}
      onClose={close}
      wide
      footer={
        <>
          {busy ? (
            <span className="muted" role="status">
              {busy.total > 1 ? t.exportDiagram.progress(busy.done, busy.total) : t.exportDiagram.rendering}
            </span>
          ) : null}
          <span className="toolbar-spacer" />
          {busy ? (
            <button type="button" onClick={() => void ipc.cancelExport().catch(() => undefined)}>
              {t.common.cancel}
            </button>
          ) : null}
          <button
            type="button"
            className="primary"
            onClick={exportNow}
            disabled={!svg || !plan || over || busy !== null}
          >
            {busy ? t.exportDiagram.exporting : t.exportDiagram.exportButton}
          </button>
          <button type="button" onClick={close} data-autofocus>
            {t.common.close}
          </button>
        </>
      }
    >
      <div className="export-dialog">
        <div className="export-options">
          <fieldset>
            <legend>{t.exportDiagram.contents}</legend>
            {SCOPES.map((value) => (
              <label key={value} className="choice">
                <input
                  type="radio"
                  name={`${ids}-scope`}
                  checked={scope === value}
                  disabled={value === "visible" && !source.visible}
                  onChange={() => setScope(value)}
                  aria-describedby={`${ids}-scope-${value}`}
                />
                <span>
                  {t.exportDiagram.scopes[value]}
                  <span id={`${ids}-scope-${value}`} className="hint">
                    {t.exportDiagram.scopeHints[value]}
                  </span>
                </span>
              </label>
            ))}
          </fieldset>
          <div className="settings-form">
            <label htmlFor={`${ids}-format`}>{t.exportDiagram.format}</label>
            <select id={`${ids}-format`} value={format} onChange={(e) => setFormat(e.target.value as ExportFormat)}>
              {FORMATS.map((value) => (
                <option key={value} value={value}>
                  {t.exportDiagram.formats[value]}
                </option>
              ))}
            </select>
            <label htmlFor={`${ids}-theme`}>{t.exportDiagram.colors}</label>
            <select id={`${ids}-theme`} value={theme} onChange={(e) => setTheme(e.target.value as ExportTheme)}>
              {THEMES.map((value) => (
                <option key={value} value={value}>
                  {t.exportDiagram.themes[value]}
                </option>
              ))}
            </select>
            <label htmlFor={`${ids}-background`}>{t.exportDiagram.background}</label>
            <select
              id={`${ids}-background`}
              value={background ? "transparent" : "opaque"}
              disabled={format === "pdf"}
              aria-describedby={format === "pdf" ? `${ids}-background-hint` : undefined}
              onChange={(e) => setTransparent(e.target.value === "transparent")}
            >
              <option value="opaque">{t.exportDiagram.backgrounds.opaque}</option>
              <option value="transparent">{t.exportDiagram.backgrounds.transparent}</option>
            </select>
            {format === "pdf" ? (
              <p id={`${ids}-background-hint`} className="hint settings-wide">
                {t.exportDiagram.pdfBackground}
              </p>
            ) : null}
            {format === "png" ? (
              <>
                <label htmlFor={`${ids}-scale`}>{t.exportDiagram.pngScale}</label>
                <select id={`${ids}-scale`} value={pngScale} onChange={(e) => setPngScale(Number(e.target.value))}>
                  {SCALES.map((value) => (
                    <option key={value} value={value}>
                      {`${value}×`}
                    </option>
                  ))}
                </select>
              </>
            ) : null}
            {format === "pdf" ? (
              <>
                <label htmlFor={`${ids}-pages`}>{t.exportDiagram.pages}</label>
                <select
                  id={`${ids}-pages`}
                  value={pagination}
                  onChange={(e) => setPagination(e.target.value as Pagination)}
                >
                  {PAGINATIONS.map((value) => (
                    <option key={value} value={value}>
                      {t.exportDiagram.paginations[value]}
                    </option>
                  ))}
                </select>
                <label htmlFor={`${ids}-paper`}>{t.exportDiagram.paper}</label>
                <select id={`${ids}-paper`} value={paper} onChange={(e) => setPaper(e.target.value as Paper)}>
                  {PAPERS.map((value) => (
                    <option key={value} value={value}>
                      {t.exportDiagram.papers[value]}
                    </option>
                  ))}
                </select>
                <label htmlFor={`${ids}-orientation`}>{t.exportDiagram.orientation}</label>
                <select
                  id={`${ids}-orientation`}
                  value={orientation}
                  onChange={(e) => setOrientation(e.target.value as Orientation)}
                >
                  {ORIENTATIONS.map((value) => (
                    <option key={value} value={value}>
                      {t.exportDiagram.orientations[value]}
                    </option>
                  ))}
                </select>
              </>
            ) : null}
            <label className="checkbox-row">
              <input type="checkbox" checked={legend} onChange={(e) => setLegend(e.target.checked)} />
              {t.exportDiagram.includeLegend}
            </label>
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={metadata}
                disabled={!source.revisions}
                aria-describedby={`${ids}-metadata-hint`}
                onChange={(e) => setMetadata(e.target.checked)}
              />
              {t.exportDiagram.includeMetadata}
            </label>
            <p id={`${ids}-metadata-hint`} className="hint settings-wide">
              {t.exportDiagram.metadataHint}
            </p>
          </div>
        </div>
        <div className="export-preview">
          <h3 className="visually-hidden">{t.exportDiagram.preview}</h3>
          <div className="export-preview-image">
            {preview ? (
              <img src={preview} alt={t.exportDiagram.previewAlt} />
            ) : (
              <p className="muted">{waiting ?? (drawn && !scopeProblem ? t.exportDiagram.preparing : null)}</p>
            )}
          </div>
          <div className="export-facts" aria-live="polite">
            {source.stale ? <p className="notice">{t.exportDiagram.stale}</p> : null}
            {!drawn && !waiting && !scopeProblem ? <p className="muted">{t.exportDiagram.nothing}</p> : null}
            {scopeProblem ? (
              <p className="error-text" role="alert">
                {scopeProblem}
              </p>
            ) : null}
            {notes.facts.map((line) => (
              <p key={line}>{line}</p>
            ))}
            {notes.warnings.map((line) => (
              <p key={line} className="notice">
                {line}
              </p>
            ))}
            {notes.errors.map((line) => (
              <p key={line} className="error-text" role="alert">
                {line}
              </p>
            ))}
            {planError ? (
              <p className="error-text" role="alert">
                {planError}
              </p>
            ) : null}
            {error ? (
              <p className="error-text" role="alert">
                {error}
              </p>
            ) : null}
            {result
              ? result.map((line) => (
                  <p key={line} role="status">
                    {line}
                  </p>
                ))
              : null}
            <p className="hint">{t.exportDiagram.confidential}</p>
          </div>
        </div>
      </div>
    </Modal>
  );
}

/** What the plan says about the chosen format: sizes, warnings and refusals. */
export function planNotes(
  plan: ExportPlan | null,
  format: ExportFormat,
  paper: Paper,
): { facts: string[]; warnings: string[]; errors: string[] } {
  const facts: string[] = [];
  const warnings: string[] = [];
  const errors: string[] = [];
  if (!plan) return { facts, warnings, errors };
  facts.push(t.exportDiagram.naturalSize(plan.width, plan.height));
  if (format === "svg") facts.push(t.common.size(plan.svgBytes));
  if (format === "png") {
    facts.push(t.exportDiagram.pngSize(plan.png.width, plan.png.height, plan.png.pixels));
    if (!plan.png.fits) errors.push(t.exportDiagram.pngTooLarge);
  }
  if (format === "pdf") {
    const orientation = plan.pdf.landscape ? t.exportDiagram.landscape : t.exportDiagram.portrait;
    const paperName = t.exportDiagram.papers[paper];
    facts.push(
      plan.pdf.pages === 1
        ? t.exportDiagram.pdfFit(paperName, orientation, Math.round(plan.pdf.scale * 100))
        : t.exportDiagram.pdfTiled(plan.pdf.pages, plan.pdf.columns, plan.pdf.rows, paperName, orientation),
    );
    if (plan.pdf.smallText && plan.pdf.smallestText != null)
      warnings.push(t.exportDiagram.smallText(plan.pdf.smallestText));
    if (!plan.pdf.fits) errors.push(t.exportDiagram.pdfTooLarge(plan.pdf.pages));
  }
  if (format !== "svg") {
    if (plan.fallbackCharacters > 0) warnings.push(t.exportDiagram.fallback(plan.fallbackCharacters));
    if (plan.missingCharacters > 0) warnings.push(t.exportDiagram.missing(plan.missingCharacters));
  }
  return { facts, warnings, errors };
}
