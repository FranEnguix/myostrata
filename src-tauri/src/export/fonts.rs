//! Fonts for rendering exports: the diagram's bundled fonts, the same files
//! the interface draws with, and the system's fonts only when a diagram has
//! characters the bundled ones lack.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use resvg::usvg::fontdb::Database;

pub const SANS: &str = "IBM Plex Sans";
pub const MONO: &str = "IBM Plex Mono";

const BUNDLED: [&[u8]; 5] = [
    include_bytes!("../../../public/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../../../public/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../../../public/fonts/IBMPlexSans-SemiBoldItalic.ttf"),
    include_bytes!("../../../public/fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../../../public/fonts/IBMPlexMono-Italic.ttf"),
];

fn base() -> Database {
    let mut database = Database::new();
    for data in BUNDLED {
        database.load_font_data(data.to_vec());
    }
    database.set_sans_serif_family(SANS);
    database.set_serif_family(SANS);
    database.set_monospace_family(MONO);
    database
}

/// The bundled fonts only.
pub fn bundled() -> Arc<Database> {
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    FONTS.get_or_init(|| Arc::new(base())).clone()
}

/// The bundled fonts first, then the system's, loaded once on first use.
pub fn with_system() -> Arc<Database> {
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut database = base();
            database.load_system_fonts();
            Arc::new(database)
        })
        .clone()
}

/// The characters of `characters` no face of `database` can draw
/// (whitespace and control characters aside).
pub fn missing(database: &Database, characters: &BTreeSet<char>) -> BTreeSet<char> {
    let mut left: BTreeSet<char> = characters
        .iter()
        .copied()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect();
    let ids: Vec<_> = database.faces().map(|face| face.id).collect();
    for id in ids {
        if left.is_empty() {
            break;
        }
        database.with_face_data(id, |data, index| {
            if let Ok(face) = ttf_parser::Face::parse(data, index) {
                left.retain(|c| face.glyph_index(*c).is_none());
            }
        });
    }
    left
}

/// The fonts an export renders with.
#[derive(Clone)]
pub struct FontChoice {
    pub database: Arc<Database>,
    /// Characters the bundled fonts lack.
    pub fallback: usize,
    /// Characters no available font has; they are left out of PNG and PDF.
    pub missing: usize,
}

pub fn choose(characters: &BTreeSet<char>) -> FontChoice {
    let bundled = bundled();
    let gaps = missing(&bundled, characters);
    if gaps.is_empty() {
        return FontChoice {
            database: bundled,
            fallback: 0,
            missing: 0,
        };
    }
    let system = with_system();
    let still = missing(&system, &gaps);
    FontChoice {
        database: system,
        fallback: gaps.len(),
        missing: still.len(),
    }
}
