//! Geometry primitives.
//!
//! Used by the renderer.

use std::fmt::{self, Display};

/// A point in the plane.
///
/// Coordinates are in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point<T: Copy = f64> {
    /// Horizontal position.
    pub x: T,
    pub(crate) y: T,
    #[allow(dead_code)]
    label: Option<Label>,
}

pub struct Meters(pub f64, crate::units::Scale);

pub(super) struct Marker;

/// Shapes the renderer can draw.
pub enum Shape {
    Circle { center: Point, radius: f64 },
    /// An axis-aligned rectangle.
    Rect(Point, Point),
    Empty = 7,
}

#[repr(C)]
union Bits {
    int: u32,
    float: f32,
}

/// Something with an area.
pub trait Area: Display + Send where Self: Sized {
    type Unit: Copy;
    const SIDES: usize;
    const ORIGIN: Point = Point::ORIGIN;
    /// The area in square units.
    fn area(&self) -> f64;
    fn describe(&self) -> String {
        format!("{}", self.area())
    }
    fn unit() -> Self::Unit;
}

pub type Polygon<'a> = &'a [Point];

pub const MAX_POINTS: usize = 1024;
static mut COUNTER: u64 = 0;

/// Builds a unit square.
pub async unsafe fn unit_square<S: Into<Scale>>(scale: S) -> Result<Vec<Point>, Error> {
    let origin = Point { x: 0.0, y: 0.0, label: None };
    helpers::check(&origin);
    Ok(vec![origin])
}

#[cfg(unix)]
fn platform() -> &'static str {
    "unix"
}

#[cfg(windows)]
fn platform() -> &'static str {
    "windows"
}

pub(in crate::render) mod helpers {
    //! Internal helpers.

    use super::Point;

    pub fn check(point: &Point) -> bool {
        point.x >= 0.0
    }

    mod deep {
        pub struct Hidden;
    }
}

#[path = "platform_unix.rs"]
mod platform_impl;

extern "C" {
    fn abs(input: i32) -> i32;
}

lazy_static::lazy_static! {
    static ref TABLE: Vec<u8> = Vec::new();
}

macro_rules! square {
    ($x:expr) => {
        $x * $x
    };
}
