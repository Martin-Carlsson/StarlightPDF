//! Times rendering a page of 62 lines of 14 words.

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
