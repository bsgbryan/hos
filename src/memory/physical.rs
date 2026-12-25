// SPDX-License-Identifier: MIT OR Apache-2.0

//! Boot-time RAM inventory and single-frame allocation.

use super::fdt;

/// Frame size matches the EL1 translation granule.
pub const FRAME_SIZE: usize = 65536;
const WORDS: usize = (1usize << 32) / FRAME_SIZE / 64;

/// Counts in whole frames, except for the number of unsuccessful requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
  /// Complete reported RAM frames excluded by reservations or kernel ownership.
  pub reserved: usize,
  /// Total allocatable frames.
  pub capacity: usize,
  /// Frames available now.
  pub free: usize,
  /// Frames currently owned by callers.
  pub current: usize,
  /// Maximum concurrent ownership.
  pub peak: usize,
  /// Exhausted requests, saturating at usize::MAX.
  pub failures: usize,
}

struct Bitmap([u64; WORDS]);

impl Bitmap {
  fn insert(&mut self, first: usize, end: usize) {
    if first >= end { return; }
    for index in first / 64..=(end - 1) / 64 {
      let low = first.saturating_sub(index * 64);
      let high = (end - index * 64).min(64);
      self.0[index] |= (u64::MAX << low) & (u64::MAX >> (64 - high));
    }
  }

  fn contains(&self, page: usize) -> bool {
    self.0.get(page / 64).is_some_and(|bits| bits & (1 << (page % 64)) != 0)
  }
}

pub(crate) struct Frames {
  available: Bitmap,
  first_word: usize,
  pub(crate) stats: FrameStats,
  pub(crate) source: &'static str,
  #[cfg(any(test, feature = "frame_trial"))]
  pub(crate) pool_base: Option<usize>,
  #[cfg(feature = "frame_trial")]
  pub(crate) blob_end: usize,
}

impl Frames {
  pub(crate) fn empty() -> Self {
    Self {
      available: Bitmap([0; WORDS]), first_word: WORDS, stats: FrameStats::default(), source: "none",
      #[cfg(any(test, feature = "frame_trial"))]
      pool_base: None,
      #[cfg(feature = "frame_trial")]
      blob_end: 0,
    }
  }

  // Only used before any frame has been issued. Page zero is always invalid.
  pub(crate) fn maps_ram(&self, address: usize, kernel_end: usize) -> bool {
    (FRAME_SIZE..kernel_end).contains(&address) || self.available.contains(address / FRAME_SIZE)
  }

  pub(crate) fn take(&mut self) -> Option<usize> {
    if self.stats.free == 0 {
      self.stats.failures = self.stats.failures.saturating_add(1);
      return None;
    }
    while self.available.0[self.first_word] == 0 { self.first_word += 1; }
    let bits = &mut self.available.0[self.first_word];
    let page = self.first_word * 64 + bits.trailing_zeros() as usize;
    *bits &= *bits - 1;
    self.stats.free -= 1;
    self.stats.current += 1;
    self.stats.peak = self.stats.peak.max(self.stats.current);
    Some(page * FRAME_SIZE)
  }

  // Only called by the unique frame owner's destructor.
  pub(crate) fn release(&mut self, address: usize) {
    let page = address / FRAME_SIZE;
    debug_assert_eq!(address % FRAME_SIZE, 0);
    debug_assert!(!self.available.contains(page));
    self.available.insert(page, page + 1);
    self.first_word = self.first_word.min(page / 64);
    self.stats.current -= 1;
    self.stats.free += 1;
  }
}

#[cfg(any(test, feature = "frame_stress"))]
pub(crate) const STRESS_LIMIT: usize = 16384;

// Keep ownership until each deliberate drop. A vacant slot remembers the
// address that must be returned, never a pointer that can be dereferenced.
#[cfg(any(test, feature = "frame_stress"))]
pub(crate) enum Slot<T> {
  Hole(usize),
  Held(T),
}

#[cfg(any(test, feature = "frame_stress"))]
pub(crate) fn stress<T>(
  slots: &mut [Slot<T>],
  mut take: impl FnMut() -> Option<T>,
  address: impl Fn(&T) -> usize,
  mut sample: impl FnMut(&T, bool, bool),
  stats: impl Fn() -> FrameStats,
) {
  use Slot::*;
  let n = slots.len();
  let before = stats();
  assert!((2..=STRESS_LIMIT).contains(&n) && before.capacity == n && before.free == n);
  let mut previous = 0;
  for slot in slots.iter_mut() {
    let frame = take().unwrap();
    let addr = address(&frame);
    assert!(addr > previous && addr.is_multiple_of(FRAME_SIZE));
    previous = addr;
    *slot = Held(frame);
  }
  let full = FrameStats { free: 0, current: n, peak: n, failures: before.failures + 1, ..before };
  assert!(take().is_none());
  assert_eq!(stats(), full);
  for slot in slots.iter() {
    let Held(frame) = slot else { unreachable!() };
    sample(frame, true, false);
  }
  for (i, slot) in slots.iter_mut().enumerate() {
    let Held(frame) = slot else { unreachable!() };
    sample(frame, false, false);
    if i % 2 == 0 { *slot = Hole(address(frame)); }
  }
  assert_eq!(stats(), FrameStats { free: n.div_ceil(2), current: n / 2, ..full });
  for slot in slots.iter_mut().step_by(2) {
    let Hole(expected) = *slot else { unreachable!() };
    let frame = take().unwrap();
    assert_eq!(address(&frame), expected);
    sample(&frame, true, true);
    *slot = Held(frame);
  }
  assert!(take().is_none());
  assert_eq!(stats(), FrameStats { failures: full.failures + 1, ..full });
  for (i, slot) in slots.iter_mut().enumerate().rev() {
    let Held(frame) = slot else { unreachable!() };
    sample(frame, false, i % 2 == 0);
    *slot = Hole(0);
  }
  assert_eq!(stats(), FrameStats { peak: n, failures: full.failures + 1, ..before });
}

fn atags(mut bytes: &[u8], trace: &mut fdt::Trace, mut region: impl FnMut(usize, usize, bool) -> Option<()>) -> Option<()> {
  fn word(bytes: &[u8]) -> Option<usize> { Some(u32::from_le_bytes(*bytes.first_chunk()?) as usize) }
  #[cfg(any(test, feature = "handoff"))]
  let total = bytes.len();
  let mut first = true;
  let mut ram = false;
  loop {
    trace.check("legacy-tag");
    #[cfg(any(test, feature = "handoff"))]
    { trace.record.offset = total - bytes.len(); }
    let words = word(bytes)?;
    let tag = word(bytes.get(4..)?)?;
    if first && tag != 0x5441_0001 { return None; }
    match (tag, words) {
      (0, 0) => return ram.then_some(()),
      (0x5441_0001, 2 | 5) if first => (),
      (0x5441_0002, 4) => {
        let start = word(bytes.get(12..)?)?;
        let size = word(bytes.get(8..)?)?;
        trace.range(start, size, false);
        region(start, size, false)?;
        ram = true;
      }
      (0x5442_0005, 4) => {
        let start = word(bytes.get(8..)?)?;
        let size = word(bytes.get(12..)?)?;
        trace.range(start, size, true);
        region(start, size, true)?;
      }
      _ => return None,
    }
    bytes = bytes.get(words * 4..)?;
    first = false;
  }
}

/// The two bitmaps make carveouts independent of record order. Never publish
/// a partially parsed map. Clip before rounding, including for banks above 4 GiB.
#[cfg(test)]
pub(crate) fn discover(bytes: &[u8], address: usize, kernel_end: usize, limit: usize) -> Option<Frames> {
  inventory(bytes, address, kernel_end, limit, &mut fdt::Trace::default())
}

pub(crate) fn inventory(
  bytes: &[u8], address: usize, kernel_end: usize, limit: usize, trace: &mut fdt::Trace,
) -> Option<Frames> {
  build::<{ cfg!(feature = "frame_trial") }>(bytes, address, kernel_end, limit, trace)
}

pub(crate) fn build<const TRIAL: bool>(
  bytes: &[u8], address: usize, kernel_end: usize, limit: usize, trace: &mut fdt::Trace,
) -> Option<Frames> {
  let mut frames = Frames::empty();
  let mut reserved = Bitmap([0; WORDS]);
  let limit = limit.min(1usize << 32);
  let mut add = |start: usize, size: usize, exclude: bool| {
    if size == 0 { return None; }
    let end = start.checked_add(size)?.min(limit);
    if exclude {
      reserved.insert(start / FRAME_SIZE, end.div_ceil(FRAME_SIZE));
    } else {
      frames.available.insert(start.div_ceil(FRAME_SIZE), end / FRAME_SIZE);
    }
    Some(())
  };
  if address == 0x100 && !bytes.starts_with(&0xd00d_feedu32.to_be_bytes()) {
    if TRIAL { trace.check("trial-needs-fdt"); return None; }
    atags(bytes, trace, add)?;
    frames.source = "ATAG";
  } else {
    if TRIAL {
      #[cfg(any(test, feature = "frame_trial"))]
      fdt::trial(bytes, trace, &mut add)?;
      #[cfg(not(any(test, feature = "frame_trial")))]
      return None;
    } else {
      fdt::observe(bytes, trace, &mut add)?;
    }
    trace.check("blob-range");
    add(address, bytes.len(), true)?;
    #[cfg(feature = "frame_trial")]
    { frames.blob_end = address.checked_add(bytes.len())?; }
    frames.source = "FDT";
  }
  trace.check("image-overlap");
  // An overlapping firmware reservation invalidates the handoff, not just that bank.
  if (1..kernel_end.div_ceil(FRAME_SIZE)).any(|page| reserved.contains(page)) { return None; }
  reserved.insert(0, kernel_end.div_ceil(FRAME_SIZE));
  #[cfg(any(test, feature = "frame_trial"))]
  if TRIAL {
    // Only now are all exclusions known, including those after the request.
    trace.check("pool-no-fit");
    let mut run = 0;
    for page in (0..limit / FRAME_SIZE).rev() {
      if frames.available.contains(page) && !reserved.contains(page) {
        run += 1;
        if run == fdt::POOL_BYTES / FRAME_SIZE {
          reserved.insert(page, page + run);
          frames.pool_base = Some(page * FRAME_SIZE);
          break;
        }
      } else {
        run = 0;
      }
    }
    frames.pool_base?;
  }
  #[cfg(any(test, feature = "frame_trial"))]
  let reported = if TRIAL {
    frames.available.0.iter().map(|word| word.count_ones() as usize).sum::<usize>()
  } else { 0 };
  for (index, bits) in frames.available.0.iter_mut().enumerate() {
    frames.stats.reserved += (*bits & reserved.0[index]).count_ones() as usize;
    *bits &= !reserved.0[index];
    if *bits != 0 { frames.first_word = frames.first_word.min(index); }
    frames.stats.capacity += bits.count_ones() as usize;
  }
  #[cfg(any(test, feature = "frame_trial"))]
  if TRIAL {
    trace.check("pool-accounting");
    let first = frames.pool_base? / FRAME_SIZE;
    if frames.stats.capacity + frames.stats.reserved != reported
      || (first..first + fdt::POOL_BYTES / FRAME_SIZE).any(|page| frames.available.contains(page))
    { return None; }
  }
  frames.stats.free = frames.stats.capacity;
  trace.check("accepted");
  Some(frames)
}

/// # Safety
/// Firmware must supply readable, stable boot records outside the live image
/// and stack. Bounds checks cannot establish that physical memory is present.
pub(crate) unsafe fn boot_records<'a>(address: usize, kernel_end: usize, limit: usize, trace: &mut fdt::Trace) -> Option<&'a [u8]> {
  trace.check("null");
  if address == 0 { return None; }
  trace.check("alignment");
  if !address.is_multiple_of(8) { return None; }
  trace.check("pointer-overlap");
  let ceiling = if address < FRAME_SIZE { FRAME_SIZE } else if address >= kernel_end { limit } else { return None };
  trace.check("bounds");
  let room = ceiling.checked_sub(address)?;
  if room < 8 { return None; }
  let ptr = address as *const u8;
  // SAFETY: the firmware contract covers the header and indicated record bytes.
  let header = unsafe { ptr.cast::<[u8; 8]>().read() };
  trace.check("format");
  let len = if header[..4] == 0xd00d_feedu32.to_be_bytes() {
    let len = u32::from_be_bytes(header[4..].try_into().ok()?) as usize;
    trace.check("fdt-length");
    #[cfg(any(test, feature = "handoff"))]
    { trace.record.format = "FDT"; trace.record.declared = len; }
    if !(40..=fdt::MAX_BYTES).contains(&len) || len > room { return None; }
    len
  } else if address == 0x100 {
    #[cfg(any(test, feature = "handoff"))]
    { trace.record.format = "ATAG"; }
    4096
  } else {
    return None;
  };
  Some(unsafe { core::slice::from_raw_parts(ptr, len) })
}

#[cfg(test)]
mod tests {
  use super::*;
  const P: usize = FRAME_SIZE;
  const MEM: u32 = 0x5441_0002;
  const INITRD: u32 = 0x5442_0005;

  fn tags(records: &[(u32, usize, usize)]) -> Vec<u8> {
    let mut words = vec![5, 0x5441_0001, 1, 4096, 0];
    for &(tag, a, b) in records { words.extend([4, tag, a as u32, b as u32]); }
    words.extend([0, 0]);
    words.into_iter().flat_map(u32::to_le_bytes).collect()
  }

  #[test]
  fn overlapping_banks_duplicates_and_unaligned_reservations() {
    let bytes = tags(&[
      (INITRD, 66 * P - 1, 2), (MEM, 68 * P, 0), (MEM, 7 * P, 63 * P),
      (INITRD, 65 * P, P), (MEM, 5 * P - 2, 72 * P + 1), (MEM, 2 * P, 100 * P),
    ]);
    let mut frames = discover(&bytes, 0x100, 63 * P, 100 * P).unwrap();
    assert_eq!(frames.source, "ATAG");
    assert_eq!(frames.stats.reserved, 65);
    assert_eq!(frames.stats.capacity, 8);
    for i in 0..102 {
      let mapped = (1..65).contains(&i) || (67..70).contains(&i) || (73..76).contains(&i);
      assert_eq!(frames.maps_ram(i * P, 63 * P), mapped, "page {i}");
    }
    for page in [63, 64, 67, 68, 69, 73, 74, 75] { assert_eq!(frames.take(), Some(page * P)); }
    assert_eq!(frames.take(), None);
    assert_eq!(frames.stats, FrameStats { capacity: 8, current: 8, peak: 8, failures: 1, free: 0, reserved: 65 });
    for page in [75, 64, 63] { frames.release(page * P); }
    assert_eq!(frames.stats.free, 3);
    assert_eq!(frames.stats.current, 5);
    assert_eq!(frames.stats.peak, 8);
    for page in [63, 64, 75] { assert_eq!(frames.take(), Some(page * P)); }
    assert_eq!(frames.take(), None);
    assert_eq!(frames.stats.failures, 2);
  }

  #[test]
  fn stress_fragmentation_order_and_recovery_across_bitmap_words() {
    use std::cell::RefCell;
    struct Lease<'a>(usize, &'a RefCell<Frames>);
    impl Drop for Lease<'_> {
      fn drop(&mut self) { self.1.borrow_mut().release(self.0); }
    }
    let start = std::time::Instant::now();
    for n in [2, 3, 63, 64, 65, 14116, STRESS_LIMIT] {
      let bytes = tags(&[(MEM, (n + 3) * P, 0), (INITRD, 2 * P, P)]);
      let frames = RefCell::new(discover(&bytes, 0x100, 2 * P, usize::MAX).unwrap());
      let mut slots: Vec<_> = (0..n).map(|_| Slot::Hole(0)).collect();
      for pass in 1..=8 {
        let mut words = vec![None; n];
        stress(&mut slots, || frames.borrow_mut().take().map(|a| Lease(a, &frames)), |f| f.0,
          |f, write, refill| {
            let index = f.0 / P - 3;
            if write { words[index] = Some(refill); }
            else { assert_eq!(words[index], Some(refill)); }
          }, || frames.borrow().stats);
        assert!(words.iter().enumerate().all(|(i, value)| *value == Some(i % 2 == 0)));
        assert_eq!(frames.borrow().stats.failures, 2 * pass);
        assert!(slots.iter().all(|s| matches!(s, Slot::Hole(0))));
      }
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
  }

  #[test]
  fn window_end_and_full_bitmap_words() {
    let bytes = tags(&[(MEM, u32::MAX as usize, P)]);
    let mut frames = discover(&bytes, 0x100, 9 * P + 1, usize::MAX).unwrap();
    assert_eq!(frames.stats.capacity, 65536 - 10);
    assert!(!frames.maps_ram(1 << 32, 10 * P));
    for page in 10..65536 { assert_eq!(frames.take(), Some(page * P)); }
    assert_eq!(frames.take(), None);
    frames.release(65535 * P);
    assert_eq!(frames.take(), Some(65535 * P));
    for limit in [0x3f00_0000, 0xfe00_0000] {
      let frames = discover(&bytes, 0x100, 10 * P, limit).unwrap();
      assert_eq!(frames.stats.capacity, limit / P - 10);
      assert!(frames.maps_ram(limit - 1, 10 * P));
      assert!(!frames.maps_ram(limit, 10 * P));
    }
  }

  #[test]
  fn malformed_tags_never_publish_partial_ram() {
    let good = tags(&[(MEM, 80 * P, 0)]);
    for end in 0..good.len() { assert!(discover(&good[..end], 0x100, 10 * P, 100 * P).is_none()); }
    assert!(discover(&good, P, 10 * P, 100 * P).is_none());
    for invalid in [(0, 1, 1), (MEM, 0, P), (INITRD, 8 * P, 1), (INITRD, 20 * P, 0)] {
      assert!(discover(&tags(&[(MEM, 80 * P, 0), invalid]), 0x100, 10 * P, 100 * P).is_none());
    }
    assert!(discover(&tags(&[]), 0x100, 10 * P, 100 * P).is_none());
    for offset in [0, 4, 20, 24, 36, 40] {
      let mut bytes = good.clone();
      bytes[offset] = 255;
      assert!(discover(&bytes, 0x100, 10 * P, 100 * P).is_none());
    }
  }

  #[test]
  fn empty_inventory_keeps_only_the_live_image_and_stack() {
    let mut frames = Frames::empty();
    assert_eq!(frames.source, "none");
    for (addr, valid) in [(0, false), (P - 1, false), (P, true), (9 * P - 1, true), (9 * P, false)] {
      assert_eq!(frames.maps_ram(addr, 9 * P), valid);
    }
    frames.stats.failures = usize::MAX;
    assert_eq!(frames.take(), None);
    assert_eq!(frames.stats.failures, usize::MAX);
  }

  #[test]
  fn handoff_boundaries_are_checked_before_reading() {
    for (addr, expected) in [(0, "null"), (1, "alignment"), (P - 7, "alignment"),
      (P, "pointer-overlap"), (8 * P, "pointer-overlap"), (100 * P, "bounds"), (usize::MAX - 7, "bounds")]
    {
      let mut trace = fdt::Trace::default();
      // All fail the address checks without touching memory.
      assert!(unsafe { boot_records(addr, 9 * P, 100 * P, &mut trace) }.is_none());
      assert_eq!(trace.record.reason, expected);
    }
    let mut data = [0u64; 5];
    let address = data.as_ptr().addr();
    for len in [0, 39, 40, 41, fdt::MAX_BYTES + 1] {
      data[0] = (0xd00d_feed_0000_0000u64 | len as u64).to_be();
      // The test buffer is aligned and readable up to the supplied ceiling.
      let mut trace = fdt::Trace::default();
      let result = unsafe { boot_records(data.as_ptr() as usize, P, address + 40, &mut trace) };
      assert_eq!(trace.record.format, "FDT");
      assert_eq!(trace.record.declared, len);
      if len != 40 { assert_eq!(trace.record.reason, "fdt-length"); }
      assert_eq!(result.map(<[u8]>::len), (len == 40).then_some(40));
    }
  }
}
