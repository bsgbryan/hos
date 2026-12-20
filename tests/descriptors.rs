// SPDX-License-Identifier: MIT OR Apache-2.0

//! rustc --edition=2024 -D warnings -D linker-messages --test tests/descriptors.rs -o target/descriptors
//! Host fixtures supply linker bounds, worker guards and frame availability.

#[path = "../src/_arch/aarch64/memory/mmu/descriptor.rs"]
mod descriptor;
#[path = "../src/_arch/aarch64/memory/mmu/translation_table.rs"]
mod translation_table;

use descriptor::{Memory, page, table};
use translation_table::BootTables;
#[allow(dead_code)]
#[path = "../src/common.rs"]
mod common;
#[allow(dead_code)]
#[path = "../src/_arch/aarch64/memory/mmu_controls.rs"]
mod controls;
#[path = "../src/memory/mmu/layout.rs"]
mod layout;
use layout::BootLayout;

const LAST: u64 = 0x0000_ffff_ffff_0000;
const CODE: u64 = 0x0040_0000_0000_0787;
const RAM: u64 = 0x0060_0000_0000_0707;
const MMIO: u64 = 0x0060_0000_0000_0603;

#[test]
fn exact_descriptor_words() {
  assert_eq!(table(0), Ok(3));
  assert_eq!(table(LAST), Ok(0x0000_ffff_ffff_0003));
  for (device, ro, xn, expected) in [
    (false, false, false, 0x0040_0000_0000_0707),
    (false, false, true, RAM),
    (false, true, false, CODE),
    (false, true, true, 0x0060_0000_0000_0787),
    (true, false, false, 0x0040_0000_0000_0603),
    (true, false, true, MMIO),
    (true, true, false, 0x0040_0000_0000_0683),
    (true, true, true, 0x0060_0000_0000_0683),
  ] {
    for address in [0, 0x1_0000, LAST] {
      let kind = if device { Memory::Device(0) } else { Memory::Normal(1) };
      assert_eq!(page(address, kind, ro, xn), Ok(address | expected));
    }
  }
  assert_eq!(page(0, Memory::Normal(7), false, false), Ok(0x0040_0000_0000_071f));
}

#[test]
fn diagnostics_reject_truncation_and_field_spill() {
  for (address, message) in [
    (1, "Descriptor address is not 64 KiB aligned"),
    (0xffff, "Descriptor address is not 64 KiB aligned"),
    (1 << 48, "Descriptor address exceeds 48 bits"),
    (1 << 63, "Descriptor address exceeds 48 bits"),
  ] {
    assert_eq!(table(address), Err(message));
    assert_eq!(page(address, Memory::Device(0), false, true), Err(message));
  }
  for kind in [Memory::Normal(8), Memory::Device(u64::MAX)] {
    assert_eq!(page(0, kind, false, true), Err("Descriptor MAIR index exceeds 3 bits"));
  }
}

#[test]
fn stress_address_and_index_fields() {
  for i in 0..1_048_576_u64 {
    let address = (i.wrapping_mul(0x9e37_79b1) & 0xffff_ffff) << 16;
    let index = i % 8;
    assert_eq!(table(address), Ok(address + 3));
    assert_eq!(page(address, Memory::Device(index), false, true), Ok(address + MMIO + 4 * index));
    assert!(table(address + 1 + i % 65535).is_err());
  }
}

mod memory {
  pub const FRAME_SIZE: usize = 65536;
  pub mod mmu { pub(crate) use crate::layout::{BootLayout, VA_BITS}; }
}

mod smp {
  pub fn is_guard(base: usize, address: usize) -> bool {
    matches!(address.wrapping_sub(base), 0 | 0x20000 | 0x40000)
  }
}

const PI3: BootLayout = BootLayout {
  code: 0x80000..0xa0000,
  devices: 0x3f00_0000..0x4001_0000,
  workers: 0x180000,
  kernel_end: 0x1e0000,
};
const PI4: BootLayout = BootLayout { devices: 0xfe00_0000..0xff85_0000, ..PI3 };
const PAGES: usize = 65536;

#[test]
fn policy_precedence_and_holes() {
  use common::BootMapping::*;
  for (address, expected) in [
    (0, Unmapped), (0x70000, Ram), (0x80000, Code), (0x90000, Code), (0xa0000, Ram),
    (0x180000, Unmapped), (0x190000, Ram), (0x1c0000, Unmapped), (0x1d0000, Ram),
    (0x3f00_0000, Device), (0x4000_0000, Device),
  ] {
    assert!(PI3.classify(address, || true) == expected, "{address:#x}");
  }
  assert!(PI4.classify(PI4.kernel_end, || false) == Unmapped);
  assert!(PI4.classify(0xffff_0000, || false) == Unmapped);
}

fn words(tt: &BootTables) -> &[u64] {
  // SAFETY: repr(C) arrays of u64, excluding tail padding.
  unsafe { std::slice::from_raw_parts(std::ptr::from_ref(tt).cast(), PAGES + 8) }
}

fn with_tables(test: impl FnOnce(&mut BootTables) + Send + 'static) {
  std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
    let mut tables = BootTables::empty();
    assert_eq!(std::ptr::from_ref(&tables).addr() % memory::FRAME_SIZE, 0);
    assert_eq!(tables.root_address() % memory::FRAME_SIZE as u64, 0);
    test(&mut tables);
  }).unwrap().join().unwrap();
}

#[test]
fn diagnostics_disconnect_old_root_and_allow_retry() {
  with_tables(|tt| {
    assert!(words(tt).iter().all(|&word| word == 0));
    for (bad, reason) in [
      (BootLayout { workers: 1, ..PI3 }, "Boot layout is not frame aligned"),
      (BootLayout { code: 0..65536, ..PI3 }, "Invalid boot region order"),
      (BootLayout { kernel_end: 0x4000_0000, ..PI3 }, "Invalid boot region order"),
      (BootLayout { devices: 0xfe00_0000..0x1_0001_0000, ..PI4 }, "Address out of range"),
    ] {
      tt.build(&PI3, |_| true).unwrap();
      assert_eq!(tt.build(&bad, |_| panic!("consulted RAM before validation")), Err(reason));
      assert_eq!(&words(tt)[PAGES..], &[0; 8]);
      tt.build(&PI4, |_| false).unwrap();
      assert_eq!(words(tt)[0x3f00], 0);
      assert!(words(tt)[PAGES..].iter().all(|link| *link != 0));
    }
  });
}

#[test]
fn stress_rebuild_both_boards_and_check_every_word() {
  with_tables(|tt| {
    let base = std::ptr::from_ref(&*tt) as u64;
    assert_eq!(tt.root_address(), base + 8 * 65536);
    for round in 0..32 {
      let (layout, devices) = if round % 2 == 0 { (PI3, 0x3f00..=0x4000) } else { (PI4, 0xfe00..=0xff84) };
      let available = round % 3 != 0;
      tt.build(&layout, |a| a < layout.kernel_end || (available && a < 0x3000_0000 && !(0x400000..0x420000).contains(&a))).unwrap();
      let (pages, tables) = words(tt).split_at(PAGES);
      for (i, &word) in tables.iter().enumerate() {
        assert_eq!(word, base + i as u64 * 65536 + 3);
      }
      for (i, &word) in pages.iter().enumerate() {
        let address = i as u64 * 65536;
        let expected = match i {
          0 | 24 | 26 | 28 | 64 | 65 => 0,
          8 | 9 => address | CODE,
          1..30 => address | RAM,
          30..0x3000 if available => address | RAM,
          _ if devices.contains(&i) => address | MMIO,
          _ => 0,
        };
        assert_eq!(word, expected, "round {round}, page {i:#x}");
      }
    }
  });
}

#[test]
fn full_build_budget() {
  with_tables(|tt| {
    let mut probes = 0;
    let start = std::time::Instant::now();
    tt.build(&PI3, |address| {
      probes += 1;
      address < 0x3000_0000
    }).unwrap();
    std::hint::black_box(words(tt));
    let elapsed = start.elapsed();
    // One pass, skipping null, two code pages, three guards and 257 device pages.
    assert_eq!(probes, PAGES - 1 - 2 - 3 - 257);
    eprintln!("host full build: {elapsed:?}, {probes} RAM probes");
    assert!(elapsed.as_millis() < 250, "host full build exceeded 250 ms: {elapsed:?}");
  });
}

#[test]
fn performance_budgets() {
  use std::{hint::black_box, time::Instant};
  // Eight L3 pages plus one aligned L2 allocation; no growth over the existing layout.
  assert_eq!(size_of::<BootTables>(), 9 * 65536);
  assert_eq!(align_of::<BootTables>(), 65536);
  // Coarse host regression guard, not a board latency target: 1 s per million pairs.
  let start = Instant::now();
  for i in 0..1_000_000_u64 {
    let address = black_box(i << 16);
    black_box(table(address).unwrap());
    black_box(page(address, Memory::Normal(1), false, true).unwrap());
  }
  let elapsed = start.elapsed();
  eprintln!("1M table + page pairs: {elapsed:?}");
  assert!(elapsed.as_secs() < 1, "host encoding budget exceeded: {elapsed:?}");
}
