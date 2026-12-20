// SPDX-License-Identifier: MIT OR Apache-2.0
// Adapted for HOS from Rust Raspberry Pi OS Tutorials by Andre Richter and contributors.

// Reject invalid board selections before compiling the board-dependent kernel modules.
#[cfg(not(any(feature = "bsp_rpi3", feature = "bsp_rpi4")))]
compile_error!("No BSP selected. Enable exactly one of `bsp_rpi3` or `bsp_rpi4`.");

#[cfg(all(feature = "bsp_rpi3", feature = "bsp_rpi4"))]
compile_error!("Conflicting BSPs. Enable only one of `bsp_rpi3` or `bsp_rpi4`.");

#[cfg(all(feature = "adventure", any(feature = "sim_test", feature = "fs_test", feature = "block_test")))]
compile_error!("Adventure requires exclusive simulation and SD access; disable sim_test, fs_test and block_test.");

#[cfg(all(feature = "explorer", any(feature = "simulation", feature = "fs_test", feature = "block_test",
    feature = "scheduler_test", feature = "io_test")))]
compile_error!("Explorer requires exclusive console and storage access; disable simulation and conflicting test images.");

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
