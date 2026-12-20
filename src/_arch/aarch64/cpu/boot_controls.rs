// SPDX-License-Identifier: MIT OR Apache-2.0

//! Arm A-profile EL2 controls for the non-VHE return to EL1.

pub const CNTHCTL_EL2: u64 = (1 << 1) | 1; // EL1PCEN, EL1PCTEN
pub const HCR_EL2: u64 = 1 << 31; // RW: AArch64 at EL1
pub const SPSR_EL2: u64 = (0b1111 << 6) | 0b0101; // DAIF masked, M = EL1h (SP_EL1)
