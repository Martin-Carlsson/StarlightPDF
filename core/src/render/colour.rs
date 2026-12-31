//! Colour spaces and conversion to RGB (ISO 32000-2:2020, 8.6, 10.4).

mod cache;
mod cie;
mod icc;

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::{mem, slice};

use crate::overlay::Object;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::function::{self, Function, VALUES};
use crate::render::job::Job;
use crate::render::lent::Yielding;
use crate::render::{OPERATION, allocate};
use crate::{ErrorCode, PdfError, pull};
use cache::Held;

/// The bytes the caches hold.
const CACHE: u64 = 0x10_0000;

/// The most entries of a converter.
const CONVERTED: usize = 4096;

/// The entries of a converter at first; they double as it misses.
const CONVERTED_FIRST: usize = 64;

/// The inputs a converter holds.
const CONVERTER_INPUTS: usize = 0x4000;

/// How deep spaces nest.
const DEPTH: u8 = 8;

/// Two to the 64 over the golden ratio, to spread a converter's inputs.
const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// Work of looking a colour up in a converter: hashing and comparing.
const HIT_WORK: u64 = 2;

/// Work of a conversion that a converter does not hold.
const MISS_WORK: u64 = 3;

/// The most bytes of a profile.
const PROFILE: u64 = 0x40_0000;

/// Bytes a space holds besides its table and ranges.
const SPACE_SIZE: u64 = 256;

/// The last of the steps a smooth converter takes each component's range in, as a ramp does.
const STEPS: i64 = 4095;

/// A space whose profile is used.
struct Based {
    /// The profile.
    profile: Rc<icc::Profile>,
    /// What its inputs go from and to.
    ranges: Vec<[Fixed; 2]>,
}

impl Convert for Based {
    fn bytes(&self, beside: &Spaces) -> u64 {
        if beside.keeps(|spaces| {
            spaces.profiles.entries().values().any(|found| {
                found
                    .as_ref()
                    .is_some_and(|kept| Rc::ptr_eq(kept, &self.profile))
            })
        }) {
            0
        } else {
            self.profile.bytes().saturating_add(SPACE_SIZE)
        }
    }

    fn rgb(&self, job: &Job<'_>, values: &[Fixed], intent: Intent) -> Result<[u16; 3], PdfError> {
        job.spend(self.profile.work())?;
        let plain = [Fixed::default(), Fixed::from_i64(1)];
        let mut given = [0_i64; 4];
        for ((slot, &value), &range) in given.iter_mut().zip(values).zip(&self.ranges) {
            let part = if range == plain {
                value
            } else {
                function::interpolate(value, range, plain)
            };
            *slot = cie::sixteenths(part);
        }
        Ok(self.profile.rgb(given, intent))
    }

    fn work(&self) -> Option<u64> {
        Some(self.profile.work())
    }
}

/// Of a `CalRGB` space, each component's gamma and the rows of its map to linear sRGB, as
/// [`calibration`] gives them.
pub(crate) type CalRgb = ([Fixed; 3], [[Fixed; 3]; 3]);

/// `DeviceCMYK` (10.4.2).
struct Cmyk;

impl Convert for Cmyk {
    fn bytes(&self, _beside: &Spaces) -> u64 {
        0
    }

    fn rgb(&self, job: &Job<'_>, values: &[Fixed], _intent: Intent) -> Result<[u16; 3], PdfError> {
        let Some(&[cyan, magenta, yellow, black]) = values.first_chunk::<4>() else {
            return Err(job.objects.malformed());
        };
        let one = Fixed::from_i64(1);
        Ok([cyan, magenta, yellow].map(|ink| one.minus(ink.plus(black)).unit()))
    }

    fn work(&self) -> Option<u64> {
        Some(0)
    }
}

/// What turns a colour within its ranges into RGB.
trait Convert {
    /// The bytes it holds beside its space but what `beside`, keeping, holds, as counted while
    /// alive.
    fn bytes(&self, beside: &Spaces) -> u64;

    /// The colour `values` in RGB with `intent`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for too few values, or under strict when a tint transformation fails, [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn rgb(&self, job: &Job<'_>, values: &[Fixed], intent: Intent) -> Result<[u16; 3], PdfError>;

    /// The most work [`Self::rgb`] takes; `None` where not known.
    fn work(&self) -> Option<u64>;
}

/// Converts many colours of one space.
pub(crate) struct Converter {
    /// The colours converted, by slot; empty until the first.
    colours: Vec<Option<[u16; 3]>>,
    /// The intent.
    intent: Intent,
    /// What gave each slot's colour, a colour after the other.
    keys: Vec<Fixed>,
    /// The misses since the slots were made.
    misses: usize,
    /// The space.
    space: Rc<Space>,
    /// Each component is taken to the nearest of [`STEPS`], so that colours that vary
    /// continuously repeat.
    stepped: bool,
}

impl Converter {
    /// Holds `slots` colours, as many as it missed, so few for a small image; those held stay.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::BudgetExceeded`] when memory runs out.
    fn grow(&mut self, job: &Job<'_>, slots: usize) -> Result<(), PdfError> {
        let count = self.space.components();
        job.spend(u64::try_from(slots).unwrap_or(u64::MAX))?;
        let inputs = slots.saturating_mul(count);
        let mut keys = allocate::room(inputs, OPERATION)?;
        keys.resize(inputs, Fixed::default());
        let mut colours = allocate::room(slots, OPERATION)?;
        colours.resize(slots, None);
        let old = mem::take(&mut self.colours).into_iter();
        for (given, colour) in self.keys.chunks_exact(count.max(1)).zip(old) {
            let at = slot(given, slots);
            let start = at.saturating_mul(count);
            if let (Some(key), Some(kept)) = (
                keys.get_mut(start..start.saturating_add(count)),
                colours.get_mut(at),
            ) && colour.is_some()
            {
                key.copy_from_slice(given);
                *kept = colour;
            }
        }
        (self.keys, self.colours, self.misses) = (keys, colours, 0);
        Ok(())
    }

    /// The most work a colour of `space` takes, and that a converter's slots do; `None` where not
    /// known.
    pub(crate) fn most(space: &Space) -> Option<[u64; 2]> {
        let own = space.work()?;
        if space.direct {
            return Some([own, 0]);
        }
        let compared = u64::try_from(space.components() >> 2_u32).ok()?;
        let each = own.saturating_add(MISS_WORK).saturating_add(compared);
        // They double up to `CONVERTED`.
        let slots = u64::try_from(CONVERTED).ok()?.saturating_mul(2);
        Some([each, slots])
    }

    /// Converts colours of `space` with `intent`.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`]: [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn new(job: &Job<'_>, space: &Rc<Space>, intent: Intent) -> Result<Self, PdfError> {
        job.spend(1)?;
        Ok(Self {
            colours: Vec::new(),
            intent,
            keys: Vec::new(),
            misses: 0,
            space: Rc::clone(space),
            stepped: false,
        })
    }

    /// The colour `values` in RGB.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for too few values, or under strict when a tint transformation fails, [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::BudgetExceeded`] when memory runs out.
    pub(crate) fn rgb(&mut self, job: &Job<'_>, values: &[Fixed]) -> Result<[u16; 3], PdfError> {
        if self.space.direct {
            return self.space.rgb(job, values, self.intent);
        }
        let count = self.space.components();
        let mut stepped = [Fixed::default(); VALUES];
        let given = if self.stepped {
            let (Some(slots), Some(given)) = (stepped.get_mut(..count), values.get(..count)) else {
                return Err(job.objects.malformed());
            };
            for ((slot, &value), &range) in slots.iter_mut().zip(given).zip(&self.space.ranges) {
                *slot = step(value, range);
            }
            &*slots
        } else {
            values.get(..count).ok_or_else(|| job.objects.malformed())?
        };
        let most = CONVERTER_INPUTS
            .checked_div(count)
            .unwrap_or(1)
            .min(CONVERTED);
        let held = self.colours.len();
        if held == 0 || (self.misses >= held && held < most) {
            self.grow(
                job,
                held.saturating_mul(2)
                    .clamp(CONVERTED_FIRST.min(most), most),
            )?;
        }
        let at = slot(given, self.colours.len());
        let start = at.saturating_mul(count);
        let place = start..start.saturating_add(count);
        let known = self.colours.get(at).copied().flatten();
        // Hashing and comparing take each component.
        let compared = u64::try_from(count >> 2_u32).unwrap_or(u64::MAX);
        if let Some(found) = known
            && self.keys.get(place.clone()) == Some(given)
        {
            job.spend(HIT_WORK.saturating_add(compared))?;
            return Ok(found);
        }
        job.spend(MISS_WORK.saturating_add(compared))?;
        self.misses = self.misses.saturating_add(1);
        let found = self.space.rgb(job, given, self.intent)?;
        if let (Some(key), Some(colour)) = (self.keys.get_mut(place), self.colours.get_mut(at)) {
            key.copy_from_slice(given);
            *colour = Some(found);
        }
        Ok(found)
    }

    /// Converts colours of `space` with `intent` that vary continuously, each component in the
    /// steps of its range a ramp takes.
    ///
    /// # Errors
    ///
    /// As [`Self::new`]: [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn smooth(
        job: &Job<'_>,
        space: &Rc<Space>,
        intent: Intent,
    ) -> Result<Self, PdfError> {
        let mut converter = Self::new(job, space, intent)?;
        converter.stepped = true;
        Ok(converter)
    }
}

/// The scope's default spaces resolving one took, by components: none where there was none, else
/// its object's number (8.6.5.6).
type Defaults = Vec<(usize, Option<u32>)>;

/// `DeviceGray`.
struct Gray;

impl Convert for Gray {
    fn bytes(&self, _beside: &Spaces) -> u64 {
        0
    }

    fn rgb(&self, _job: &Job<'_>, values: &[Fixed], _intent: Intent) -> Result<[u16; 3], PdfError> {
        Ok([values.first().copied().unwrap_or_default().unit(); 3])
    }

    fn work(&self) -> Option<u64> {
        Some(0)
    }
}

/// An Indexed space (8.6.6.3).
struct Indexed {
    /// The base.
    base: Rc<Space>,
    /// The base's components, a colour after the other; what is missing is 0.
    table: Vec<u8>,
}

impl Convert for Indexed {
    fn bytes(&self, beside: &Spaces) -> u64 {
        u64::try_from(self.table.len())
            .unwrap_or(u64::MAX)
            .saturating_add(self.base.bytes(beside))
    }

    fn rgb(&self, job: &Job<'_>, values: &[Fixed], intent: Intent) -> Result<[u16; 3], PdfError> {
        let half = Fixed::from_bits(0x8000_0000);
        let index = values
            .first()
            .copied()
            .unwrap_or_default()
            .plus(half)
            .floor();
        let count = self.base.components();
        let start = usize::try_from(index).unwrap_or(0).saturating_mul(count);
        let mut held = [Fixed::default(); VALUES];
        let ranges = self.base.ranges.iter().enumerate();
        for (slot, (at, &[low, high])) in held.iter_mut().zip(ranges) {
            let byte = self
                .table
                .get(start.saturating_add(at))
                .copied()
                .unwrap_or(0);
            let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
            let way = quotient(span.saturating_mul(i128::from(byte)), 255).unwrap_or(0);
            let bits = i128::from(low.bits()).saturating_add(way);
            *slot = Fixed::from_bits(saturated(bits));
        }
        self.base.rgb(job, &held, intent)
    }

    fn work(&self) -> Option<u64> {
        self.base.work()
    }
}

/// A rendering intent (8.6.5.8).
#[derive(Clone, Copy, Default)]
pub(crate) enum Intent {
    /// `AbsoluteColorimetric`.
    Absolute,
    /// `Perceptual`.
    Perceptual,
    /// `RelativeColorimetric`.
    #[default]
    Relative,
    /// `Saturation`.
    Saturation,
}

/// Profiles by number and components; `None` when unusable.
type Profiles = BTreeMap<(u32, usize), Option<Rc<icc::Profile>>>;

/// What resolving one space needs.
struct Resolver<'run, 'doc> {
    /// The scope's defaults it took; none where one has no object of its own.
    defaults: Option<Defaults>,
    /// The job.
    job: &'run Job<'doc>,
    /// The resources the space is used with.
    scope: &'run Scope,
    /// The caches.
    spaces: &'run mut Spaces,
}

impl<'run, 'doc> Resolver<'run, 'doc> {
    /// `CalGray` or `CalRGB`, the latter when `colours`, of the dictionary `owner` (8.6.5.2, 8.6.5.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn calibrated(&mut self, owner: &Object, colours: bool) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let broken = || job.objects.malformed();
        let one = Fixed::from_i64(1);
        let nought = Fixed::default();
        let (gammas, linear) = calibrating(job, owner, colours)?;
        let mut curves = Vec::with_capacity(gammas.len());
        for &gamma in &gammas {
            if gamma <= nought {
                return Err(broken());
            }
            curves.push(self.spaces.curve(job, gamma)?);
        }
        let kind = Rc::new(cie::Calibrated { curves, linear });
        self.kept(Space::new(vec![[nought, one]; gammas.len()], kind), 0)
    }

    /// A Separation space, or with `many` a `DeviceN` space, of the array `items`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn colorants(
        &mut self,
        items: &[Object],
        many: bool,
        depth: u8,
        substitute: bool,
    ) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let broken = || job.objects.malformed();
        let listed = data::resolve(job, items.get(1).ok_or_else(broken)?)?;
        let names = match (many, data::items(listed.value())) {
            (true, Some(names)) if !names.is_empty() => names,
            (false, None) if data::name(listed.value()).is_some() => {
                slice::from_ref(listed.value())
            }
            _ => return Err(broken()),
        };
        let count = names.len();
        if count > VALUES {
            return Err(job.capped());
        }
        let (mut blank, mut whole) = (true, !many);
        for name in names {
            let found = data::resolve(job, name)?;
            let word = data::name(found.value()).ok_or_else(broken)?;
            blank &= word == b"None";
            whole &= word == b"All";
        }
        let one = Fixed::from_i64(1);
        let kind: Rc<dyn Convert> = if blank || whole {
            Rc::new(Whole)
        } else {
            let base = data::space(job, items.get(2).ok_or_else(broken)?)?;
            let alternate = self.space(&base, depth.saturating_add(1), substitute)?;
            let value = data::resolve(job, items.get(3).ok_or_else(broken)?)?;
            let tint = self.spaces.tint(job, &value)?;
            let fits = tint.inputs() <= count && tint.outputs() >= alternate.components();
            if !fits || alternate.indexed {
                return Err(broken());
            }
            Rc::new(Tinted { alternate, tint })
        };
        let mut space = Space::new(vec![[Fixed::default(), one]; count], kind);
        space.marks = !blank;
        space.start.fill(one);
        self.kept(space, 0)
    }

    /// The device space of `components`, or with `substitute` the scope's default for it
    /// (8.6.5.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn device(
        &mut self,
        components: usize,
        depth: u8,
        substitute: bool,
    ) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let key = default_key(components).ok_or_else(|| job.objects.malformed())?;
        let named = if substitute {
            data::named(job, self.scope, Category::ColorSpace, key)?
        } else {
            None
        };
        if substitute {
            match named.as_ref().map(Resolved::id) {
                Some(None) => self.defaults = None,
                other => {
                    let number = other.flatten().map(|id| id.number);
                    if let Some(taken) = self.defaults.as_mut() {
                        taken.push((components, number));
                    }
                }
            }
        }
        if let Some(value) = named {
            let found = self.space(&value, depth.saturating_add(1), false);
            let message = "a default colour space cannot be used";
            if let Some(space) = job.tolerate(found, "8.6.5.6", message)? {
                if space.components() == components && !space.indexed {
                    let start = plain(components).start;
                    return self.standing(space, &start);
                }
                job.warn("8.6.5.6", message)?;
            }
        }
        Ok(Rc::new(plain(components)))
    }

    /// An `ICCBased` space of the stream `stream` (8.6.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn icc_based(
        &mut self,
        stream: &Resolved,
        depth: u8,
        substitute: bool,
    ) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let owner = stream.value();
        let components = Fixed::from_object(data::entry(job, owner, b"N")?.value())
            .and_then(|count| usize::try_from(count.floor()).ok())
            .filter(|count| matches!(*count, 1 | 3 | 4))
            .ok_or_else(|| job.objects.malformed())?;
        if let Some(profile) = self.spaces.profile(job, stream, components)? {
            let mut ranges = function::pairs(job, &function::numbers(job, owner, b"Range")?)?;
            if ranges.is_empty() {
                ranges = vec![[Fixed::default(), Fixed::from_i64(1)]; components];
            }
            if ranges.len() != components {
                return Err(job.objects.malformed());
            }
            let kind = Rc::new(Based {
                profile,
                ranges: ranges.clone(),
            });
            return self.kept(Space::new(ranges, kind), 0);
        }
        let zeros = vec![Fixed::default(); components];
        let value = data::space(job, data::stored(owner, b"Alternate"))?;
        if !matches!(*value.value(), Object::Null) {
            let found = self.space(&value, depth.saturating_add(1), substitute);
            let message = "an alternate colour space cannot be used";
            if let Some(space) = job.tolerate(found, "8.6.5.5", message)? {
                if space.components() == components && !space.indexed {
                    return self.standing(space, &zeros);
                }
                job.warn("8.6.5.5", message)?;
            }
        }
        let space = self.device(components, depth, substitute)?;
        self.standing(space, &zeros)
    }

    /// An Indexed space of the array `items` (8.6.6.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn indexed(
        &mut self,
        items: &[Object],
        depth: u8,
        substitute: bool,
    ) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let broken = || job.objects.malformed();
        let item = |at: usize| data::resolve(job, items.get(at).ok_or_else(broken)?);
        let listed = data::space(job, items.get(1).ok_or_else(broken)?)?;
        let base = self.space(&listed, depth.saturating_add(1), substitute)?;
        let declared = Fixed::from_object(item(2)?.value())
            .ok_or_else(broken)?
            .floor();
        if base.indexed || declared < 0 {
            return Err(broken());
        }
        let highest = declared.min(255);
        if highest < declared {
            job.warn("8.6.6.3", "an indexed space has over 256 colours")?;
        }
        let colours = usize::try_from(highest).map_err(|_error| broken())?;
        let length = colours.saturating_add(1).saturating_mul(base.components());
        let mut table = vec![0; length];
        let lookup = item(3)?;
        let count = if let Some(bytes) = data::text(lookup.value()) {
            job.spend(u64::try_from(bytes.len()).unwrap_or(u64::MAX))?;
            for (slot, byte) in table.iter_mut().zip(bytes) {
                *slot = *byte;
            }
            bytes.len()
        } else if matches!(*lookup.value(), Object::Stream(..)) {
            let mut opened = data::coded(job, &lookup)?;
            if opened.image.is_some() {
                return Err(broken());
            }
            pull::fill(&mut opened.data, &mut table)?
        } else {
            return Err(broken());
        };
        if count < length {
            job.warn("8.6.6.3", "an indexed space's table is short")?;
        }
        let range = [Fixed::default(), Fixed::from_i64(highest)];
        let mut space = Space::new(vec![range], Rc::new(Indexed { base, table }));
        space.indexed = true;
        self.kept(space, u64::try_from(length).unwrap_or(u64::MAX))
    }

    /// Counts `space`, whose table has `bytes`.
    ///
    /// # Errors
    ///
    /// As [`Job::lend`]: [`ErrorCode::LimitExceeded`] past the decoded limit beside all held or out of work, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn kept(&self, space: Space, bytes: u64) -> Result<Rc<Space>, PdfError> {
        let shared = Rc::new(space);
        let size = shared.own().saturating_add(bytes);
        self.job.lend(&shared, size)?;
        Ok(shared)
    }

    /// A Lab space of the dictionary `owner` (8.6.5.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn lab(&self, owner: &Object) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let broken = || job.objects.malformed();
        let white = data::numbers::<3>(job, owner, b"WhitePoint")?.ok_or_else(broken)?;
        let hundred = Fixed::from_i64(100);
        let below = Fixed::from_i64(-100);
        let given = data::numbers::<4>(job, owner, b"Range")?;
        let bounds = function::pairs(job, &given.unwrap_or([below, hundred, below, hundred]))?;
        let mut ranges = vec![[Fixed::default(), hundred]];
        ranges.extend(bounds);
        let linear = cie::Linear::new(white, &cie::diagonal(white)).ok_or_else(broken)?;
        self.kept(Space::new(ranges, Rc::new(cie::Lab { linear })), 0)
    }

    /// Resolves spaces used with `scope`.
    const fn new(job: &'run Job<'doc>, scope: &'run Scope, spaces: &'run mut Spaces) -> Self {
        Self {
            defaults: Some(Vec::new()),
            job,
            scope,
            spaces,
        }
    }

    /// The space `value` names or holds, `depth` spaces down.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn space(
        &mut self,
        value: &Resolved,
        depth: u8,
        substitute: bool,
    ) -> Result<Rc<Space>, PdfError> {
        let job = self.job;
        let broken = || job.objects.malformed();
        if depth > DEPTH {
            return Err(job.capped());
        }
        // No family takes more than five items: a longer array is not copied.
        let items = data::items(value.value()).unwrap_or_default();
        if items.len() > 5 {
            return Err(broken());
        }
        job.spend(u64::try_from(items.len()).unwrap_or(u64::MAX))?;
        let first = items
            .first()
            .map(|item| data::resolve(job, item))
            .transpose()?;
        let family = data::name(
            first
                .as_ref()
                .map_or_else(|| value.value(), Resolved::value),
        )
        .ok_or_else(broken)?;
        let second = || data::resolve(job, items.get(1).ok_or_else(broken)?);
        match family {
            b"CalGray" => self.calibrated(second()?.value(), false),
            b"CalRGB" => self.calibrated(second()?.value(), true),
            b"DeviceCMYK" => self.device(4, depth, substitute),
            b"DeviceGray" => self.device(1, depth, substitute),
            b"DeviceN" => self.colorants(items, true, depth, substitute),
            b"DeviceRGB" => self.device(3, depth, substitute),
            b"ICCBased" => self.icc_based(&second()?, depth, substitute),
            b"Indexed" => self.indexed(items, depth, substitute),
            b"Lab" => self.lab(second()?.value()),
            b"Separation" => self.colorants(items, false, depth, substitute),
            _ => Err(broken()),
        }
    }

    /// `space` with `start`, the initial colour of the space it stands in for (8.6.8).
    ///
    /// # Errors
    ///
    /// As [`Self::kept`]: [`ErrorCode::LimitExceeded`] past the decoded limit beside all held or out of work, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn standing(&self, space: Rc<Space>, start: &[Fixed]) -> Result<Rc<Space>, PdfError> {
        if space.start == start {
            return Ok(space);
        }
        let mut stand = Space::clone(&space);
        stand.start = start.to_vec();
        self.kept(stand, 0)
    }
}

/// `DeviceRGB`.
struct Rgb;

impl Convert for Rgb {
    fn bytes(&self, _beside: &Spaces) -> u64 {
        0
    }

    fn rgb(&self, job: &Job<'_>, values: &[Fixed], _intent: Intent) -> Result<[u16; 3], PdfError> {
        let found = values
            .first_chunk::<3>()
            .ok_or_else(|| job.objects.malformed())?;
        Ok(found.map(Fixed::unit))
    }

    fn work(&self) -> Option<u64> {
        Some(0)
    }
}

/// A colour space.
#[derive(Clone)]
pub(crate) struct Space {
    /// Whether converting costs less than looking up.
    direct: bool,
    /// Whether its samples are indices.
    indexed: bool,
    /// Its conversion.
    kind: Rc<dyn Convert>,
    /// Whether painting in it marks the page.
    marks: bool,
    /// The range of each component.
    ranges: Vec<[Fixed; 2]>,
    /// The initial value of each component, before clamping.
    start: Vec<Fixed>,
}

impl Space {
    /// The bytes it holds, with what it converts through but what `beside`, keeping, holds, as
    /// counted while alive.
    pub(crate) fn bytes(&self, beside: &Spaces) -> u64 {
        self.own().saturating_add(self.kind.bytes(beside))
    }

    /// Its components.
    pub(crate) const fn components(&self) -> usize {
        self.ranges.len()
    }

    /// The `Decode` of `component` by default, of samples up to `most` (8.9.5.2).
    pub(crate) fn default_decode(&self, component: usize, most: u32) -> [Fixed; 2] {
        if self.indexed {
            return [Fixed::default(), Fixed::from_i64(i64::from(most))];
        }
        self.ranges.get(component).copied().unwrap_or_default()
    }

    /// Of an Indexed space, its highest index, to which a higher one clamps (8.6.6.3); else none.
    pub(crate) fn highest(&self) -> Option<i64> {
        let &[_, high] = self.ranges.first().filter(|_range| self.indexed)?;
        Some(high.floor())
    }

    /// The initial colour, into `out` (8.6.8).
    pub(crate) fn initial(&self, out: &mut [Fixed]) {
        out.fill(Fixed::default());
        for ((slot, &value), &[low, high]) in out.iter_mut().zip(&self.start).zip(&self.ranges) {
            *slot = value.clamp(low, high);
        }
    }

    /// Whether it is `DeviceRGB`, unconverted.
    pub(crate) const fn is_rgb(&self) -> bool {
        self.direct && self.ranges.len() == 3
    }

    /// Whether painting in it marks the page (8.6.6.4).
    pub(crate) const fn marks(&self) -> bool {
        self.marks
    }

    /// A space of `ranges` converted by `kind`, zeros its initial colour.
    fn new(ranges: Vec<[Fixed; 2]>, kind: Rc<dyn Convert>) -> Self {
        let start = vec![Fixed::default(); ranges.len()];
        Self {
            direct: false,
            indexed: false,
            kind,
            marks: true,
            ranges,
            start,
        }
    }

    /// The bytes it holds beside what it converts through: its ranges and the rest.
    fn own(&self) -> u64 {
        u64::try_from(self.ranges.len())
            .unwrap_or(0)
            .saturating_mul(24)
            .saturating_add(SPACE_SIZE)
    }

    /// The colour `values` in RGB with `intent`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for too few values, or under strict when a tint transformation fails, [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn rgb(
        &self,
        job: &Job<'_>,
        values: &[Fixed],
        intent: Intent,
    ) -> Result<[u16; 3], PdfError> {
        let count = self.components();
        let mut held = [Fixed::default(); VALUES];
        let (Some(within), Some(given)) = (held.get_mut(..count), values.get(..count)) else {
            return Err(job.objects.malformed());
        };
        for ((slot, &value), &[low, high]) in within.iter_mut().zip(given).zip(&self.ranges) {
            *slot = value.clamp(low, high);
        }
        job.spend(1)?;
        self.kind.rgb(job, within, intent)
    }

    /// The most work [`Self::rgb`] takes; `None` where not known.
    fn work(&self) -> Option<u64> {
        self.kind.work().map(|own| own.saturating_add(1))
    }
}

/// What a render read of spaces, by object number, and what of it is alive.
#[derive(Default)]
pub(crate) struct Spaces {
    /// Gamma curves, by the bits of gamma.
    curves: Yielding<BTreeMap<i64, Rc<cie::Curve>>>,
    /// Tint transformations and shadings' functions, by the number of the function, or of the
    /// shading whose function it is (`true`).
    functions: Yielding<BTreeMap<(u32, bool), Rc<Function>>>,
    /// The bytes the caches hold, reset as they give way.
    held: Yielding<Held>,
    /// Keeping as Gray's caches do: an entry larger than [`CACHE`] alone stays as smaller ones
    /// go, and what is held elsewhere stays, as dropping it frees nothing.
    keeping: bool,
    /// The caches kept from one job to the next, read first, which keep what these read as their
    /// job ends.
    kept: Option<Rc<Self>>,
    /// Profiles by number and components; `None` when unusable.
    profiles: Yielding<Profiles>,
    /// Spaces by object number, and the defaults they took; none while keeping.
    resolved: Yielding<BTreeMap<u32, (Rc<Space>, Defaults)>>,
}

/// A Separation or `DeviceN` space through its tint transformation (8.6.6.4, 8.6.6.5).
struct Tinted {
    /// The alternate space.
    alternate: Rc<Space>,
    /// The tint transformation.
    tint: Rc<Function>,
}

impl Convert for Tinted {
    fn bytes(&self, beside: &Spaces) -> u64 {
        let tint = if beside.keeps(|spaces| {
            spaces
                .functions
                .entries()
                .values()
                .any(|found| Rc::ptr_eq(found, &self.tint))
        }) {
            0
        } else {
            self.tint.bytes()
        };
        self.alternate.bytes(beside).saturating_add(tint)
    }

    fn rgb(&self, job: &Job<'_>, values: &[Fixed], intent: Intent) -> Result<[u16; 3], PdfError> {
        let mut held = [Fixed::default(); VALUES];
        self.tint.evaluate(job, values, &mut held)?;
        self.alternate.rgb(job, &held, intent)
    }

    fn work(&self) -> Option<u64> {
        None
    }
}

/// `Separation` of `All`, as on RGB: one less the tint.
struct Whole;

impl Convert for Whole {
    fn bytes(&self, _beside: &Spaces) -> u64 {
        0
    }

    fn rgb(&self, _job: &Job<'_>, values: &[Fixed], _intent: Intent) -> Result<[u16; 3], PdfError> {
        let tint = values.first().copied().unwrap_or_default();
        Ok([Fixed::from_i64(1).minus(tint).unit(); 3])
    }

    fn work(&self) -> Option<u64> {
        Some(0)
    }
}

/// The gammas and the map to linear sRGB of the dictionary `owner` of `CalGray`, or `CalRGB` where
/// `colours` (8.6.5.2, 8.6.5.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn calibrating(
    job: &Job<'_>,
    owner: &Object,
    colours: bool,
) -> Result<(Vec<Fixed>, cie::Linear), PdfError> {
    let broken = || job.objects.malformed();
    let white = data::numbers::<3>(job, owner, b"WhitePoint")?.ok_or_else(broken)?;
    let one = Fixed::from_i64(1);
    let nought = Fixed::default();
    let (gammas, columns) = if colours {
        let gammas = data::numbers::<3>(job, owner, b"Gamma")?.unwrap_or([one; 3]);
        let columns = data::numbers::<9>(job, owner, b"Matrix")?.map_or_else(
            || cie::diagonal([one; 3]),
            |[
                red_x,
                red_y,
                red_z,
                green_x,
                green_y,
                green_z,
                blue_x,
                blue_y,
                blue_z,
            ]| {
                [
                    [red_x, red_y, red_z],
                    [green_x, green_y, green_z],
                    [blue_x, blue_y, blue_z],
                ]
            },
        );
        (gammas.to_vec(), columns)
    } else {
        let found = data::entry(job, owner, b"Gamma")?;
        let gamma = if matches!(*found.value(), Object::Null) {
            one
        } else {
            Fixed::from_object(found.value()).ok_or_else(broken)?
        };
        (vec![gamma], [white, [nought; 3], [nought; 3]])
    };
    let linear = cie::Linear::new(white, &columns).ok_or_else(broken)?;
    Ok((gammas, linear))
}

/// Of the `CalRGB` dictionary `owner`, each component's gamma and the rows of the map from them
/// raised to linear sRGB, as a render reads them (8.6.5.3).
///
/// # Errors
///
/// As [`calibrating`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn calibration(job: &Job<'_>, owner: &Object) -> Result<CalRgb, PdfError> {
    let (gammas, linear) = calibrating(job, owner, true)?;
    let mut raised = [Fixed::from_i64(1); 3];
    for (slot, gamma) in raised.iter_mut().zip(gammas) {
        *slot = gamma;
    }
    Ok((raised, linear.rows()))
}

/// The key of the default space of `components` in a scope's `ColorSpace` (8.6.5.6).
const fn default_key(components: usize) -> Option<&'static [u8]> {
    match components {
        1 => Some(b"DefaultGray"),
        3 => Some(b"DefaultRGB"),
        4 => Some(b"DefaultCMYK"),
        _ => None,
    }
}

/// Fails where [`device`] with `scope` fails for `components`, without warning (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged resource dictionary, or under strict a damaged default or one of other components, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn default_read(
    job: &Job<'_>,
    spaces: &mut Spaces,
    scope: &Scope,
    components: usize,
) -> Result<(), PdfError> {
    let key = default_key(components).ok_or_else(|| job.objects.malformed())?;
    let Some(value) = data::named(job, scope, Category::ColorSpace, key)? else {
        return Ok(());
    };
    let found = Resolver::new(job, scope, spaces).space(&value, 1, false);
    // Else warned, the device space taken.
    let strict = job.objects.strict();
    match found {
        Ok(space) if strict && (space.components() != components || space.indexed) => {
            Err(job.objects.malformed())
        }
        Err(error) if error.code() == ErrorCode::Malformed && !strict => Ok(()),
        other => other.map(drop),
    }
}

/// The device space of `components`, or the `scope`'s default for it (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn device(
    job: &Job<'_>,
    spaces: &mut Spaces,
    scope: &Scope,
    components: usize,
) -> Result<Rc<Space>, PdfError> {
    Resolver::new(job, scope, spaces).device(components, 0, true)
}

/// The device space of `components`.
fn plain(components: usize) -> Space {
    let one = Fixed::from_i64(1);
    let kind: Rc<dyn Convert> = match components {
        1 => Rc::new(Gray),
        4 => Rc::new(Cmyk),
        _ => Rc::new(Rgb),
    };
    let mut space = Space::new(vec![[Fixed::default(), one]; components], kind);
    space.direct = true;
    if let Some(black) = space.start.get_mut(3) {
        *black = one;
    }
    space
}

/// The space of the ICC profile `bytes` of `components`, counted while alive, and the bytes it
/// holds; `None` when it is unusable, which is warned.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::Malformed`] for an unusable profile under strict.
pub(crate) fn profile(
    job: &Job<'_>,
    bytes: &[u8],
    components: usize,
) -> Result<Option<(Rc<Space>, u64)>, PdfError> {
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let parsed = if size > PROFILE {
        Err(job.capped())
    } else {
        job.reserve(size)?;
        icc::Profile::read(job, bytes, components)
    };
    let Some(read) = unusable(job, parsed)? else {
        return Ok(None);
    };
    let held = read.bytes().saturating_add(SPACE_SIZE);
    let profile = Rc::new(read);
    job.lend(&profile, held)?;
    let ranges = vec![[Fixed::default(), Fixed::from_i64(1)]; components];
    let kind = Rc::new(Based {
        profile,
        ranges: ranges.clone(),
    });
    Ok(Some((Rc::new(Space::new(ranges, kind)), held)))
}

/// The space `value` names or holds; never `Pattern`. One of an object of its own is kept, while
/// the scope has the defaults it took.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged space or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn resolve(
    job: &Job<'_>,
    spaces: &mut Spaces,
    scope: &Scope,
    value: &Resolved,
) -> Result<Rc<Space>, PdfError> {
    let key = value
        .id()
        .map(|id| id.number)
        .filter(|_number| !spaces.keeping && spaces.kept.is_none());
    if let Some(number) = key {
        let known = spaces.resolved.entries().get(&number).cloned();
        if let Some((space, defaults)) = known {
            let mut same = true;
            for &(components, taken) in &defaults {
                let name = default_key(components).ok_or_else(|| job.objects.malformed())?;
                let found = data::named(job, scope, Category::ColorSpace, name)?;
                same &= found.map(|default| default.id().map(|id| id.number)) == taken.map(Some);
            }
            if same {
                return Ok(space);
            }
        }
    }
    let mut resolver = Resolver::new(job, scope, spaces);
    let space = resolver.space(value, 0, true)?;
    if let Some((number, defaults)) = key.zip(resolver.defaults) {
        let size = space.bytes(spaces);
        spaces.make_room(job, size);
        spaces.resolved.offer(job);
        let old = spaces
            .resolved
            .entries_mut()
            .insert(number, (Rc::clone(&space), defaults));
        if old.is_some() {
            job.planes.uncounted();
        }
    }
    Ok(space)
}

/// The slot of the colour `given` among `slots`.
fn slot(given: &[Fixed], slots: usize) -> usize {
    let hash = given.iter().fold(0_u64, |hash, value| {
        let bits = value.bits();
        // The magnitude and, apart from it, the sign.
        let part = bits.unsigned_abs() ^ u64::from(bits < 0).rotate_right(1);
        (hash.rotate_left(29) ^ part).wrapping_mul(GOLDEN)
    });
    let wide = u64::try_from(slots).unwrap_or(0);
    usize::try_from((hash >> 32_u32).saturating_mul(wide) >> 32_u32).unwrap_or(0)
}

/// The linear sRGB value `value` clipped and encoded, as a render encodes it (IEC 61966-2-1).
pub(crate) fn srgb(value: Fixed) -> u16 {
    cie::srgb(value)
}

/// `value` within `range`, at the nearest of its [`STEPS`].
fn step(value: Fixed, [low, high]: [Fixed; 2]) -> Fixed {
    let (from, to) = (i128::from(low.bits()), i128::from(high.bits()));
    let span = to.saturating_sub(from);
    let at = i128::from(value.clamp(low, high).bits()).saturating_sub(from);
    let index = quotient(at.saturating_mul(i128::from(STEPS)), span).unwrap_or(0);
    let moved = quotient(span.saturating_mul(index), i128::from(STEPS)).unwrap_or(0);
    Fixed::from_bits(saturated(from.saturating_add(moved)))
}

/// What `read` gives; a profile that cannot be used is a warning and `None`.
///
/// # Errors
///
/// `read`'s error, but [`ErrorCode::Malformed`] only under strict; warning, [`ErrorCode::LimitExceeded`] when the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn unusable<T>(job: &Job<'_>, read: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    job.tolerate(read, "8.6.5.5", "an ICC profile cannot be used")
}
