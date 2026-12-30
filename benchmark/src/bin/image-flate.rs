//! Times rendering an image under `FlateDecode` over the whole page.

#[path = "../render.rs"]
mod render;

/// Runs the case.
///
/// # Errors
///
/// If it fails.
fn main() -> benchmark::Made<()> {
    render::page(144)
}
