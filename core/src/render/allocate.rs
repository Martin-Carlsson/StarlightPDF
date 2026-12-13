//! Allocations sized by the file, which fail as the operation that asked, not as the process.

use crate::{ErrorCode, PdfError};

/// Grows `values` by doubling to room for `extra` more, never past `most` unless they need it.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out.
pub(crate) fn grow<T>(
    values: &mut Vec<T>,
    extra: usize,
    (most, operation): (usize, &'static str),
) -> Result<(), PdfError> {
    let needed = values.len().saturating_add(extra);
    if needed <= values.capacity() {
        return Ok(());
    }
    let wanted = values
        .capacity()
        .saturating_mul(2)
        .clamp(16, most)
        .max(needed);
    reserve(values, wanted.saturating_sub(values.len()), operation)
}

/// Makes `values` `count` times `fill`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out.
pub(crate) fn refill<T>(
    values: &mut Vec<T>,
    (count, fill): (usize, T),
    operation: &'static str,
) -> Result<(), PdfError>
where
    T: Copy,
{
    values.clear();
    reserve(values, count, operation)?;
    values.resize(count, fill);
    Ok(())
}

/// Makes room for exactly `extra` more in `values`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out.
pub(crate) fn reserve<T>(
    values: &mut Vec<T>,
    extra: usize,
    operation: &'static str,
) -> Result<(), PdfError> {
    values
        .try_reserve_exact(extra)
        .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, operation))
}

/// An empty list with room for exactly `count`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out.
pub(crate) fn room<T>(count: usize, operation: &'static str) -> Result<Vec<T>, PdfError> {
    let mut values = Vec::new();
    reserve(&mut values, count, operation)?;
    Ok(values)
}
