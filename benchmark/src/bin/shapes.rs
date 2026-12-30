//! Times rendering 5,000 opaque filled curves of 40 x 30 points.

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
