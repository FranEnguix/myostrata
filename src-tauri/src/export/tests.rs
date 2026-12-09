#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use super::fonts::{self, FontChoice};
use super::pages::{self, Orientation, Pagination, Paper, MARGIN, MM, NATURAL};
use super::*;
use crate::error::ErrorCode;

fn diagram(width: u32, height: u32, body: &str) -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" version="1.1" width="{width}" height="{height}" viewBox="0 0 {width} {height}">
<defs><marker id="m" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="10" markerHeight="10" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 Z" fill="#333333"/></marker></defs>
{body}
</svg>"##
    )
}

fn sample() -> String {
    diagram(
        400,
        200,
        r##"<rect x="10" y="10" width="160" height="60" fill="#eef2ff" stroke="#333333"/>
<text x="20" y="34" font-family="IBM Plex Sans, sans-serif" font-size="13.5" font-weight="600">User &amp; «Account»</text>
<text x="20" y="56" font-family="IBM Plex Mono, monospace" font-size="12" xml:space="preserve">+ name: String</text>
<path d="M170,40 L300,40" fill="none" stroke="#333333" marker-end="url(#m)"/>"##,
    )
}

fn options(format: ExportFormat) -> ExportOptions {
    ExportOptions {
        format,
        png_scale: 2,
        pagination: Pagination::Fit,
        paper: Paper::A4,
        orientation: Orientation::Auto,
    }
}

fn bundled_fonts() -> FontChoice {
    FontChoice {
        database: fonts::bundled(),
        fallback: 0,
        missing: 0,
    }
}

fn prepared(svg: &str, options: &ExportOptions) -> Prepared {
    let facts = svg::check(svg).unwrap();
    let fonts = bundled_fonts();
    let plan = plan(svg.len(), &facts, options, &fonts);
    Prepared { facts, fonts, plan }
}

fn produce_now(svg: &str, options: &ExportOptions) -> AppResult<Produced> {
    produce(
        svg,
        &prepared(svg, options),
        options,
        &|| false,
        &mut |_, _| {},
    )
}

#[test]
fn reads_size_text_and_the_smallest_font() {
    let facts = svg::check(&sample()).unwrap();
    assert_eq!((facts.width, facts.height), (400.0, 200.0));
    assert_eq!(facts.smallest_text, Some(12.0));
    assert!(facts.characters.contains(&'«'));
    assert!(facts.characters.contains(&'&'));
    assert!(facts.elements >= 6);
}

#[test]
fn refuses_anything_but_static_drawing() {
    let cases = [
        r#"<script>alert(1)</script>"#,
        r#"<foreignObject width="10" height="10"/>"#,
        r#"<image href="file:///etc/passwd" width="10" height="10"/>"#,
        r#"<a href="https://example.com"><rect width="1" height="1"/></a>"#,
        r#"<style>rect { fill: red }</style>"#,
        r#"<rect width="1" height="1" onclick="alert(1)"/>"#,
        r#"<rect width="1" height="1" style="fill: red"/>"#,
        r#"<rect width="1" height="1" fill="url(https://example.com/x.svg#p)"/>"#,
        r#"<rect width="1" height="1" fill="url(#nowhere)"/>"#,
        r##"<use href="#m"/>"##,
        r#"<?evil data?>"#,
    ];
    for body in cases {
        let error = svg::check(&diagram(10, 10, body)).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidArgument, "{body}");
    }
    let namespaced = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10" viewBox="0 0 10 10"><rect xlink:href="x" width="1" height="1"/></svg>"#;
    assert!(svg::check(namespaced).is_err());
    let entity = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY e "x">]><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><text font-size="10">&e;</text></svg>"#;
    assert!(svg::check(entity).is_err());
    let no_size = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"/>"#;
    assert!(svg::check(no_size).is_err());
    let no_bounds = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    assert!(svg::check(no_bounds).is_err());
    let html = r#"<html xmlns="http://www.w3.org/1999/xhtml"/>"#;
    assert!(svg::check(html).is_err());
}

#[test]
fn bundled_fonts_cover_the_diagram_and_report_what_they_lack() {
    let present: BTreeSet<char> = "User «Account» → − × … ~ +".chars().collect();
    assert!(fonts::missing(&fonts::bundled(), &present).is_empty());
    let absent: BTreeSet<char> = ['\u{E000}'].into_iter().collect();
    assert_eq!(fonts::missing(&fonts::bundled(), &absent).len(), 1);
}

#[test]
fn fits_a_diagram_on_one_page_without_enlarging_it() {
    let wide = pages::sheet(
        4000.0,
        1000.0,
        Pagination::Fit,
        Paper::A4,
        Orientation::Auto,
    );
    assert!(wide.landscape);
    assert!((wide.page_width - 297.0 * MM).abs() < 1e-6);
    assert!((wide.scale - (297.0 * MM - 2.0 * MARGIN) / 4000.0).abs() < 1e-9);
    let small = pages::sheet(
        100.0,
        50.0,
        Pagination::Fit,
        Paper::Letter,
        Orientation::Portrait,
    );
    assert!(!small.landscape);
    assert_eq!(small.scale, NATURAL);
    assert_eq!(small.pages(), 1);
}

#[test]
fn tiles_at_natural_size_with_overlap_and_numbers_pages_in_reading_order() {
    let sheet = pages::sheet(
        3000.0,
        1200.0,
        Pagination::Tiled,
        Paper::A4,
        Orientation::Auto,
    );
    assert_eq!(sheet.scale, NATURAL);
    // Every point of the diagram is on some page, and neighbors share the overlap.
    let width = 3000.0 * NATURAL;
    let (last_x, _) = sheet.origin(sheet.columns - 1, 0);
    assert!(last_x + sheet.content_width() >= width);
    let (second_x, _) = sheet.origin(1, 0);
    assert!((sheet.content_width() - second_x - pages::OVERLAP).abs() < 1e-9);
    // Auto chooses the orientation with fewer pages.
    let portrait = pages::sheet(
        3000.0,
        1200.0,
        Pagination::Tiled,
        Paper::A4,
        Orientation::Portrait,
    );
    let landscape = pages::sheet(
        3000.0,
        1200.0,
        Pagination::Tiled,
        Paper::A4,
        Orientation::Landscape,
    );
    assert_eq!(sheet.pages(), portrait.pages().min(landscape.pages()));
    let near = pages::neighbors(&sheet, 1, 0);
    assert_eq!(near.left, Some(1));
    assert_eq!(near.above, None);
    if sheet.rows > 1 {
        assert_eq!(near.below, Some(sheet.columns + 2));
    }
}

#[test]
fn plans_limits_before_rendering() {
    let svg = diagram(10_000, 100, "");
    let mut chosen = options(ExportFormat::Png);
    let planned = prepared(&svg, &chosen).plan;
    assert_eq!((planned.png.width, planned.png.height), (20_000, 200));
    assert!(!planned.png.fits);
    let error = produce_now(&svg, &chosen).err().unwrap();
    assert_eq!(error.code, ErrorCode::LimitExceeded);

    chosen.png_scale = 1;
    assert!(prepared(&svg, &chosen).plan.png.fits);
    chosen.png_scale = 3;
    assert!(validate(&chosen).is_err());

    let huge = diagram(100_000, 100_000, "");
    let mut tiled = options(ExportFormat::Pdf);
    tiled.pagination = Pagination::Tiled;
    let planned = prepared(&huge, &tiled).plan;
    assert!(planned.pdf.pages > pages::MAX_PAGES);
    assert!(!planned.pdf.fits);
    assert_eq!(
        produce_now(&huge, &tiled).err().unwrap().code,
        ErrorCode::LimitExceeded
    );
    let fitted = prepared(&huge, &options(ExportFormat::Pdf)).plan;
    assert_eq!(fitted.pdf.pages, 1);
}

#[test]
fn warns_when_fitted_text_becomes_too_small() {
    let svg = diagram(20_000, 400, r#"<text x="1" y="12" font-size="11">x</text>"#);
    let planned = prepared(&svg, &options(ExportFormat::Pdf)).plan;
    assert!(planned.pdf.small_text);
    assert!(planned.pdf.smallest_text.unwrap() < pages::LEGIBLE);
    let readable = prepared(&sample(), &options(ExportFormat::Pdf)).plan;
    assert!(!readable.pdf.small_text);
}

/// Width, height and color type from a PNG's header.
fn png_header(bytes: &[u8]) -> (u32, u32, u8) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (number(16), number(20), bytes[25])
}

#[test]
fn renders_png_at_the_chosen_scale_with_transparency() {
    let produced = produce_now(&sample(), &options(ExportFormat::Png)).unwrap();
    let (width, height, color) = png_header(&produced.bytes);
    assert_eq!((width, height), (800, 400));
    // Color type 6 is RGBA: areas without a background stay transparent.
    assert_eq!(color, 6);
}

#[test]
fn writes_vector_pdf_pages_with_embedded_text() {
    let produced = produce_now(&sample(), &options(ExportFormat::Pdf)).unwrap();
    let text = String::from_utf8_lossy(&produced.bytes);
    assert!(text.starts_with("%PDF-"));
    assert_eq!(
        text.matches("/Type /Page\n").count() + text.matches("/Type /Page ").count(),
        1
    );
    assert!(text.contains("IBMPlexSans"));
    assert!(!produced.text_as_shapes);
    assert!(!text.contains("/JavaScript") && !text.contains("/URI"));

    let wide = diagram(
        3000,
        1200,
        r##"<rect width="3000" height="1200" fill="#ffffff"/>"##,
    );
    let mut tiled = options(ExportFormat::Pdf);
    tiled.pagination = Pagination::Tiled;
    let planned = prepared(&wide, &tiled).plan;
    let mut seen = Vec::new();
    let produced = produce(
        &wide,
        &prepared(&wide, &tiled),
        &tiled,
        &|| false,
        &mut |done, total| {
            seen.push((done, total));
        },
    )
    .unwrap();
    let text = String::from_utf8_lossy(&produced.bytes);
    assert!(planned.pdf.pages > 1);
    assert!(text.contains(&format!("/Count {}", planned.pdf.pages)));
    assert!(text.contains(&format!("(Page 1 of {}", planned.pdf.pages)));
    assert_eq!(seen.last(), Some(&(planned.pdf.pages, planned.pdf.pages)));
}

#[test]
fn stops_a_pdf_between_pages_when_cancelled() {
    let wide = diagram(3000, 1200, "");
    let mut tiled = options(ExportFormat::Pdf);
    tiled.pagination = Pagination::Tiled;
    let ready = prepared(&wide, &tiled);
    let error = produce(&wide, &ready, &tiled, &|| true, &mut |_, _| {})
        .err()
        .unwrap();
    assert!(error.is_cancelled());
}

#[test]
fn keeps_an_svg_export_byte_for_byte() {
    let svg = sample();
    let produced = produce_now(&svg, &options(ExportFormat::Svg)).unwrap();
    assert_eq!(produced.bytes, svg.as_bytes());
}
