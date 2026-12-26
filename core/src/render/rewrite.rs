//! Content, structure and objects changed in place, for redactions and edits alike
//! (ISO 32000-2:2020, 7.8, 8.10, 14.6, 14.7).

pub(super) mod content;
pub(super) mod copy;
pub(super) mod number;
pub(super) mod show;
pub(super) mod stage;
pub(super) mod structure;

use alloc::sync::Arc;
use core::cell::{Cell, RefCell};

use crate::overlay::{Overlay, Reading};
use crate::render::geometry::{Area, Matrix};
use crate::render::job::{Job, Pace};
use crate::render::plane::Planes;
use crate::rendering::RenderUsage;
use crate::store::Objects;

/// A job of `objects` and `overlay` that paints nothing, paced by `pace`.
pub(super) fn job<'job>(
    objects: Objects<'job>,
    (overlay, pace): (&Arc<Overlay>, &'job Pace<'job>),
) -> Job<'job> {
    Job {
        area: Area::default(),
        beside: Cell::new(0),
        damaged: Cell::new(false),
        device: Matrix::identity(),
        known: RefCell::default(),
        lent: RefCell::default(),
        objects,
        overlay: Reading::new(overlay),
        pace,
        page: Area::default(),
        planes: Planes::new(true, pace.operation),
        refused: Cell::new(false),
        sharing: Cell::new(false),
        usage: RenderUsage::Display,
        work: pace.work,
    }
}
