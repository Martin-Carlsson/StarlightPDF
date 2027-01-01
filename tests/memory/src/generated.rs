//! Virtual files generated on the fly from their parts, and page trees to fill them.

use core::fmt::{self, Debug, Formatter};
use std::io::{self, Cursor, Write as _};

use starlightpdf::input::ReadAt;

/// Kids of a page tree node.
pub const FANOUT: u64 = 64;

/// Bytes a record renders into.
const LINE: usize = 1_024;

/// Bytes of a page tree node object, padded with spaces.
pub const NODE: u64 = 1_024;

/// Literal bytes.
struct Bytes(Vec<u8>);

impl Part for Bytes {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let rest = self.0.get(usize::try_from(at).ok()?..)?;
        let count = rest.len().min(out.len());
        out.get_mut(..count)?.copy_from_slice(rest.get(..count)?);
        Some(count)
    }

    fn length(&self) -> Option<u64> {
        u64::try_from(self.0.len()).ok()
    }
}

/// A range of a virtual file.
pub trait Part: Send + Sync {
    /// Writes bytes from `at` into the start of `out`, returning how many: at least one.
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize>;

    /// Bytes of the range.
    fn length(&self) -> Option<u64>;
}

/// Fixed-width records.
pub struct Records {
    /// Records.
    count: u64,
    /// The text of each.
    render: Render,
    /// Bytes of each.
    width: u64,
}

impl Records {
    /// `count` records of `width` bytes, each `render`ed from its index and padded with spaces.
    #[must_use = "it has no effect but its result"]
    pub fn new(count: u64, width: u64, render: Render) -> Self {
        Self {
            count,
            render,
            width,
        }
    }
}

impl Debug for Records {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Records")
            .field("count", &self.count)
            .field("width", &self.width)
            .finish_non_exhaustive()
    }
}

impl Part for Records {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let mut bytes = [b' '; LINE];
        let mut line = Cursor::new(bytes.as_mut_slice());
        (self.render)(at.checked_div(self.width)?, &mut line).ok()?;
        let width = usize::try_from(self.width).ok()?;
        if usize::try_from(line.position()).ok()? > width {
            return None;
        }
        let within = usize::try_from(at.checked_rem(self.width)?).ok()?;
        let rest = bytes.get(within..width)?;
        let count = rest.len().min(out.len());
        out.get_mut(..count)?.copy_from_slice(rest.get(..count)?);
        Some(count)
    }

    fn length(&self) -> Option<u64> {
        self.count.checked_mul(self.width)
    }
}

/// A record's text from its index.
pub type Render = Box<dyn Fn(u64, &mut Cursor<&mut [u8]>) -> io::Result<()> + Send + Sync>;

/// A page tree of `leaves` pages, nodes of [`FANOUT`] kids (ISO 32000-2:2020, 7.7.3.2); pages
/// are objects 1 to `leaves`, then nodes bottom level first, the root last.
#[derive(Debug)]
pub struct Tree {
    /// Pages.
    leaves: u64,
    /// Nodes per level, bottom up; the last level is the root.
    levels: Vec<u64>,
}

impl Tree {
    /// Pages under node `index` of `level`.
    fn count(&self, level: usize, index: u64) -> Option<u64> {
        let span = FANOUT.checked_pow(u32::try_from(level).ok()?)?;
        let first = index.checked_mul(span)?;
        first.checked_add(span)?.min(self.leaves).checked_sub(first)
    }

    /// The object number of item `index` of `level`; level 0 holds the pages.
    fn id(&self, level: usize, index: u64) -> Option<u64> {
        let Some(above) = level.checked_sub(1) else {
            return index.checked_add(1);
        };
        let mut below = self.leaves.checked_add(1)?;
        for &nodes in self.levels.get(..above)? {
            below = below.checked_add(nodes)?;
        }
        below.checked_add(index)
    }

    /// Pages.
    #[must_use = "it has no effect but its result"]
    pub const fn leaves(&self) -> u64 {
        self.leaves
    }

    /// The tree of `leaves` pages.
    #[must_use = "it has no effect but its result"]
    pub fn new(leaves: u64) -> Option<Self> {
        let mut levels = Vec::new();
        let mut below = leaves;
        loop {
            let nodes = below
                .checked_add(FANOUT.checked_sub(1)?)?
                .checked_div(FANOUT)?;
            levels.push(nodes);
            if nodes <= 1 {
                return Some(Self { leaves, levels });
            }
            below = nodes;
        }
    }

    /// Renders node `record`, counted over all levels bottom up; the root holds the media box
    /// `[0 0 612 792]`.
    ///
    /// # Errors
    ///
    /// If a number overflows or the object does not fit in `line`.
    pub fn node(&self, record: u64, line: &mut Cursor<&mut [u8]>) -> io::Result<()> {
        let mut level = 1_usize;
        let mut index = record;
        for &nodes in &self.levels {
            if index < nodes {
                break;
            }
            index = index.checked_sub(nodes).ok_or_else(overflow)?;
            level = level.checked_add(1).ok_or_else(overflow)?;
        }
        let number = self.id(level, index).ok_or_else(overflow)?;
        write!(line, "{number} 0 obj\n<< /Type /Pages ")?;
        if level == self.levels.len() {
            line.write_all(b"/MediaBox [0 0 612 792] ")?;
        } else {
            let parent = self
                .id(
                    level.checked_add(1).ok_or_else(overflow)?,
                    index.checked_div(FANOUT).ok_or_else(overflow)?,
                )
                .ok_or_else(overflow)?;
            write!(line, "/Parent {parent} 0 R ")?;
        }
        let count = self.count(level, index).ok_or_else(overflow)?;
        write!(line, "/Count {count} /Kids [")?;
        let child = level.checked_sub(1).ok_or_else(overflow)?;
        let children = match child.checked_sub(1) {
            Some(lower) => *self.levels.get(lower).ok_or_else(overflow)?,
            None => self.leaves,
        };
        let first = index.checked_mul(FANOUT).ok_or_else(overflow)?;
        let end = first
            .checked_add(FANOUT)
            .ok_or_else(overflow)?
            .min(children);
        for kid in first..end {
            let kid_number = self.id(child, kid).ok_or_else(overflow)?;
            write!(line, "{kid_number} 0 R ")?;
        }
        line.write_all(b"] >>\nendobj\n")
    }

    /// Nodes in all.
    #[must_use = "it has no effect but its result"]
    pub fn nodes(&self) -> Option<u64> {
        self.levels
            .iter()
            .try_fold(0_u64, |sum, &nodes| sum.checked_add(nodes))
    }

    /// The object number of page `index`'s parent node.
    #[must_use = "it has no effect but its result"]
    pub fn parent(&self, index: u64) -> Option<u64> {
        self.id(1, index.checked_div(FANOUT)?)
    }

    /// The root node's object number.
    #[must_use = "it has no effect but its result"]
    pub fn root(&self) -> Option<u64> {
        self.leaves.checked_add(self.nodes()?)
    }
}

/// A file generated on the fly from its parts.
#[derive(Default)]
pub struct Virtual {
    /// Each part and where it starts.
    parts: Vec<(u64, Box<dyn Part>)>,
    /// Bytes in all.
    size: u64,
}

impl Virtual {
    /// Writes bytes from `at` into the start of `out`, returning how many: at least one.
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let found = self.parts.iter().rev().find(|part| part.0 <= at)?;
        let count = found.1.fill(at.checked_sub(found.0)?, out)?;
        (count > 0).then_some(count)
    }

    /// Bytes in all.
    #[must_use = "it has no effect but its result"]
    pub const fn length(&self) -> u64 {
        self.size
    }

    /// Appends `part`, returning where it starts.
    pub fn push(&mut self, part: Box<dyn Part>) -> Option<u64> {
        let start = self.size;
        self.size = start.checked_add(part.length()?)?;
        self.parts.push((start, part));
        Some(start)
    }

    /// Appends `text`, returning where it starts.
    pub fn text(&mut self, text: String) -> Option<u64> {
        self.push(Box::new(Bytes(text.into_bytes())))
    }
}

impl Debug for Virtual {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Virtual")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl ReadAt for Virtual {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let mut done = 0_usize;
        while let Some(rest) = buffer.get_mut(done..) {
            let at = u64::try_from(done)
                .ok()
                .and_then(|read| offset.checked_add(read))
                .ok_or_else(overflow)?;
            if rest.is_empty() || at >= self.size {
                break;
            }
            let count = self.fill(at, rest).ok_or_else(overflow)?;
            done = done.checked_add(count).ok_or_else(overflow)?;
        }
        Ok(done)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.size)
    }
}

/// The failure of an offset computation.
#[must_use = "it makes the error without raising it"]
pub fn overflow() -> io::Error {
    io::Error::other("offset overflow")
}
