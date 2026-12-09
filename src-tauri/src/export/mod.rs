//! Diagram export. The interface draws the export as a self-contained SVG;
//! this module checks it, plans its size and pages against the limits
//! before anything is rendered, and renders PNG and PDF from it with the
//! bundled diagram fonts. Nothing here reads a repository or the network.

pub mod fonts;
pub mod pages;
pub mod render;
pub mod svg;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{AppError, AppResult, ErrorCode};
use fonts::FontChoice;
use pages::{Orientation, Pagination, Paper, Sheet};
use svg::SvgFacts;

/// Largest PNG side, in pixels.
pub const MAX_PNG_SIDE: u64 = 16_384;
/// Largest PNG area, in pixels.
pub const MAX_PNG_PIXELS: u64 = 64_000_000;
/// PNG scales offered, in pixels per logical pixel.
pub const PNG_SCALES: [u8; 3] = [1, 2, 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ExportFormat {
    Svg,
    Png,
    Pdf,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Pdf => "pdf",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// PNG pixels per logical pixel: 1, 2 or 4.
    pub png_scale: u8,
    pub pagination: Pagination,
    pub paper: Paper,
    pub orientation: Orientation,
}

/// The PNG an export would make.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PngPlan {
    #[ts(type = "number")]
    pub width: u64,
    #[ts(type = "number")]
    pub height: u64,
    #[ts(type = "number")]
    pub pixels: u64,
    /// Within the size limits.
    pub fits: bool,
}

/// The PDF an export would make.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PdfPlan {
    #[ts(type = "number")]
    pub pages: u64,
    #[ts(type = "number")]
    pub columns: u64,
    #[ts(type = "number")]
    pub rows: u64,
    pub landscape: bool,
    /// Size on paper relative to the diagram's natural size (1 = 100%).
    pub scale: f64,
    /// The smallest text on paper, in points.
    #[ts(optional = nullable)]
    pub smallest_text: Option<f64>,
    /// Text would be smaller than is comfortable to read.
    pub small_text: bool,
    /// Within the page limit.
    pub fits: bool,
}

/// What an export will produce, computed before anything is rendered.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExportPlan {
    /// Logical size, in pixels.
    pub width: f64,
    pub height: f64,
    #[ts(type = "number")]
    pub svg_bytes: u64,
    #[ts(type = "number")]
    pub elements: u64,
    pub png: PngPlan,
    pub pdf: PdfPlan,
    /// Characters the bundled fonts lack, drawn with a system font when one has them.
    #[ts(type = "number")]
    pub fallback_characters: u64,
    /// Characters no available font has: missing from PNG and PDF (the SVG keeps them).
    #[ts(type = "number")]
    pub missing_characters: u64,
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

pub fn validate(options: &ExportOptions) -> AppResult<()> {
    if PNG_SCALES.contains(&options.png_scale) {
        Ok(())
    } else {
        Err(AppError::invalid_argument(
            "The PNG scale must be 1, 2 or 4.",
        ))
    }
}

pub fn sheet_for(facts: &SvgFacts, options: &ExportOptions) -> Sheet {
    pages::sheet(
        facts.width,
        facts.height,
        options.pagination,
        options.paper,
        options.orientation,
    )
}

pub fn plan(
    svg_bytes: usize,
    facts: &SvgFacts,
    options: &ExportOptions,
    fonts: &FontChoice,
) -> ExportPlan {
    let scale = f64::from(options.png_scale);
    let width = render::pixels(facts.width, scale);
    let height = render::pixels(facts.height, scale);
    let pixels = width.saturating_mul(height);
    let sheet = sheet_for(facts, options);
    let smallest_text = facts.smallest_text.map(|px| px * sheet.scale);
    ExportPlan {
        width: facts.width,
        height: facts.height,
        svg_bytes: count(svg_bytes),
        elements: count(facts.elements),
        png: PngPlan {
            width,
            height,
            pixels,
            fits: width <= MAX_PNG_SIDE && height <= MAX_PNG_SIDE && pixels <= MAX_PNG_PIXELS,
        },
        pdf: PdfPlan {
            pages: sheet.pages(),
            columns: sheet.columns,
            rows: sheet.rows,
            landscape: sheet.landscape,
            scale: sheet.scale / pages::NATURAL,
            smallest_text,
            small_text: smallest_text.is_some_and(|pt| pt < pages::LEGIBLE),
            fits: sheet.pages() <= pages::MAX_PAGES,
        },
        fallback_characters: count(fonts.fallback),
        missing_characters: count(fonts.missing),
    }
}

/// A checked document with its plan.
pub struct Prepared {
    pub facts: SvgFacts,
    pub fonts: FontChoice,
    pub plan: ExportPlan,
}

/// Checks the SVG and plans the export; may load system fonts, so run it
/// off the main thread.
pub fn prepare(svg: &str, options: &ExportOptions) -> AppResult<Prepared> {
    validate(options)?;
    let facts = svg::check(svg)?;
    let fonts = fonts::choose(&facts.characters);
    let plan = plan(svg.len(), &facts, options, &fonts);
    Ok(Prepared { facts, fonts, plan })
}

/// The bytes of a finished export.
pub struct Produced {
    pub bytes: Vec<u8>,
    pub text_as_shapes: bool,
}

/// Renders a prepared export, refusing one over the limits instead of
/// cutting it short.
pub fn produce(
    svg: &str,
    prepared: &Prepared,
    options: &ExportOptions,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> AppResult<Produced> {
    let plan = &prepared.plan;
    match options.format {
        ExportFormat::Svg => Ok(Produced {
            bytes: svg.as_bytes().to_vec(),
            text_as_shapes: false,
        }),
        ExportFormat::Png => {
            if !plan.png.fits {
                return Err(AppError::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "A PNG of {} × {} pixels is over the limit ({MAX_PNG_SIDE} pixels a side, {} million in all). Choose a lower scale, a narrower scope, or SVG or PDF.",
                        plan.png.width,
                        plan.png.height,
                        MAX_PNG_PIXELS / 1_000_000
                    ),
                ));
            }
            let tree = render::tree(svg, prepared.fonts.database.clone())?;
            if cancelled() {
                return Err(AppError::cancelled());
            }
            progress(0, 1);
            let bytes = render::png(&tree, f64::from(options.png_scale))?;
            progress(1, 1);
            Ok(Produced {
                bytes,
                text_as_shapes: false,
            })
        }
        ExportFormat::Pdf => {
            if !plan.pdf.fits {
                return Err(AppError::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Tiled pages would need {} pages; the limit is {}. Fit the diagram to one page, choose a narrower scope, or export SVG.",
                        plan.pdf.pages,
                        pages::MAX_PAGES
                    ),
                ));
            }
            let tree = render::tree(svg, prepared.fonts.database.clone())?;
            let sheet = sheet_for(&prepared.facts, options);
            let output = render::pdf(&tree, &sheet, cancelled, progress)?;
            Ok(Produced {
                bytes: output.bytes,
                text_as_shapes: output.text_as_shapes,
            })
        }
    }
}
