//! Rendering a checked export SVG: PNG with resvg and PDF with svg2pdf, both
//! from the same parsed tree and the bundled fonts. PDF keeps shapes and
//! text as vectors; nothing is rasterized.

use std::collections::HashMap;
use std::sync::Arc;

use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{self, fontdb::Database, ImageHrefResolver, Tree};
use svg2pdf::{ConversionError, ConversionOptions};

use super::fonts::SANS;
use super::pages::{neighbors, Sheet, MARGIN, OVERLAP};
use crate::error::{AppError, AppResult};

/// Parses a checked SVG with the given fonts, never loading anything from
/// outside the document.
pub fn tree(svg: &str, fonts: Arc<Database>) -> AppResult<Tree> {
    let options = usvg::Options {
        fontdb: fonts,
        font_family: SANS.to_owned(),
        resources_dir: None,
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    Tree::from_str(svg, &options)
        .map_err(|_| AppError::internal("The diagram could not be read for export."))
}

/// Pixel size of `length` logical pixels at `scale`.
pub fn pixels(length: f64, scale: f64) -> u64 {
    let value = (length * scale).ceil();
    if value >= u32::MAX as f64 {
        u64::from(u32::MAX)
    } else if value < 1.0 {
        1
    } else {
        value as u64
    }
}

/// A PNG of the tree at `scale` pixels per logical pixel. Transparent where
/// the drawing has no background.
pub fn png(tree: &Tree, scale: f64) -> AppResult<Vec<u8>> {
    let size = tree.size();
    let width = u32::try_from(pixels(f64::from(size.width()), scale))
        .map_err(|_| AppError::internal("The image is too large."))?;
    let height = u32::try_from(pixels(f64::from(size.height()), scale))
        .map_err(|_| AppError::internal("The image is too large."))?;
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| AppError::internal("There is not enough memory for the image."))?;
    let factor = scale as f32;
    resvg::render(
        tree,
        Transform::from_scale(factor, factor),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|_| AppError::internal("The image could not be encoded."))
}

/// A PNG preview no larger than `max_side` pixels on either side.
pub fn preview(tree: &Tree, max_side: u32) -> AppResult<Vec<u8>> {
    let size = tree.size();
    let longest = f64::from(size.width().max(size.height()));
    let scale = (f64::from(max_side) / longest).min(2.0);
    png(tree, scale)
}

/// A finished PDF and how its text was written.
pub struct PdfOutput {
    pub bytes: Vec<u8>,
    /// Text was drawn as outlines because a character had no font.
    pub text_as_shapes: bool,
}

fn convert(tree: &Tree) -> AppResult<(pdf_writer::Chunk, Ref, bool)> {
    let options = |embed_text| ConversionOptions {
        compress: true,
        embed_text,
        ..ConversionOptions::default()
    };
    match svg2pdf::to_chunk(tree, options(true)) {
        Ok((chunk, id)) => Ok((chunk, id, false)),
        // Outlines still draw what the fonts have; the plan already says what is missing.
        Err(ConversionError::MissingGlyphs) => svg2pdf::to_chunk(tree, options(false))
            .map(|(chunk, id)| (chunk, id, true))
            .map_err(|_| AppError::internal("The diagram could not be converted to PDF.")),
        Err(_) => Err(AppError::internal(
            "The diagram could not be converted to PDF.",
        )),
    }
}

const DIAGRAM: Name<'static> = Name(b"D");
const NOTE_FONT: Name<'static> = Name(b"F");
const NOTE_SIZE: f32 = 7.5;

/// A vector PDF of the tree laid out on `sheet`. `cancelled` is checked
/// before each page and `progress` told after it.
pub fn pdf(
    tree: &Tree,
    sheet: &Sheet,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> AppResult<PdfOutput> {
    let (chunk, diagram, text_as_shapes) = convert(tree)?;
    let mut next = Ref::new(1);
    let catalog = next.bump();
    let page_tree = next.bump();
    let font = next.bump();
    let info = next.bump();
    let mut renumbered = HashMap::new();
    let chunk = chunk.renumber(|old| *renumbered.entry(old).or_insert_with(|| next.bump()));
    let diagram = renumbered
        .get(&diagram)
        .copied()
        .ok_or_else(|| AppError::internal("The diagram could not be converted to PDF."))?;
    let total = sheet.pages();
    let pages: Vec<(Ref, Ref)> = (0..total).map(|_| (next.bump(), next.bump())).collect();

    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(page_tree);
    let count = i32::try_from(total).map_err(|_| AppError::internal("Too many pages."))?;
    pdf.pages(page_tree)
        .kids(pages.iter().map(|(page, _)| *page))
        .count(count);
    pdf.type1_font(font)
        .base_font(Name(b"Helvetica"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));

    let size = tree.size();
    let width = f64::from(size.width()) * sheet.scale;
    let height = f64::from(size.height()) * sheet.scale;
    for (index, (page_id, content_id)) in (0u64..).zip(pages.iter().copied()) {
        if cancelled() {
            return Err(AppError::cancelled());
        }
        let column = index % sheet.columns;
        let row = index / sheet.columns;
        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(
            0.0,
            0.0,
            sheet.page_width as f32,
            sheet.page_height as f32,
        ));
        page.parent(page_tree);
        page.contents(content_id);
        let mut resources = page.resources();
        resources.x_objects().pair(DIAGRAM, diagram);
        resources.fonts().pair(NOTE_FONT, font);
        resources.finish();
        page.finish();
        let content = page_content(sheet, column, row, index + 1, width, height);
        pdf.stream(content_id, &content);
        progress(index + 1, total);
    }
    pdf.extend(&chunk);
    pdf.document_info(info)
        .title(TextStr("Architecture diagram"))
        .producer(TextStr("Myostrata"));
    Ok(PdfOutput {
        bytes: pdf.finish(),
        text_as_shapes,
    })
}

/// One page: the diagram clipped to the printed area, and on tiled pages the
/// page's place in the grid, its neighbors and marks where the repeated
/// strip begins.
fn page_content(
    sheet: &Sheet,
    column: u64,
    row: u64,
    number: u64,
    width: f64,
    height: f64,
) -> Vec<u8> {
    let content_width = sheet.content_width();
    let content_height = sheet.content_height();
    // PDF coordinates start at the bottom left; the diagram's at its top left.
    let (x, top) = if sheet.fitted {
        (
            MARGIN + (content_width - width) / 2.0,
            sheet.page_height - MARGIN - (content_height - height) / 2.0,
        )
    } else {
        let (left, down) = sheet.origin(column, row);
        (MARGIN - left, sheet.page_height - MARGIN + down)
    };
    let mut content = Content::new();
    content.save_state();
    content.rect(
        MARGIN as f32,
        MARGIN as f32,
        content_width as f32,
        content_height as f32,
    );
    content.clip_nonzero();
    content.end_path();
    content.transform([
        width as f32,
        0.0,
        0.0,
        height as f32,
        x as f32,
        (top - height) as f32,
    ]);
    content.x_object(DIAGRAM);
    content.restore_state();

    if sheet.pages() > 1 {
        let near = neighbors(sheet, column, row);
        let mut note = format!(
            "Page {number} of {}  -  row {} of {}, column {} of {}",
            sheet.pages(),
            row + 1,
            sheet.rows,
            column + 1,
            sheet.columns
        );
        let continues: Vec<String> = [
            ("left", near.left),
            ("right", near.right),
            ("above", near.above),
            ("below", near.below),
        ]
        .into_iter()
        .filter_map(|(side, page)| page.map(|p| format!("{side} p. {p}")))
        .collect();
        if !continues.is_empty() {
            note.push_str("  -  continues ");
            note.push_str(&continues.join(", "));
        }
        content.set_fill_gray(0.35);
        content.begin_text();
        content.set_font(NOTE_FONT, NOTE_SIZE);
        content.next_line(MARGIN as f32, (MARGIN / 2.0 - 2.5) as f32);
        content.show(Str(note.as_bytes()));
        content.end_text();

        // Short marks in the margins where the strip shared with a neighbor begins.
        content.set_stroke_gray(0.55);
        content.set_line_width(0.5);
        let tick = (MARGIN * 0.4) as f32;
        let mut vertical = |at: f64| {
            let x = at as f32;
            content.move_to(x, (sheet.page_height - MARGIN) as f32);
            content.line_to(x, (sheet.page_height - MARGIN) as f32 + tick);
            content.move_to(x, MARGIN as f32);
            content.line_to(x, MARGIN as f32 - tick);
        };
        if near.left.is_some() {
            vertical(MARGIN + OVERLAP);
        }
        if near.right.is_some() {
            vertical(sheet.page_width - MARGIN - OVERLAP);
        }
        let mut horizontal = |at: f64| {
            let y = at as f32;
            content.move_to(MARGIN as f32, y);
            content.line_to(MARGIN as f32 - tick, y);
            content.move_to((sheet.page_width - MARGIN) as f32, y);
            content.line_to((sheet.page_width - MARGIN) as f32 + tick, y);
        };
        if near.above.is_some() {
            horizontal(sheet.page_height - MARGIN - OVERLAP);
        }
        if near.below.is_some() {
            horizontal(MARGIN + OVERLAP);
        }
        content.stroke();
    }
    content.finish()
}
