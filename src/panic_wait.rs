// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! A panic handler that infinitely waits.

use crate::{cpu, println};
use core::panic::PanicInfo;

fn panic_prevent_reenter() {
    use core::sync::atomic::{AtomicBool, Ordering};

    #[cfg(not(target_arch = "aarch64"))]
    compile_error!("Add the traget_arch to above's check if the following code is safe to use");

    static PANIC_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

    // Exclusive atomics require normal memory. Before translation there is no
    // initialized console to report through, so park rather than fault again.
    use crate::memory::mmu::interface::MMU;
    if !crate::memory::mmu::mmu().is_enabled() || PANIC_IN_PROGRESS.swap(true, Ordering::Relaxed) {
        cpu::wait_forever();
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    use crate::interrupt::LocalIrq;
    crate::exception::asynchronous::Local.mask();
    panic_prevent_reenter();

    let timestamp = crate::time::time_manager().uptime();
    let (location, line, column) = match info.location() {
        Some(loc) => (loc.file(), loc.line(), loc.column()),
        _ => ("???", 0, 0),
    };

    println!(
        "[  {:>3}.{:06}] Kernel Panic!\n\nPanic location:\n\tFile: {}, line {}, column {},\n\n{}",
        timestamp.as_secs(),
        timestamp.subsec_micros(),
        location,
        line,
        column,
        info.message(),
    );

    cpu::wait_forever()
}
