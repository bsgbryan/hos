// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::{bsp, common::BootMapping, exception::{self, asynchronous::Local}, interrupt::LocalIrq, memory::mmu};
use core::sync::atomic::{AtomicUsize, Ordering};

static ONLINE: AtomicUsize = AtomicUsize::new(0);
static QUEUES: [Worker<16>; WORKERS] = [const { Worker::new() }; WORKERS];

/// Physical core in the Pi's single cluster.
pub fn current_core() -> usize {
  let mpidr: usize;
  unsafe { core::arch::asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nostack, nomem, preserves_flags)); }
  mpidr & 0xff
}

/// Bit n is set once core n has initialized its local interrupt controller.
pub fn online_mask() -> usize { ONLINE.load(Ordering::Acquire) }

/// Pin a cooperative job to core 1, 2 or 3. Each queue holds 16 jobs.
/// Callbacks execute outside the queue lock with IRQs enabled. Do not block
/// or access boot-only services (console and alarm queue) on a worker.
pub fn submit(core: usize, turn: Turn, state: usize) -> Result<(), SubmitError> {
  let worker = &QUEUES[worker_index(core, online_mask())?];
  Local.with_masked(|| {
    if worker.enqueue(Job { turn, state })? { bsp::send_ipi(core); }
    Ok(())
  })
}

pub(crate) fn start() -> usize {
  // Publish the boot core's completed distributor configuration before any
  // worker touches its banked registers. SEV is only a startup broadcast.
  ONLINE.store(1, Ordering::Release);
  unsafe { core::arch::asm!("dsb sy", "sev", options(nostack, preserves_flags)); }
  let clock = crate::time::time_manager();
  let timeout = u64::from(clock.frequency().get()) / 2;
  wait_for_workers(online_mask, || clock.now(), timeout)
}

pub(crate) extern "C" fn worker_entry(core: usize) -> ! {
  exception::handling_init();
  // SAFETY: the firmware release follows final table population and DSB.
  if unsafe { mmu::enable_worker_mmu() }.is_err() { crate::cpu::wait_forever(); }
  while online_mask() & 1 == 0 { crate::cpu::wait_for_event(); }
  assert_eq!(current_core(), core);
  assert!(exception::current_privilege_level().0 == exception::PrivilegeLevel::Kernel);
  let top = bsp::memory::worker_base() + core * 2 * PAGE;
  let sp: usize;
  unsafe { core::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags)); }
  crate::common::check_stack(top - PAGE, top, sp, top).unwrap();
  for (address, mapping) in [
    (top - 2 * PAGE, BootMapping::Unmapped), (top - PAGE - 1, BootMapping::Unmapped),
    (top - PAGE, BootMapping::Ram), (top - 1, BootMapping::Ram),
  ] { mmu::verify_translation(address, mapping).unwrap(); }
  crate::time::init();
  bsp::enable_worker(core);
  Local.unmask();
  let worker = &QUEUES[core - 1];
  ONLINE.fetch_or(1 << core, Ordering::Release);
  loop {
    let job = Local.wait_for(|| worker.take());
    worker.run(core, job);
  }
}
