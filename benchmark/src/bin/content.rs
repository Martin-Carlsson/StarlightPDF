//! Times rendering 50,000 groups of 9 operators, each building a path and painting nothing.

#[path = "../render.rs"]
mod render;

/// Runs the case.
///
/// # Errors
///
/// If it fails.
fn main() -> benchmark::Made<()> {
    render::page(72)
}
