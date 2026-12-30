//! Mesh shadings a mark meets, copied without each triangle or patch whose control points' hull
//! meets one; those left are read as before (ISO 32000-2:2020, 8.7.4.5.5 to 8.7.4.5.8).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;

use crate::deflate::Deflate;
use crate::objects::ObjectId;
use crate::overlay::{Data, Object};
use crate::render::colour;
use crate::render::data::{self, Resolved};
use crate::render::fixed::{Fixed, quotient};
use crate::render::function::VALUES;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::Run;
use crate::render::interpret::state::Fill;
use crate::render::job::Job;
use crate::render::redact::marks::{self, Marks};
use crate::render::redact::shared::held;
use crate::render::rewrite::stage::Stage;
use crate::render::shading::{self, Reading, Writing, top};
use crate::{ErrorCode, PdfError};

/// A vertex of no colour at the origin.
const BLANK: Vertex = Vertex {
    colour: [0; VALUES],
    place: [0; 2],
};

/// The message for data the renderer stops in.
const DAMAGED: &str = "a mesh shading's data is damaged";

/// The bits of a coordinate, matrix term or `Decode` end past which it may be clamped to the
/// fixed-point range, or overflow a hull test: an item with one meets every mark.
const FAR: i128 = 1 << 62_u32;

/// Work of a number read or written.
const FIELD_WORK: u64 = 4;

/// Half of the last bit a product keeps.
const HALF: i128 = 1 << 31_u32;

/// Keys a copy leaves out: its data is new (7.3.8.2).
const LEFT_OUT: [&[u8]; 7] = [
    b"DL",
    b"DecodeParms",
    b"F",
    b"FDecodeParms",
    b"FFilter",
    b"Filter",
    b"Length",
];

/// Work of a point placed and hulled.
const POINT_WORK: u64 = 8;

/// The points of each edge of a patch a flag names, in the stream's order (8.7.4.5.7).
const ROUND: usize = 12;

/// The bits of a lattice's copy's flags.
const WIDE_FLAG: u32 = 8;

/// A mesh read, its items copied but those a mark meets.
struct Copying<'run, 'data> {
    /// The job.
    job: &'run Job<'data>,
    /// The last triangle written.
    last: Option<[Vertex; 3]>,
    /// Its layout.
    layout: &'run Layout,
    /// The marks.
    marks: &'run Marks,
    /// The map from its space to default user space.
    matrix: Matrix,
    /// The data written.
    out: Vec<u8>,
    /// The data.
    reading: Reading<'data>,
    /// It left out an item or data past where the renderer stops.
    removed: bool,
    /// The bytes it may write.
    room: u64,
    /// The copy.
    writing: Writing,
}

impl Copying<'_, '_> {
    /// Whether an item begins: the data does not end here.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn begun(&mut self) -> Result<bool, PdfError> {
        let Some(head) = self.reading.byte()? else {
            return Ok(false);
        };
        (self.reading.held, self.reading.count) = (u64::from(head), 8);
        Ok(true)
    }

    /// The next colour.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn colour(&mut self) -> Result<[u32; VALUES], PdfError> {
        let mut colour = [0; VALUES];
        for slot in colour.iter_mut().take(self.layout.values) {
            *slot = self.number(self.layout.component)?;
        }
        Ok(colour)
    }

    /// Commits the item written to the copy.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the room the stage has left.
    fn commit(&mut self) -> Result<(), PdfError> {
        self.writing.align();
        let (job, out, room) = (self.job, &mut self.out, self.room);
        self.writing
            .commit(&mut |bytes: &[u8]| put(job, out, bytes, room))
    }

    /// Where `place` is in its space, in bits, unclamped.
    fn decoded(&self, place: [u32; 2]) -> [i128; 2] {
        let width = self.layout.coordinate;
        let mut found = [0; 2];
        for ((slot, raw), [low, high]) in found.iter_mut().zip(place).zip(self.layout.decode) {
            let (from, to) = (i128::from(low.bits()), i128::from(high.bits()));
            let way = to.saturating_sub(from).saturating_mul(i128::from(raw));
            let moved = quotient(way, i128::from(top(width))).unwrap_or_default();
            *slot = from.saturating_add(moved);
        }
        found
    }

    /// Copies the type 4 triangles, each as the renderer reads it (8.7.4.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, a bad flag or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn free(&mut self) -> Result<(), PdfError> {
        let malformed = || self.job.objects.malformed();
        let (mut corners, mut started) = ([BLANK; 3], false);
        while self.begun()? {
            let flag = self.number(self.layout.flag)?;
            if flag > 2 {
                return Err(malformed());
            }
            let next = self.vertex()?;
            let [first, second, third] = corners;
            corners = match flag {
                0 => {
                    let mut fresh = [next; 3];
                    for slot in fresh.iter_mut().skip(1) {
                        let _flag: u32 = self.number(self.layout.flag)?;
                        *slot = self.vertex()?;
                    }
                    started = true;
                    fresh
                }
                1 if started => [second, third, next],
                2 if started => [first, third, next],
                _ => return Err(malformed()),
            };
            self.triangle(&corners)?;
        }
        Ok(())
    }

    /// Copies the type 5 lattice's triangles, its row held as the renderer holds it, as type 4
    /// triangles (8.7.4.5.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, a bad flag, an unfinished row or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn lattice(&mut self) -> Result<(), PdfError> {
        let job = self.job;
        let (per_row, stride) = (self.layout.row, self.layout.values.saturating_add(2));
        let row = per_row.saturating_mul(stride);
        job.fits(u64::try_from(row.saturating_mul(size_of::<u32>())).unwrap_or(u64::MAX))?;
        let mut held: Vec<u32> = Vec::new();
        held.try_reserve_exact(row)
            .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, job.objects.operation()))?;
        let at = |line: &[u32], index: usize| {
            let start = index.saturating_mul(stride);
            line.get(start..start.saturating_add(stride)).map(unpacked)
        };
        let (mut before, mut column, mut later) = (BLANK, 0_usize, false);
        while self.begun()? {
            let next = self.vertex()?;
            if later {
                let above = at(&held, column).unwrap_or(before);
                if let Some(beside) = column.checked_sub(1).and_then(|index| at(&held, index)) {
                    self.triangle(&[before, above, beside])?;
                    self.triangle(&[above, beside, next])?;
                }
                before = above;
                let start = column.saturating_mul(stride);
                if let Some(slot) = held.get_mut(start..start.saturating_add(stride)) {
                    for (place, value) in slot.iter_mut().zip(packed(&next, stride)) {
                        *place = value;
                    }
                }
            } else {
                held.extend(packed(&next, stride));
            }
            column = column.saturating_add(1);
            if column >= per_row {
                (column, later) = (0, true);
            }
        }
        if column > 0 {
            return Err(job.objects.malformed());
        }
        Ok(())
    }

    /// Whether the hull of `points`, in its space in bits, meets a mark; so does one that may be
    /// clamped, where other readers draw it unclamped.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn meets(&self, points: &[[i128; 2]]) -> Result<bool, PdfError> {
        let count = u64::try_from(points.len()).unwrap_or(u64::MAX);
        self.job.spend(count.saturating_mul(POINT_WORK))?;
        let far = |bits: i128| !(-FAR..FAR).contains(&bits);
        let terms = self.matrix.terms.map(|term| i128::from(term.bits()));
        let ends = self.layout.decode.iter().flatten();
        if terms
            .into_iter()
            .chain(ends.map(|end| i128::from(end.bits())))
            .any(far)
        {
            return Ok(true);
        }
        let [aa, bb, cc, dd, ee, ff] = terms;
        let product =
            |value: i128, term: i128| value.saturating_mul(term).saturating_add(HALF) >> 32_u32;
        let mut placed = Vec::new();
        for &[across, down] in points {
            let left = product(across, aa)
                .saturating_add(product(down, cc))
                .saturating_add(ee);
            let up = product(across, bb)
                .saturating_add(product(down, dd))
                .saturating_add(ff);
            if [across, down, left, up].into_iter().any(far) {
                return Ok(true);
            }
            let (Ok(x), Ok(y)) = (i64::try_from(left), i64::try_from(up)) else {
                return Ok(true);
            };
            placed.push(Point {
                across: Fixed::from_bits(x),
                down: Fixed::from_bits(y),
            });
        }
        self.marks.meets(self.job, &marks::hull(placed))
    }

    /// The next number of `width` bits; past the end the data is damaged.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn number(&mut self, width: u32) -> Result<u32, PdfError> {
        self.job.spend(FIELD_WORK)?;
        self.reading
            .field(width)?
            .ok_or_else(|| self.job.objects.malformed())
    }

    /// Whether the hull of `patch`'s control points, the first `given` of them read and those a
    /// Coons patch's edges imply, meets a mark (8.7.4.5.7, 8.7.4.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn patched(&self, patch: &Patch, given: usize) -> Result<bool, PdfError> {
        let mut points: Vec<[i128; 2]> = patch
            .points
            .iter()
            .take(given)
            .map(|place| self.decoded(*place))
            .collect();
        if given == ROUND {
            let inner = shading::raised(&points);
            points.extend(inner);
        }
        self.meets(&points)
    }

    /// Copies the Coons or tensor-product patches, each as the renderer reads it: one a mark meets
    /// left out, one after it written whole (8.7.4.5.7, 8.7.4.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data, a bad flag or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn patches(&mut self) -> Result<(), PdfError> {
        let malformed = || self.job.objects.malformed();
        let given = if self.layout.kind == 6 { ROUND } else { 16 };
        let mut patch = Patch {
            colours: [[0; VALUES]; 4],
            points: [[0; 2]; 16],
        };
        let (mut started, mut written) = (false, false);
        while self.begun()? {
            let flag = usize::try_from(self.number(self.layout.flag)?).unwrap_or(usize::MAX);
            if flag > 3 || (flag > 0 && !started) {
                return Err(malformed());
            }
            started = true;
            let (known, coloured) = if flag > 0 { (4, 2) } else { (0, 0) };
            // The edge it shares becomes its first.
            let before = patch;
            for (offset, slot) in patch.points.iter_mut().take(known).enumerate() {
                let index = flag.saturating_mul(3).saturating_add(offset);
                let found = index
                    .checked_rem(ROUND)
                    .and_then(|at| before.points.get(at));
                *slot = found.copied().unwrap_or_default();
            }
            for (offset, slot) in patch.colours.iter_mut().take(coloured).enumerate() {
                let found = flag
                    .saturating_add(offset)
                    .checked_rem(4)
                    .and_then(|at| before.colours.get(at));
                *slot = found.copied().unwrap_or([0; VALUES]);
            }
            for index in known..given {
                let place = self.place()?;
                if let Some(slot) = patch.points.get_mut(index) {
                    *slot = place;
                }
            }
            for index in coloured..4 {
                let colour = self.colour()?;
                if let Some(slot) = patch.colours.get_mut(index) {
                    *slot = colour;
                }
            }
            self.reading.count = 0;
            if self.patched(&patch, given)? {
                (self.removed, written) = (true, false);
                continue;
            }
            // One after a patch left out has no edge to share.
            let (shared, fresh) = if written { (known, coloured) } else { (0, 0) };
            self.writing.put(
                if written {
                    u32::try_from(flag).unwrap_or(0)
                } else {
                    0
                },
                self.layout.flag,
            );
            for point in patch.points.iter().take(given).skip(shared) {
                self.put_place(*point);
            }
            for colour in patch.colours.iter().skip(fresh) {
                self.put_colour(colour);
            }
            self.commit()?;
            written = true;
        }
        Ok(())
    }

    /// The next coordinates.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn place(&mut self) -> Result<[u32; 2], PdfError> {
        let width = self.layout.coordinate;
        Ok([self.number(width)?, self.number(width)?])
    }

    /// Writes `colour`.
    fn put_colour(&mut self, colour: &[u32; VALUES]) {
        for value in colour.iter().take(self.layout.values) {
            self.writing.put(*value, self.layout.component);
        }
    }

    /// Writes `place`.
    fn put_place(&mut self, place: [u32; 2]) {
        for value in place {
            self.writing.put(value, self.layout.coordinate);
        }
    }

    /// Writes `vertex` with `flag`, of the copy's width, as an item.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the room the stage has left.
    fn put_vertex(&mut self, flag: u32, vertex: &Vertex) -> Result<(), PdfError> {
        let width = if self.layout.kind == 5 {
            WIDE_FLAG
        } else {
            self.layout.flag
        };
        self.writing.put(flag, width);
        self.put_place(vertex.place);
        self.put_colour(&vertex.colour);
        self.commit()
    }

    /// Copies `corners`, a triangle, unless a mark meets it: by flag 1 or 2 where it follows the
    /// last written as those take it, else whole (8.7.4.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the work limit or the room the stage has left, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn triangle(&mut self, corners: &[Vertex; 3]) -> Result<(), PdfError> {
        let points = corners.map(|corner| self.decoded(corner.place));
        if self.meets(&points)? {
            (self.removed, self.last) = (true, None);
            return Ok(());
        }
        let [one, two, ref three] = *corners;
        match self.last {
            Some([_, second, third]) if one == second && two == third => {
                self.put_vertex(1, three)?;
            }
            Some([first, _, third]) if one == first && two == third => {
                self.put_vertex(2, three)?;
            }
            Some(_) | None => {
                for corner in corners {
                    self.put_vertex(0, corner)?;
                }
            }
        }
        self.last = Some(*corners);
        Ok(())
    }

    /// The next vertex, which ends its item.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged data or data that ends early, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn vertex(&mut self) -> Result<Vertex, PdfError> {
        let place = self.place()?;
        let colour = self.colour()?;
        self.reading.count = 0;
        Ok(Vertex { colour, place })
    }
}

/// The copies of meshes made, none where no mark meets one, by what each is made for.
pub(super) type Decided = BTreeMap<Placed, Option<ObjectId>>;

/// What a mesh's dictionary gives its data's layout, as the renderer reads it.
struct Layout {
    /// The bits of a component.
    component: u32,
    /// The bits of a coordinate.
    coordinate: u32,
    /// What its coordinates decode to, across and down.
    decode: [[Fixed; 2]; 2],
    /// The bits of a flag; none in type 5.
    flag: u32,
    /// The type, 4 to 7.
    kind: i64,
    /// The vertices of a row in type 5.
    row: usize,
    /// The components of a colour.
    values: usize,
}

/// A patch: its points and the colours at its corners, as read.
#[derive(Clone, Copy)]
struct Patch {
    /// The colours.
    colours: [[u32; VALUES]; 4],
    /// The points, in the stream's order.
    points: [[u32; 2]; 16],
}

/// What a mesh's copy is made for: its shading and the map from its space to default user space.
pub(super) type Placed = ((u32, u16), [i64; 6]);

/// A vertex: its coordinates and colour, as read.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Vertex {
    /// The colour.
    colour: [u32; VALUES],
    /// The coordinates.
    place: [u32; 2],
}

/// The copy of the mesh `shading`, drawn under `matrix` from its space to default user space,
/// without each triangle or patch whose control points' hull meets `marks`.
///
/// It is staged in `stage`; none where it has none. Fails [`ErrorCode::Unsupported`] where its dictionary or data cannot
/// be read (8.7.4.5.5 to 8.7.4.5.8).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a dictionary or data it cannot read or an unknown filter, [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn copied(
    run: &mut Run<'_, '_>,
    (marks, stage): (&Marks, &mut Stage),
    (shading, matrix): (&Resolved, &Matrix),
) -> Result<Option<ObjectId>, PdfError> {
    let job = run.job;
    let owner = shading.value();
    let layout = match laid(run, shading) {
        Err(error) if error.code() == ErrorCode::Malformed => return Err(job.unsupported()),
        other => other?,
    };
    let opened = match data::open(job, &mut run.caches.streams, shading) {
        Err(error) if error.code() == ErrorCode::Malformed => return Err(job.unsupported()),
        other => other?,
    };
    let mut packed = Vec::new();
    let deflate = Deflate::new(&mut packed);
    let mut copy = Copying {
        job,
        last: None,
        layout: &layout,
        marks,
        matrix: *matrix,
        out: Vec::new(),
        reading: Reading {
            colours: 0,
            count: 0,
            data: opened,
            held: 0,
        },
        removed: false,
        room: stage.room(job),
        writing: Writing {
            count: 0,
            deflate,
            flate: true,
            held: 0,
            item: Vec::new(),
            packed,
            plain: 0,
        },
    };
    let read = match layout.kind {
        4 => copy.free(),
        5 => copy.lattice(),
        _ => copy.patches(),
    };
    // What follows where the renderer stops is not drawn, and goes.
    if job.tolerate(read, "8.7.4.5", DAMAGED)?.is_none() {
        copy.removed = true;
    }
    if !copy.removed {
        return Ok(None);
    }
    let (mut out, room) = (copy.out, copy.room);
    copy.writing
        .finish(&mut |bytes: &[u8]| put(job, &mut out, bytes, room))?;
    let entries = data::pairs(owner).map_or_else(Vec::new, |listed| {
        listed
            .iter()
            .filter(|pair| !LEFT_OUT.contains(&pair.0.as_slice()))
            .cloned()
            .collect()
    });
    let mut made = Object::Stream(entries, Box::new(Data::Bytes(Arc::from(out))));
    made.set(b"Filter", Some(Object::Name(b"FlateDecode".to_vec())));
    if layout.kind == 5 {
        made.set(b"ShadingType", Some(Object::Integer(4)));
        made.set(b"VerticesPerRow", None);
        made.set(b"BitsPerFlag", Some(Object::Integer(i64::from(WIDE_FLAG))));
    }
    stage.add(job, made).map(Some)
}

/// The copy of the mesh `shading` drawn under `matrix`, as [`copied`] makes it, each made once in
/// `decided`; fails [`ErrorCode::Unsupported`] as it does, or where `shading` is no object.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] as [`copied`] fails so or where `shading` is no object, else as it: [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn decide(
    run: &mut Run<'_, '_>,
    (marks, stage, decided): (&Marks, &mut Stage, &mut Decided),
    (shading, matrix): (&Resolved, &Matrix),
) -> Result<Option<ObjectId>, PdfError> {
    let key = placed(shading, matrix).ok_or_else(|| run.job.unsupported())?;
    if let Some(found) = decided.get(&key) {
        return Ok(*found);
    }
    let made = copied(run, (marks, stage), (shading, matrix))?;
    let _none: Option<Option<ObjectId>> = decided.insert(key, made);
    Ok(made)
}

/// Whether `shading` is a mesh (8.7.4.5.5 to 8.7.4.5.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn is(job: &Job<'_>, shading: &Object) -> Result<bool, PdfError> {
    let kind = data::entry(job, shading, b"ShadingType")?;
    Ok(matches!(*kind.value(), Object::Integer(4..=7)))
}

/// The layout of the mesh `shading`, as the renderer reads it; malformed where it reads none
/// (8.7.4.5.5 to 8.7.4.5.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or no layout, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn laid(run: &mut Run<'_, '_>, shading: &Resolved) -> Result<Layout, PdfError> {
    let job = run.job;
    let owner = shading.value();
    let broken = || job.objects.malformed();
    let Object::Integer(kind @ 4..=7) = *data::entry(job, owner, b"ShadingType")?.value() else {
        return Err(broken());
    };
    if !matches!(*owner, Object::Stream(..)) {
        return Err(broken());
    }
    let function = data::entry(job, owner, b"Function")?;
    let values = if matches!(*function.value(), Object::Null) {
        let family = data::entry(job, owner, b"ColorSpace")?;
        colour::resolve(job, &mut run.caches.spaces, &run.scope, &family)?.components()
    } else {
        1
    };
    let widths = shading::widths(job, owner, kind)?.ok_or_else(broken)?;
    if values > VALUES || !widths.holds(values) {
        return Err(broken());
    }
    let pairs = shading::mesh_decode(job, owner, values.saturating_add(2))?;
    let pair = |axis: usize| pairs.get(axis).copied().unwrap_or_default();
    Ok(Layout {
        component: widths.component,
        coordinate: widths.coordinate,
        decode: [pair(0), pair(1)],
        flag: widths.flag,
        kind,
        row: widths.row,
        values,
    })
}

/// `vertex` as the `stride` numbers a lattice's row holds.
fn packed(vertex: &Vertex, stride: usize) -> impl Iterator<Item = u32> + '_ {
    vertex
        .place
        .iter()
        .chain(&vertex.colour)
        .copied()
        .take(stride)
}

/// What a copy of the mesh `shading` drawn under `matrix` is made for; none where it is no object.
pub(super) fn placed(shading: &Resolved, matrix: &Matrix) -> Option<Placed> {
    shading
        .id()
        .map(|id| (held(id), matrix.terms.map(Fixed::bits)))
}

/// Adds `bytes` to `out`, within `room` bytes.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `room` bytes.
fn put(job: &Job<'_>, out: &mut Vec<u8>, bytes: &[u8], room: u64) -> Result<(), PdfError> {
    out.extend_from_slice(bytes);
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > room {
        return Err(job.limit());
    }
    Ok(())
}

/// Where `paint` is a shading pattern of a mesh: the pattern, its shading and the map from the
/// shading's space to default user space, in the space of the stream that selected it.
///
/// That is where the renderer paints it (8.7.3.1, 8.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn selected(
    job: &Job<'_>,
    paint: &Fill,
) -> Result<Option<(Resolved, Resolved, Matrix)>, PdfError> {
    let Fill::Pattern(ref found) = *paint else {
        return Ok(None);
    };
    let pattern = data::followed(job, &found.pattern)?;
    let owner = pattern.value();
    let kind = data::entry(job, owner, b"PatternType")?;
    let shading = data::entry(job, owner, b"Shading")?;
    if !matches!(*kind.value(), Object::Integer(2)) || !is(job, shading.value())? {
        return Ok(None);
    }
    let base = found
        .parent
        .as_ref()
        .map_or_else(Matrix::identity, |parent| parent.matrix);
    let matrix = data::matrix(job, owner, b"Matrix")?.then(&base);
    Ok(Some((pattern, shading, matrix)))
}

/// The vertex a lattice's row holds as `numbers`.
fn unpacked(numbers: &[u32]) -> Vertex {
    let mut vertex = BLANK;
    for (slot, value) in vertex
        .place
        .iter_mut()
        .chain(vertex.colour.iter_mut())
        .zip(numbers)
    {
        *slot = *value;
    }
    vertex
}
