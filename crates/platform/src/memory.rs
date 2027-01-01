//! A ceiling for the memory of this very process, for a child that reads files of strangers.

use std::io;

/// From now on this process cannot take more than `bytes`. On Unix that is its address
/// space, code and libraries included; on Windows what it commits. macOS does not hold to it.
pub fn limit(bytes: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, setrlimit};
        let limit = Rlimit {
            current: Some(bytes),
            maximum: Some(bytes),
        };
        Ok(setrlimit(Resource::As, limit)?)
    }
    #[cfg(windows)]
    crate::win32::limit_own_memory(usize::try_from(bytes).unwrap_or(usize::MAX))
}
