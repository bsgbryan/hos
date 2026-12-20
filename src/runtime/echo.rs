// SPDX-License-Identifier: MIT OR Apache-2.0

use super::scheduler::Step;

#[derive(Default)]
pub struct Echo {
  bytes: [u8; 16],
  len: usize,
}

impl Echo {
  /// A full device queue registers a space wakeup. Retain the batch until it
  /// is accepted and never consume later RX data ahead of it.
  pub fn step(&mut self, mut read: impl FnMut() -> Option<char>, send: impl FnOnce(&[u8]) -> bool) -> Step {
    let retry = self.len != 0;
    if !retry {
      while self.len < self.bytes.len() {
        let Some(c) = read() else { break };
        self.bytes[self.len] = c as u8;
        self.len += 1;
      }
    }
    if self.len == 0 || !send(&self.bytes[..self.len]) { return Step::Wait; }
    let more = retry || self.len == self.bytes.len();
    self.len = 0;
    if more { Step::Yield } else { Step::Wait }
  }
}
