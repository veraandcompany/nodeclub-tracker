//! Wrapped share-card rasterizer: SVG (built pure in `nodeclub_core::wrapped`)
//! → PNG bytes → `~/Downloads`.
//!
//! resvg is already in the dependency graph via gpui (the workspace pins
//! unify them), so this adds a call site, not new linked code. System fonts
//! load lazily on first use — `load_system_fonts` walks the font directories
//! and must not run at launch.

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

/// System font database, loaded once on first rasterization.
static SYSTEM_FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

/// Rasterize an SVG document to PNG bytes at the SVG's own pixel size.
/// Degrades to `None` on any failure (bad SVG, no fonts, encoder error) —
/// the share page keeps the text summary regardless.
pub fn render_png(svg: &str) -> Option<Vec<u8>> {
    let options = usvg::Options {
        fontdb: Arc::clone(&SYSTEM_FONTS),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).ok()?;
    let size = tree.size();
    let (width, height) = (size.width() as u32, size.height() as u32);
    if width == 0 || height == 0 {
        return None;
    }
    let mut pixmap = Pixmap::new(width, height)?;
    let mut surface = pixmap.as_mut();
    resvg::render(&tree, Transform::identity(), &mut surface);
    pixmap.encode_png().ok()
}

/// Save the PNG to `~/Downloads/NodeClubWrapped-<year>.png` and open it in
/// the default viewer (Preview), so the download has immediate visible
/// feedback. Returns the written path.
pub fn save_and_open(png: &[u8], year: i32) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let path = home
        .join("Downloads")
        .join(format!("NodeClubWrapped-{year}.png"));
    std::fs::write(&path, png).ok()?;
    let _ = std::process::Command::new("open").arg(&path).status();
    Some(path)
}
