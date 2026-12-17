//! Small multiplicative hasher for integer keys (pointers, ids, lines).
//! The standard SipHash is DoS-resistant, which these internal keys do not
//! need, and it dominated the per-call cost in profiles.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

const K: u64 = 0x9E37_79B9_7F4A_7C15;

#[derive(Default)]
pub struct FastHasher(u64);

impl FastHasher {
    #[inline]
    fn mix(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(K);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.mix(u64::from(b));
        }
    }
    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.mix(u64::from(n));
    }
    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.mix(n);
    }
    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.mix(n as u64);
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuple_keys_do_not_collide_trivially() {
        let mut m: FastMap<(usize, usize, u32), u32> = FastMap::default();
        for a in 0..50usize {
            for b in 0..50usize {
                m.insert((a, b, 7), (a * 50 + b) as u32);
            }
        }
        assert_eq!(m.len(), 2500);
        assert_eq!(m[&(3, 4, 7)], 154);
        assert_eq!(m.get(&(4, 3, 7)), Some(&203));
    }
}
