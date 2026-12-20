// SPDX-License-Identifier: MIT OR Apache-2.0

//! HOS adapter for Legion. Configure borrowed stores before handing the world
//! to `task` at boot. Workers submit values, never world borrows. Core zero
//! runs one batch per turn, in FIFO acceptance order, without a periodic clock.
//! See `runtime/ecs_test.rs` for a position/velocity example.

pub use legion::*;

#[path = "ecs/runner.rs"]
mod runner;
pub use runner::*;
#[cfg(test)]
#[path = "ecs/tests.rs"]
mod tests;
