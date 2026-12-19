// SPDX-License-Identifier: MIT OR Apache-2.0

use super::scheduler::Step;

#[derive(Default)]
pub struct Echo {
  pending: Option<char>,
}

impl Echo {
  /// Bound both successful sends and FIFO checks, even under continuous input.
  pub fn step(
    &mut self,
    mut read: impl FnMut() -> Option<char>,
    mut send: impl FnMut(char) -> bool,
    retry_at: impl FnOnce() -> u64,
  ) -> Step {
    for _ in 0..16 {
      let Some(c) = self.pending.take().or_else(&mut read) else { return Step::Wait; };
      if !send(c) {
        self.pending = Some(c);
        return Step::SleepUntil(retry_at());
      }
    }
    Step::Yield
  }
}
