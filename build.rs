// SPDX-License-Identifier: MIT OR Apache-2.0
// Adapted for HOS from Rust Raspberry Pi OS Tutorials by Andre Richter and contributors.
use std::{env, fs, process};

// Reject invalid board selections before compiling the board-dependent kernel modules.
#[cfg(not(any(feature = "bsp_rpi3", feature = "bsp_rpi4")))]
compile_error!("No BSP selected. Enable exactly one of `bsp_rpi3` or `bsp_rpi4`.");

#[cfg(all(feature = "bsp_rpi3", feature = "bsp_rpi4"))]
compile_error!("Conflicting BSPs. Enable only one of `bsp_rpi3` or `bsp_rpi4`.");

fn main() {
    let ld_script_path = match env::var("LD_SCRIPT_PATH") {
        Ok(var) => var,
        _ => process::exit(0),
    };

    let files = fs::read_dir(ld_script_path).unwrap();
    files
        .filter_map(Result::ok)
        .filter(|d| {
            if let Some(e) = d.path().extension() {
                e == "ld"
            } else {
                false
            }
        })
        .for_each(|f| println!("cargo:rerun-if-changed={}", f.path().display()));
}
