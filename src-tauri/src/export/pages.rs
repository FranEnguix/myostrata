//! Page geometry for PDF exports: paper sizes, margins, the scale of a
//! diagram fitted to one page, and the grid of a tiled export. Lengths are
//! PDF points (1/72 inch); diagram sizes are logical pixels.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Points per millimeter.
pub const MM: f64 = 72.0 / 25.4;
/// Blank border around the printed area of every page.
pub const MARGIN: f64 = 10.0 * MM;
/// How much neighboring tiles repeat, so nothing is lost at a cut.
pub const OVERLAP: f64 = 5.0 * MM;
/// Points per logical pixel at the diagram's natural size (96 pixels per inch).
pub const NATURAL: f64 = 0.75;
/// Most pages one export may have.
pub const MAX_PAGES: u64 = 200;
/// Text smaller than this on paper is hard to read.
pub const LEGIBLE: f64 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Paper {
    A4,
    Letter,
}

impl Paper {
    /// Portrait width and height.
    fn size(self) -> (f64, f64) {
        match self {
            Self::A4 => (210.0 * MM, 297.0 * MM),
            Self::Letter => (612.0, 792.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Orientation {
    /// Landscape for a wide diagram, portrait otherwise; for tiles, whichever needs fewer pages.
    Auto,
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Pagination {
    /// The whole diagram on one page, scaled down when needed.
    Fit,
    /// The diagram at its natural size over as many pages as it needs.
    Tiled,
}

/// The pages of a PDF export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    pub page_width: f64,
    pub page_height: f64,
    pub landscape: bool,
    /// Points per logical pixel.
    pub scale: f64,
    /// Tiles across and down; both 1 when fitted.
    pub columns: u64,
    pub rows: u64,
    pub fitted: bool,
}

impl Sheet {
    pub fn pages(&self) -> u64 {
        self.columns.saturating_mul(self.rows)
    }

    pub fn content_width(&self) -> f64 {
        self.page_width - 2.0 * MARGIN
    }

    pub fn content_height(&self) -> f64 {
        self.page_height - 2.0 * MARGIN
    }

    /// Where tile (`column`, `row`) starts on the scaled diagram, in points
    /// from its top-left corner.
    pub fn origin(&self, column: u64, row: u64) -> (f64, f64) {
        (
            column as f64 * (self.content_width() - OVERLAP),
            row as f64 * (self.content_height() - OVERLAP),
        )
    }
}

fn oriented(paper: Paper, landscape: bool) -> (f64, f64) {
    let (width, height) = paper.size();
    if landscape {
        (height, width)
    } else {
        (width, height)
    }
}

/// Tiles needed to cover `extent` with pieces of `content` that overlap.
fn tiles(extent: f64, content: f64) -> u64 {
    if extent <= content {
        return 1;
    }
    let count = ((extent - OVERLAP) / (content - OVERLAP)).ceil();
    // Saturate rather than wrap; anything this large is refused by the page limit.
    if count >= u32::MAX as f64 {
        u64::from(u32::MAX)
    } else {
        count as u64
    }
}

/// The pages for a diagram of `width` × `height` logical pixels.
pub fn sheet(
    width: f64,
    height: f64,
    pagination: Pagination,
    paper: Paper,
    orientation: Orientation,
) -> Sheet {
    match pagination {
        Pagination::Fit => {
            let landscape = match orientation {
                Orientation::Auto => width > height,
                Orientation::Portrait => false,
                Orientation::Landscape => true,
            };
            let (page_width, page_height) = oriented(paper, landscape);
            let scale = ((page_width - 2.0 * MARGIN) / width)
                .min((page_height - 2.0 * MARGIN) / height)
                .min(NATURAL);
            Sheet {
                page_width,
                page_height,
                landscape,
                scale,
                columns: 1,
                rows: 1,
                fitted: true,
            }
        }
        Pagination::Tiled => {
            let choices: &[bool] = match orientation {
                Orientation::Auto => &[false, true],
                Orientation::Portrait => &[false],
                Orientation::Landscape => &[true],
            };
            let mut best: Option<Sheet> = None;
            for &landscape in choices {
                let (page_width, page_height) = oriented(paper, landscape);
                let candidate = Sheet {
                    page_width,
                    page_height,
                    landscape,
                    scale: NATURAL,
                    columns: tiles(width * NATURAL, page_width - 2.0 * MARGIN),
                    rows: tiles(height * NATURAL, page_height - 2.0 * MARGIN),
                    fitted: false,
                };
                if best.is_none_or(|b| candidate.pages() < b.pages()) {
                    best = Some(candidate);
                }
            }
            best.unwrap_or_else(|| sheet(width, height, Pagination::Fit, paper, orientation))
        }
    }
}

/// The page numbers next to page (`column`, `row`), for continuation notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Neighbors {
    pub left: Option<u64>,
    pub right: Option<u64>,
    pub above: Option<u64>,
    pub below: Option<u64>,
}

/// Pages are numbered from 1 in reading order: left to right, then down.
pub fn neighbors(sheet: &Sheet, column: u64, row: u64) -> Neighbors {
    let number = |c: u64, r: u64| r * sheet.columns + c + 1;
    Neighbors {
        left: (column > 0).then(|| number(column - 1, row)),
        right: (column + 1 < sheet.columns).then(|| number(column + 1, row)),
        above: (row > 0).then(|| number(column, row - 1)),
        below: (row + 1 < sheet.rows).then(|| number(column, row + 1)),
    }
}
