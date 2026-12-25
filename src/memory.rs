// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Bounded kernel storage and ownership of identity-mapped physical frames.

pub mod arena;
pub mod pool;
pub(crate) mod mmu;
mod fdt;
mod physical;

use crate::{
  bsp::memory::{kernel_end, RAM_LIMIT},
  exception::asynchronous::Local,
  interrupt::LocalIrq,
  synchronization::{SpinLock, interface::Mutex},
};
pub(crate) use physical::Frames;
pub(crate) use fdt::Trace;

#[cfg(feature = "handoff")]
pub(crate) fn report(address: usize, trace: Trace) {
  let r = trace.record;
  let kind = if r.format.is_empty() { "unknown" } else { r.format };
  crate::info!("Handoff: x0={:#x} kind={} declared={} bytes", address, kind, r.declared);
  for &(base, len, reserved) in r.ranges.iter().take(r.count) {
    crate::info!("Observed {} base={:#x} bytes={:#x}", if reserved { "reserved" } else { "RAM" }, base, len);
  }
  if !r.survey.is_empty() {
    let p = r.pool;
    if let Some(size) = p.request { crate::info!("Unplaced request bytes={:#x}", size); }
    crate::info!("Pool: linux,cma={} shared-dma-pool={} no-map={} reusable={} linux,cma-default={} malformed={}",
      p.linux_cma, p.shared, p.no_map, p.reusable, p.default_cma, p.malformed);
    crate::info!("Placement: alignment={:x?} windows={} first={:x?}", p.alignment, p.windows, p.first);
    crate::info!("Bindings: handle={:?} phandle-fields={} memory-region-matches={} bad-cells={}",
      p.handle, r.owners, r.references, r.bad_refs);
    crate::info!("Survey: {} cursor={} unplaced={}", r.survey, r.stopped, r.unplaced);
  }
  crate::info!("Handoff result: {} cursor={} omitted={}", r.reason, r.offset, r.count.saturating_sub(r.ranges.len()));
}
pub use physical::{FRAME_SIZE, FrameStats};

static FRAMES: SpinLock<Option<Frames>> = SpinLock::new(None);

/// # Safety
/// Called once before translation, with the bootloader's readable metadata pointer.
pub(crate) unsafe fn discover(address: usize, trace: &mut Trace) -> Frames {
  let end = kernel_end();
  unsafe { physical::boot_records(address, end, RAM_LIMIT, trace) }
    .and_then(|bytes| physical::inventory(bytes, address, end, RAM_LIMIT, trace))
    .unwrap_or_else(Frames::empty)
}

pub(crate) fn install(frames: Frames) {
  FRAMES.lock(|slot| {
    assert!(slot.is_none());
    *slot = Some(frames);
  });
}

fn with_frames<T>(f: impl FnOnce(&mut Frames) -> T) -> T {
  Local.with_masked(|| FRAMES.lock(|slot| f(slot.as_mut().expect("Frames not initialized"))))
}

/// Exclusive frame lease. Drop to return it; forgetting it leaks the frame.
#[must_use]
pub struct Frame(usize);

impl Frame {
  /// Identity-mapped physical address. Contents are unspecified, not zeroed.
  pub fn address(&self) -> usize { self.0 }
}

impl Drop for Frame {
  fn drop(&mut self) { with_frames(|frames| frames.release(self.0)); }
}

/// Claim one frame after memory initialization, or return `None` on exhaustion.
pub fn alloc_frame() -> Option<Frame> { with_frames(Frames::take).map(Frame) }

/// Snapshot of the shared frame allocator after memory initialization.
pub fn frame_stats() -> FrameStats { with_frames(|frames| frames.stats) }

#[cfg(feature = "frame_trial")]
pub(crate) fn test_frame(firmware: usize, stage: &str) {
  use crate::common::BootMapping::{Ram, Unmapped};
  let before = frame_stats();
  let (pool, blob_end) = with_frames(|frames| (frames.pool_base, frames.blob_end));
  let Some(base) = pool else {
    assert_eq!(before, FrameStats::default());
    assert!(alloc_frame().is_none());
    crate::info!("Frame trial: rejected {} | no writes", stage);
    return;
  };
  let end = base + fdt::POOL_BYTES;
  assert_eq!(stage, "accepted");
  assert_eq!(before.free, before.capacity);
  assert!(before.reserved >= fdt::POOL_BYTES / FRAME_SIZE);
  crate::info!("Frame trial: pool={:#x}..{:#x} kernel-end={:#x} fdt={:#x}", base, end, kernel_end(), firmware);
  Local.with_masked(|| {
    for page in (firmware / FRAME_SIZE * FRAME_SIZE..blob_end).step_by(FRAME_SIZE) {
      mmu::verify_translation(page, Unmapped).unwrap();
    }
    for page in (base..end).step_by(FRAME_SIZE) {
      mmu::verify_translation(page, Unmapped).unwrap();
    }
  });
  let Some(frame) = alloc_frame() else {
    assert_eq!(before.free, 0);
    crate::info!("Frame trial: exhausted | no writes");
    return;
  };
  let addr = frame.address();
  assert!(addr >= kernel_end() && addr.is_multiple_of(FRAME_SIZE) && !(base..end).contains(&addr));
  assert_eq!(frame_stats(), FrameStats { free: before.free - 1, current: 1, peak: 1, ..before });
  Local.with_masked(|| mmu::verify_translation(addr, Ram)).unwrap();
  let first = addr as *mut u64;
  let last = (addr + FRAME_SIZE - 8) as *mut u64;
  // SAFETY: the live lease exclusively owns both aligned words in one
  // verified writable identity mapping. Never touch them after drop.
  unsafe {
    first.write_volatile(0x0123_4567_89ab_cdef);
    last.write_volatile(0xfedc_ba98_7654_3210);
    assert_eq!(first.read_volatile(), 0x0123_4567_89ab_cdef);
    assert_eq!(last.read_volatile(), 0xfedc_ba98_7654_3210);
  }
  drop(frame);
  let restored = FrameStats { peak: 1, ..before };
  assert_eq!(frame_stats(), restored);
  assert_eq!(alloc_frame().unwrap().address(), addr);
  assert_eq!(frame_stats(), restored);
  crate::info!("Frame trial: verified frame={:#x} pool-unmapped write read release reuse", addr);
  #[cfg(feature = "frame_stress")]
  stress_frames(base..end, firmware..blob_end);
}

#[cfg(feature = "frame_stress")]
fn stress_frames(pool: core::ops::Range<usize>, blob: core::ops::Range<usize>) {
  use crate::synchronization::BootLock;
  use physical::{Slot, STRESS_LIMIT};
  // Boot core only, never touched by interrupts. Keep the lease array off
  // the stack and outside the very allocator we are about to exhaust.
  static SLOTS: BootLock<[Slot<Frame>; STRESS_LIMIT]> = BootLock::new([const { Slot::Hole(0) }; STRESS_LIMIT]);
  let n = frame_stats().capacity;
  if !(2..=STRESS_LIMIT).contains(&n) {
    crate::info!("Frame stress: skipped capacity={}", n);
    return;
  }
  crate::info!("Frame stress: begin frames={}", n);
  let start = crate::time::time_manager().uptime();
  SLOTS.lock(|slots| physical::stress(&mut slots[..n], alloc_frame, Frame::address,
    |frame, write, refill| {
      let addr = frame.address();
      assert!(addr >= kernel_end() && addr + FRAME_SIZE <= RAM_LIMIT && !pool.contains(&addr));
      assert!(addr + FRAME_SIZE <= blob.start || addr >= blob.end);
      if write {
        Local.with_masked(|| mmu::verify_translation(addr, crate::common::BootMapping::Ram)).unwrap();
      }
      let tag = addr as u64 ^ if refill { 0x5a5a_5a5a_5a5a_5a5a } else { 0xa5a5_a5a5_a5a5_a5a5 };
      for (offset, value) in [(0, tag), (FRAME_SIZE - 8, !tag)] {
        let ptr = (addr + offset) as *mut u64;
        // SAFETY: each live lease owns a distinct aligned, identity-mapped
        // frame. Each read follows a write during that same lease.
        unsafe {
          if write { ptr.write_volatile(value); }
          else { assert_eq!(ptr.read_volatile(), value); }
        }
      }
    }, frame_stats));
  let elapsed = crate::time::time_manager().uptime() - start;
  let stats = frame_stats();
  crate::info!("Frame stress: restored={} refilled={} peak={} failures={} ns={}",
    stats.free, n.div_ceil(2), stats.peak, stats.failures, elapsed.as_nanos());
}

#[cfg(feature = "memory_test")]
pub(crate) fn test_memory(firmware: usize) {
  use crate::common::BootMapping::{Ram, Unmapped};
  let before = frame_stats();
  if before.capacity == 0 {
    assert!(alloc_frame().is_none());
    assert_eq!(frame_stats(), FrameStats { failures: 1, ..before });
    Local.with_masked(|| mmu::verify_translation(kernel_end(), Unmapped)).unwrap();
    crate::info!("Memory: empty fallback verified");
    return;
  }
  let a = alloc_frame().unwrap();
  let b = alloc_frame().unwrap();
  let addr = a.address();
  assert_eq!(addr, kernel_end());
  assert_eq!(addr % FRAME_SIZE, 0);
  assert_ne!(addr, b.address());
  assert_eq!(frame_stats().current, 2);
  Local.with_masked(|| {
    mmu::verify_translation(addr, Ram).unwrap();
    mmu::verify_translation(firmware, Unmapped).unwrap();
    mmu::verify_translation(0x3f_0000, Ram).unwrap();
    mmu::verify_translation(0x40_0000, Unmapped).unwrap();
    mmu::verify_translation(0x41_0000, Unmapped).unwrap();
    mmu::verify_translation(0x42_0000, Ram).unwrap();
  });
  for offset in [0, FRAME_SIZE - 8] {
    let ptr = (addr + offset) as *mut u64;
    // SAFETY: a owns this aligned, writable frame through both accesses.
    unsafe {
      ptr.write_volatile(0x1234_5678_9abc_def0);
      assert_eq!(ptr.read_volatile(), 0x1234_5678_9abc_def0);
    }
  }
  drop(a);
  assert_eq!(alloc_frame().unwrap().address(), addr);
  drop(b);
  assert_eq!(frame_stats(), FrameStats { peak: 2, ..before });
  let pool = pool::Pool::<_, 1>::new();
  let value = pool.alloc(42).unwrap();
  assert!(pool.alloc(1).is_err());
  assert_eq!(value.into_inner(), 42);
  let mut arena = arena::Arena::<64>::new();
  assert_eq!(arena.alloc(8, 16).unwrap().as_ptr().addr() % 16, 0);
  arena.reset();
  assert_eq!(arena.stats().current, 0);
  crate::info!("Memory: frame reuse, carveout, pool and arena verified");
}
