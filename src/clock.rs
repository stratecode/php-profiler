//! Monotonic clock in nanoseconds since the first call in this process.

use std::sync::OnceLock;
use std::time::Instant;

static BASE: OnceLock<Instant> = OnceLock::new();

pub fn init() {
    BASE.get_or_init(Instant::now);
}

#[inline]
pub fn now_ns() -> u64 {
    let base = BASE.get_or_init(Instant::now);
    base.elapsed().as_nanos() as u64
}
