// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[test]
fn ranges_are_checked_before_any_write() {
  assert_eq!(validate(0, 0, 0), Err(Error::Length));
  assert_eq!(validate(0, 129, 256), Err(Error::Length));
  assert_eq!(validate(0, 128, 128), Ok(()));
  assert_eq!(validate(0, 1, 0), Err(Error::Range));
  assert_eq!(validate(u64::MAX, 1, u64::MAX), Err(Error::Overflow));
  assert_eq!(validate(u64::MAX - 1, 1, u64::MAX), Ok(()));
  let mut cache = Cache::new(Ram([[0; 512]; 8]));
  assert_eq!(cache.step(Op::Write, 7, 2, 0, &mut [1; 512]), Ready(Err(Error::Range)));
  assert_eq!(cache.stats, Stats::default());
  assert_eq!(cache.device.0[7], [0; 512]);
}

#[test]
fn cold_reads_write_through_and_collisions_match_a_reference_disk() {
  let mut cache = Cache::new(Ram([[0; 512]; 16]));
  let mut model = [[0; 512]; 16];
  let mut seed = 42u32;
  for n in 0..50_000 {
    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    let index = (seed >> 28) as usize;
    let mut data = [n as u8; 512];
    let op = if seed & 1 == 0 { Op::Read } else { Op::Write };
    assert_eq!(cache.step(op, index as u64, 1, 0, &mut data), Ready(Ok(())));
    if op == Op::Write { model[index] = data; }
    assert_eq!(model[index], data);
    assert_eq!(cache.device.0[index], data);
  }
  assert_eq!(cache.stats.hits + cache.stats.misses, 25_000);
  assert_eq!(cache.stats.writes, 25_000);
  assert!(cache.stats.evictions > 20_000);
}

struct Slow { calls: usize, fail: bool }
impl Device for Slow {
  fn capacity(&mut self) -> Poll<Result<u64, Error>> { Ready(Ok(16)) }
  fn transfer(&mut self, _: Op, _: u64, _: &mut Sector) -> Poll<Result<(), Error>> {
    self.calls += 1;
    if self.calls % 2 == 1 { return Pending; }
    if self.fail { return Ready(Err(Error::Timeout)); }
    Ready(Ok(()))
  }
}

#[test]
fn performance_four_lines_under_2304_bytes_and_no_hot_transfers() {
  assert!(size_of::<Cache<Slow>>() <= 2304);
  let mut c = Cache::new(Slow { calls: 0, fail: false });
  let mut data = [0; 512];
  for i in 0..4 {
    assert_eq!(c.step(Op::Read, i, 1, 0, &mut data), Pending);
    assert_eq!(c.device.calls, 2 * i as usize + 1);
    assert_eq!(c.step(Op::Read, i, 1, 0, &mut data), Ready(Ok(())));
  }
  for i in 0..100_000 {
    assert_eq!(c.step(Op::Read, i % 4, 1, 0, &mut data), Ready(Ok(())));
  }
  assert_eq!(c.device.calls, 8);
  assert_eq!(c.stats, Stats { hits: 100_000, misses: 4, ..Stats::default() });
  c.stats.hits = usize::MAX;
  assert_eq!(c.step(Op::Read, 0, 1, 0, &mut data), Ready(Ok(())));
  assert_eq!(c.stats.hits, usize::MAX);
}

#[test]
fn pending_and_failed_writes_never_publish_speculative_bytes() {
  let mut c = Cache::new(Slow { calls: 0, fail: false });
  let mut data = [3; 512];
  assert_eq!(c.step(Op::Write, 0, 1, 0, &mut data), Pending);
  assert_eq!(c.step(Op::Write, 0, 1, 0, &mut data), Ready(Ok(())));
  c.device.fail = true;
  data.fill(4);
  assert_eq!(c.step(Op::Write, 0, 1, 0, &mut data), Pending);
  assert_eq!(c.lines[0], Some((0, [3; 512])));
  assert_eq!(c.step(Op::Write, 0, 1, 0, &mut data), Ready(Err(Error::Timeout)));
  assert_eq!(c.stats, Stats { writes: 1, failures: 1, ..Stats::default() });
  c.device.fail = false;
  assert_eq!(c.step(Op::Read, 0, 1, 0, &mut data), Pending);
  assert_eq!(c.step(Op::Read, 0, 1, 0, &mut data), Ready(Ok(())));
}
