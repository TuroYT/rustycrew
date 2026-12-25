//! No agent outlives its server on Windows: the system ends the job it is in, however the
//! server ended.

use crate::Launch;

/// Nothing to remember: see above.
pub fn mark(_: &mut Launch, _: &str) {}

/// Always 0.
pub fn end_orphans(_: &str) -> usize {
    0
}
