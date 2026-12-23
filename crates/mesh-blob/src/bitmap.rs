//! Packed chunk progress for staged objects. Index zero is the low bit of
//! byte zero. Missing bytes mean absent chunks. A bit alone proves neither
//! integrity nor durability. Validate the object version and staged data first.

use std::ops::Range;

/// Check a single chunk without extending a short checkpoint.
pub fn contains(bits: &[u8], index: u32) -> bool {
    bits.get((index / 8) as usize)
        .is_some_and(|byte| byte & (1 << (index % 8)) != 0)
}

/// Record a validated chunk and return whether it was newly present.
/// The caller must bound the index by the admitted layout before growing storage.
pub fn mark(bits: &mut Vec<u8>, index: u32) -> bool {
    let offset = (index / 8) as usize;
    if offset >= bits.len() {
        bits.resize(offset + 1, 0);
    }
    let mask = 1 << (index % 8);
    let new = bits[offset] & mask == 0;
    bits[offset] |= mask;
    new
}

/// Invalidate one chunk without allocating or changing neighboring bits.
pub fn clear(bits: &mut [u8], index: u32) {
    if let Some(byte) = bits.get_mut((index / 8) as usize) {
        *byte &= !(1 << (index % 8));
    }
}

/// Enumerate gaps in the caller's half-open scheduling window.
pub fn missing(bits: &[u8], range: Range<u32>) -> impl Iterator<Item = u32> + '_ {
    range.filter(|&index| !contains(bits, index))
}

/// Count recorded chunks, ignoring padding and any bytes beyond the layout.
pub fn count(bits: &[u8], total: u32) -> u32 {
    let full = (total / 8) as usize;
    let whole: u32 = bits.iter().take(full).map(|byte| byte.count_ones()).sum();
    let mask = (1u8 << (total % 8)) - 1;
    whole + (bits.get(full).copied().unwrap_or(0) & mask).count_ones()
}
