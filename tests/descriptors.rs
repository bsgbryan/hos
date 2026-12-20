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

#[path = "../src/memory/fdt.rs"]
mod fdt;
#[path = "../src/memory/physical.rs"]
mod physical;
#[path = "../src/display.rs"]
mod display;

mod memory {
  pub(crate) use crate::physical::{Frames, FRAME_SIZE};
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
  framebuffer: 0..0,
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
      (BootLayout { framebuffer: 0x180000..0x200000, ..PI3 }, "Invalid framebuffer region"),
      (BootLayout { framebuffer: 0x3eff0000..0x3f010000, ..PI3 }, "Invalid framebuffer region"),
      (BootLayout { framebuffer: 0x3c000004..0x3c100000, ..PI4 }, "Boot layout is not frame aligned"),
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

fn reply(bus: u32, pitch: u32, size: u32) -> ([u32; 31], [u32; 7]) {
  let mode = [124, 0x80000000,
    0x48003, 8, 0x80000008, 768, 624,
    0x48004, 8, 0x80000008, 768, 624,
    0x48005, 4, 0x80000004, 32,
    0x48006, 4, 0x80000004, 1,
    0x48009, 8, 0x80000008, 0, 0,
    0x40001, 8, 0x80000008, bus, size, 0];
  (mode, [28, 0x80000000, 0x40008, 4, 0x80000004, pitch, 0])
}

fn inventory(start: u32, size: u32) -> physical::Frames {
  let bytes: Vec<_> = [2u32, 0x54410001, 4, 0x54410002, size, start, 0, 0]
    .into_iter().flat_map(u32::to_le_bytes).collect();
  physical::discover(&bytes, 0x100, PI3.kernel_end, PI4.devices.start).unwrap()
}

#[test]
fn framebuffer_request_and_malformed_response_diagnostics() {
  let frames = physical::Frames::empty();
  let (mode, stride) = reply(0xfc10_0000, 3072, 3072 * 624);
  let mut request = mode;
  request[1] = 0;
  for i in [4, 9, 14, 18, 22] { request[i] &= 0xff; }
  request[27..30].copy_from_slice(&[4, 65536, 0]);
  assert_eq!(display::MODE, request);
  assert_eq!(display::PITCH, [28, 0, 0x40008, 4, 0, 0, 0]);
  let mut layout = PI3;
  for i in 0..31 {
    if i == 28 || i == 29 { continue; }
    let mut bad = mode;
    bad[i] ^= 1;
    let error = display::validate(&bad, &stride, &mut layout, &frames).err().unwrap();
    assert_eq!(error, match i {
      0 | 1 | 30 => "Invalid framebuffer property response",
      5 | 6 | 10 | 11 | 15 | 19 | 23 | 24 => "Expected 768x624 RGB32 at offset zero",
      _ => "Missing or malformed framebuffer property tag",
    }, "mode word {i}");
  }
  for i in 0..7 {
    let mut bad = stride;
    bad[i] ^= 1;
    assert!(display::validate(&mode, &bad, &mut layout, &frames).is_err());
  }
  for (bus, pitch, size) in [
    (0, 3072, 3072 * 624), (0xc0080000, 3072, 3072 * 624),
    (0x7e000000, 3072, 3072 * 624), (0xfc100002, 3072, 3072 * 624),
    (0x3ef00000, 3072, 3072 * 624), (0xfff00000, 3072, 3072 * 624),
    (0xfc100000, 3072, u32::MAX), (0xfc100000, 3072, 3072 * 624 - 1),
    (0xfc100000, 3068, 3072 * 624), (0xfc100000, 3073, 4096 * 624),
    (0xfc100000, u32::MAX - 3, u32::MAX), (0xfc100000, 0, 0),
  ] {
    let (bad, pitch) = reply(bus, pitch, size);
    assert!(display::validate(&bad, &pitch, &mut layout, &frames).is_err(), "{bus:#x}");
  }
  assert_eq!(layout.framebuffer, 0..0);
}

#[test]
fn packed_scanout_may_end_exactly_at_board_limit() {
  let frames = inventory(0, 0x3c00_0000);
  for (mut layout, limit) in [(PI3, 0x3f00_0000usize), (PI4, 0x4000_0000)] {
    let base = limit - 3072 * 624;
    let (mut mode, stride) = reply(base as u32, 3072, 3072 * 624);
    mode[29] += 1;
    assert!(display::validate(&mode, &stride, &mut layout, &frames).is_err());
    assert_eq!(layout.framebuffer, 0..0);
    mode[29] -= 1;
    let fb = display::validate(&mode, &stride, &mut layout, &frames).unwrap();
    assert_eq!(fb.pixel(0, 0), Some(base));
    assert_eq!(fb.pixel(767, 623), Some(limit - 4));
    assert_eq!(layout.framebuffer.end, limit);
    layout.validate().unwrap();
  }
}

#[test]
fn framebuffer_rejects_even_one_allocatable_page_in_rounded_allocation() {
  let (mode, stride) = reply(0x3c10_fffc, 3072, 0x200008);
  for page in 0x3c10..=0x3c31 {
    let mut layout = PI4;
    let mut frames = inventory(page << 16, 65536);
    assert_eq!(display::validate(&mode, &stride, &mut layout, &frames).err(),
      Some("Framebuffer overlaps allocatable RAM"));
    assert_eq!(layout.framebuffer, 0..0);
    assert_eq!(frames.take(), Some((page as usize) << 16));
  }
}

#[test]
fn framebuffer_device_pages_and_allocator_exhaustion_on_both_boards() {
  with_tables(|tt| {
    for (mut layout, bus) in [(PI3, 0x3c10_0004), (PI4, 0xfc10_0004)] {
      let mut frames = inventory(0, 0x3c00_0000);
      let (mode, stride) = reply(bus, 4096, 4096 * 624);
      let fb = display::validate(&mode, &stride, &mut layout, &frames).unwrap();
      assert_eq!(layout.framebuffer, 0x3c10_0000..0x3c38_0000);
      tt.build(&layout, |a| frames.maps_ram(a, layout.kernel_end)).unwrap();
      for i in 0x3c00..0x3f00 {
        let expected = if (0x3c10..0x3c38).contains(&i) { (i as u64) << 16 | MMIO } else { 0 };
        assert_eq!(words(tt)[i], expected, "page {i:#x}");
      }
      for i in layout.kernel_end / 65536..0x3c00 { assert_eq!(frames.take(), Some(i * 65536)); }
      assert_eq!(frames.take(), None);
      frames.release(layout.kernel_end);
      assert_eq!(frames.take(), Some(layout.kernel_end));
      for (x, y) in [(768, 0), (0, 624), (usize::MAX, 0), (767, usize::MAX)] {
        assert_eq!(fb.pixel(x, y), None);
      }
      let start = std::time::Instant::now();
      for y in 0..624 {
        for x in 0..768 {
          assert_eq!(std::hint::black_box(&fb).pixel(x, y), Some(0x3c10_0004 + y * 4096 + x * 4));
        }
      }
      let elapsed = start.elapsed();
      eprintln!("Host 479232 padded pixel address checks: {elapsed:?}");
      assert!(elapsed.as_millis() < 250);
    }
  });
}

#[test]
fn mailbox_filters_replies_and_bounds_all_waits() {
  let mut sent = Vec::new();
  let mut reads = [(0x38, 1 << 31), (0x38, 0), (0x18, 1 << 30), (0x18, 0),
    (0, 0x1001), (0x18, 0), (0, 0x2008), (0x18, 0), (0, 0x1008)].into_iter();
  display::exchange(0x1000, |reg| {
    let (expected, value) = reads.next().unwrap();
    assert_eq!(reg, expected);
    value
  }, |word| sent.push(word)).unwrap();
  assert_eq!(sent, [0x1008]);
  assert_eq!(reads.next(), None);
  for status in [1 << 31, 1 << 30, 0] {
    let mut polls = 0;
    let mut sends = 0;
    let error = display::exchange(0x1000, |reg| {
      if reg != 0 { polls += 1; }
      status
    }, |_| sends += 1);
    let full = status == 1 << 31;
    assert_eq!(error, Err(if full { "Framebuffer mailbox full" } else { "Framebuffer mailbox reply timeout" }));
    assert_eq!(polls, 1_000_000);
    assert_eq!(sends, usize::from(!full));
  }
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
