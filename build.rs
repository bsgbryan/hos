// SPDX-License-Identifier: MIT OR Apache-2.0
// Adapted for HOS from Rust Raspberry Pi OS Tutorials by Andre Richter and contributors.

// Reject invalid board selections before compiling the board-dependent kernel modules.
#[cfg(not(any(feature = "bsp_rpi3", feature = "bsp_rpi4")))]
compile_error!("No BSP selected. Enable exactly one of `bsp_rpi3` or `bsp_rpi4`.");

#[cfg(all(feature = "bsp_rpi3", feature = "bsp_rpi4"))]
compile_error!("Conflicting BSPs. Enable only one of `bsp_rpi3` or `bsp_rpi4`.");

#[cfg(all(feature = "desktop", any(feature = "sim_test", feature = "fs_test", feature = "block_test",
    feature = "scheduler_test", feature = "io_test", feature = "ecs_test", feature = "channel_test",
    feature = "exception_test", feature = "timer_test", feature = "memory_test", feature = "smp_test")))]
compile_error!("Desktop owns the console, display and storage; disable diagnostic images.");

#[cfg(all(feature = "adventure", not(feature = "desktop"), any(feature = "sim_test", feature = "fs_test", feature = "block_test")))]
compile_error!("Adventure requires exclusive simulation and SD access; disable sim_test, fs_test and block_test.");

#[cfg(all(feature = "explorer", not(feature = "desktop"), any(feature = "simulation", feature = "fs_test", feature = "block_test",
    feature = "scheduler_test", feature = "io_test")))]
compile_error!("Explorer requires exclusive console and storage access; disable simulation and conflicting test images.");

#[cfg(all(any(feature = "handoff", feature = "uart_trial", feature = "frame_trial"), any(
    all(feature = "frame_trial", any(feature = "handoff", feature = "uart_trial")),
    all(feature = "handoff", feature = "uart_trial"), feature = "simulation", feature = "explorer", feature = "sim_test",
    feature = "fs_test", feature = "block_test", feature = "scheduler_test", feature = "io_test",
    feature = "ecs_test", feature = "channel_test", feature = "exception_test", feature = "timer_test",
    feature = "memory_test", feature = "smp_test")))]
compile_error!("Physical diagnostics require an exclusive serial image.");

fn main() {
    // The native harnesses reuse the BSP guards, but never the Pi linker script.
    if env!("CARGO_PKG_NAME") == "hos-host-tests" {
        println!("cargo:rerun-if-changed=../build.rs");
        return;
    }
    let root = match env!("CARGO_PKG_NAME") {
        "hos" => env!("CARGO_MANIFEST_DIR"),
        "hos-adventure" | "hos-explorer" => concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
        other => panic!("Unknown HOS image package: {other}"),
    };
    let script = format!("{root}/src/bsp/raspberrypi/kernel.ld");
    println!("cargo:rerun-if-changed={script}");
    println!("cargo:rustc-link-arg-bins=--script={script}");
}
