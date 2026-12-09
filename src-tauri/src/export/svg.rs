//! Checks an export SVG before anything renders or saves it. The interface
//! draws the document, but its text comes from analyzed repositories, so
//! only static drawing passes: well-formed XML without a document type,
//! drawing elements, presentation attributes, and references to elements of
//! the same document. Scripts, styles, links, images, foreign content and
//! event attributes are refused rather than removed.

use std::collections::{BTreeSet, HashSet};

use resvg::usvg::roxmltree;

use crate::error::{AppError, AppResult, ErrorCode};

/// Largest SVG accepted, in bytes.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Most elements accepted.
pub const MAX_ELEMENTS: usize = 400_000;
/// Largest side accepted, in logical pixels.
pub const MAX_SIDE: f64 = 1_000_000.0;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

const ELEMENTS: &[&str] = &[
    "svg", "g", "defs", "title", "desc", "marker", "pattern", "clipPath", "rect", "path", "line",
    "polyline", "polygon", "circle", "ellipse", "text", "tspan",
];

const ATTRIBUTES: &[&str] = &[
    "id",
    "version",
    "viewBox",
    "preserveAspectRatio",
    "width",
    "height",
    "x",
    "y",
    "dx",
    "dy",
    "transform",
    "x1",
    "y1",
    "x2",
    "y2",
    "rx",
    "ry",
    "cx",
    "cy",
    "r",
    "d",
    "points",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-dasharray",
    "stroke-linejoin",
    "stroke-linecap",
    "opacity",
    "clip-path",
    "clipPathUnits",
    "marker-start",
    "marker-end",
    "markerWidth",
    "markerHeight",
    "markerUnits",
    "refX",
    "refY",
    "orient",
    "patternUnits",
    "patternTransform",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "text-anchor",
    "text-decoration",
    "dominant-baseline",
];

/// What the check learned about a valid document.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgFacts {
    /// Logical size, in pixels.
    pub width: f64,
    pub height: f64,
    pub elements: usize,
    /// The smallest font size used, in pixels.
    pub smallest_text: Option<f64>,
    /// Every character drawn as text.
    pub characters: BTreeSet<char>,
}

fn refused(reason: &str) -> AppError {
    AppError::new(
        ErrorCode::InvalidArgument,
        format!("The export could not be prepared: {reason}."),
    )
}

/// A length in user units, with an optional `px` suffix.
fn length(value: &str) -> Option<f64> {
    let number = value.trim().strip_suffix("px").unwrap_or(value.trim());
    number.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// `url(#id)` references only; returns the id.
fn local_reference(value: &str) -> Option<&str> {
    let id = value.strip_prefix("url(#")?.strip_suffix(')')?;
    let valid = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then_some(id)
}

pub fn check(svg: &str) -> AppResult<SvgFacts> {
    if svg.len() > MAX_BYTES {
        return Err(AppError::new(
            ErrorCode::LimitExceeded,
            format!(
                "The diagram is too large to export ({} MiB of SVG; the limit is {} MiB). Export a narrower scope.",
                svg.len() / (1024 * 1024),
                MAX_BYTES / (1024 * 1024)
            ),
        ));
    }
    // Document types (and so entities) are refused by the parser's defaults.
    let document = roxmltree::Document::parse(svg).map_err(|_| refused("it is not valid XML"))?;
    let root = document.root_element();
    if root.tag_name().name() != "svg" || root.tag_name().namespace() != Some(SVG_NS) {
        return Err(refused("it is not an SVG document"));
    }

    let mut ids = HashSet::new();
    let mut references = Vec::new();
    let mut elements = 0usize;
    let mut smallest_text: Option<f64> = None;
    let mut characters = BTreeSet::new();
    for node in document.descendants() {
        if node.is_text() {
            if node.ancestors().any(|a| a.has_tag_name((SVG_NS, "text"))) {
                characters.extend(node.text().unwrap_or_default().chars());
            }
            continue;
        }
        if node.is_pi() {
            return Err(refused("it contains processing instructions"));
        }
        if !node.is_element() {
            continue;
        }
        elements += 1;
        if elements > MAX_ELEMENTS {
            return Err(AppError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "The diagram has too many parts to export (the limit is {MAX_ELEMENTS} SVG elements). Export a narrower scope."
                ),
            ));
        }
        let name = node.tag_name();
        if name.namespace() != Some(SVG_NS) || !ELEMENTS.contains(&name.name()) {
            return Err(refused("it contains an element that exports do not allow"));
        }
        for attribute in node.attributes() {
            let allowed = match attribute.namespace() {
                None => ATTRIBUTES.contains(&attribute.name()),
                Some(XML_NS) => attribute.name() == "space",
                Some(_) => false,
            };
            if !allowed {
                return Err(refused(
                    "it contains an attribute that exports do not allow",
                ));
            }
            let value = attribute.value();
            if value.contains("url(") {
                match local_reference(value) {
                    Some(id) => references.push(id.to_owned()),
                    None => return Err(refused("it refers to something outside the document")),
                }
            }
            match attribute.name() {
                "id" => {
                    ids.insert(value.to_owned());
                }
                "font-size" => {
                    let size = length(value)
                        .filter(|s| *s > 0.0)
                        .ok_or_else(|| refused("a font size is invalid"))?;
                    smallest_text = Some(smallest_text.map_or(size, |s: f64| s.min(size)));
                }
                _ => {}
            }
        }
    }
    if references.iter().any(|id| !ids.contains(id.as_str())) {
        return Err(refused("it refers to a part that does not exist"));
    }

    let width = root.attribute("width").and_then(length);
    let height = root.attribute("height").and_then(length);
    let (Some(width), Some(height)) = (width, height) else {
        return Err(refused("its size is missing"));
    };
    if !(width > 0.0 && height > 0.0 && width <= MAX_SIDE && height <= MAX_SIDE) {
        return Err(refused("its size is out of range"));
    }
    let view_box: Vec<f64> = root
        .attribute("viewBox")
        .unwrap_or_default()
        .split([' ', ','])
        .filter(|part| !part.is_empty())
        .filter_map(length)
        .collect();
    if view_box.len() != 4 {
        return Err(refused("its bounds are missing"));
    }
    Ok(SvgFacts {
        width,
        height,
        elements,
        smallest_text,
        characters,
    })
}
