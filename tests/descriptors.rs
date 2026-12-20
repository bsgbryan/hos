// SPDX-License-Identifier: MIT OR Apache-2.0

//! rustc --edition=2024 -D warnings --test tests/descriptors.rs -o target/descriptors
//! Host fixtures replace the board, frame discovery and system registers, not the table walk.

#[path = "../src/_arch/aarch64/memory/mmu/descriptor.rs"]
mod descriptor;
#[path = "../src/_arch/aarch64/memory/mmu/translation_table.rs"]
mod translation_table;

use descriptor::{Memory, page, table};
use translation_table::KernelTranslationTable;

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
  pub type Frames = fn(usize) -> Result<Option<(usize, mmu::AttributeFields)>, &'static str>;
  pub mod mmu {
    pub mod arch_mmu {
      pub mod mair {
        pub const NORMAL: u64 = 1;
        pub const DEVICE: u64 = 0;
      }
      pub struct Granule512MiB;
      impl Granule512MiB { pub const SHIFT: usize = 29; }
      pub struct Granule64KiB;
      impl Granule64KiB { pub const SHIFT: usize = 16; }
    }
    pub enum MemAttributes { CacheableDRAM, Device }
    pub enum AccessPermissions { ReadOnly, ReadWrite }
    pub struct AttributeFields {
      pub mem_attributes: MemAttributes,
      pub acc_perms: AccessPermissions,
      pub execute_never: bool,
    }
  }
}

mod bsp {
  pub mod memory {
    pub mod mmu {
      use crate::memory::{Frames, mmu::AttributeFields};
      pub struct KernelAddrSpace;
      impl KernelAddrSpace { pub const SIZE: usize = 1 << 32; }
      pub struct Layout;
      pub fn virt_mem_layout() -> &'static Layout { &Layout }
      impl Layout {
        pub fn virt_addr_properties(&self, va: usize, frames: &Frames) -> Result<Option<(usize, AttributeFields)>, &'static str> {
          frames(va)
        }
      }
    }
  }
}

use memory::mmu::{AccessPermissions::*, AttributeFields, MemAttributes::*};

fn mapping<const START: usize, const END: usize>(va: usize) -> Result<Option<(usize, AttributeFields)>, &'static str> {
  let (mem_attributes, acc_perms, execute_never) = match va {
    0x80000 => (CacheableDRAM, ReadOnly, false),
    0x90000 => return Ok(None), // Synthetic guard page.
    _ if (START..=END).contains(&va) => (Device, ReadWrite, true),
    _ if va < 0x3000_0000 => (CacheableDRAM, ReadWrite, true),
    _ => return Ok(None),
  };
  Ok(Some((va, AttributeFields { mem_attributes, acc_perms, execute_never })))
}

const PI3: memory::Frames = mapping::<0x3f00_0000, 0x4000_ffff>;
const PI4: memory::Frames = mapping::<0xfe00_0000, 0xff84_ffff>;
const PAGES: usize = 65536;

fn words(tt: &KernelTranslationTable) -> &[u64] {
  // SAFETY: repr(C) contiguous arrays of single-u64 descriptors, excluding tail padding.
  unsafe { std::slice::from_raw_parts(std::ptr::from_ref(tt).cast(), PAGES + 8) }
}

#[test]
fn population_both_windows_errors_and_recovery() {
  // Allow room for debug-build temporaries of the 576 KiB aligned table.
  std::thread::Builder::new().stack_size(16 << 20).spawn(|| {
    let mut tt = KernelTranslationTable::new();
    assert!(words(&tt).iter().all(|&word| word == 0));
    let base = std::ptr::from_ref(&tt) as u64;
    assert_eq!(tt.phys_base_address(), base + 8 * 65536);
    let bad: memory::Frames = |va| mapping::<0, 0>(va + 1);
    let failed: memory::Frames = |_| Err("layout failed");
    // SAFETY: this thread exclusively owns the table and no MMU consumes it.
    let populate = |tt: &mut KernelTranslationTable, frames| unsafe { tt.populate_tt_entries(&frames) };
    assert_eq!(populate(&mut tt, bad), Err("Descriptor address is not 64 KiB aligned"));
    assert_eq!(populate(&mut tt, failed), Err("layout failed"));
    for (frames, devices) in [(PI3, 0x3f00..=0x4000), (PI4, 0xfe00..=0xff84)] {
      populate(&mut tt, frames).unwrap();
      let (pages, tables) = words(&tt).split_at(PAGES);
      for (i, &word) in tables.iter().enumerate() {
        assert_eq!(word, base + i as u64 * 65536 + 3);
      }
      for (i, &word) in pages.iter().enumerate() {
        let address = i as u64 * 65536;
        let expected = match i {
          8 => address | CODE,
          9 => 0,
          0..0x3000 => address | RAM,
          _ if devices.contains(&i) => address | MMIO,
          _ => 0,
        };
        assert_eq!(word, expected, "page {i:#x}");
      }
    }
  }).unwrap().join().unwrap();
}

#[test]
fn performance_budgets() {
  use std::{hint::black_box, time::Instant};
  // Eight L3 pages plus one aligned L2 allocation; no growth over the existing layout.
  assert_eq!(size_of::<KernelTranslationTable>(), 9 * 65536);
  assert_eq!(align_of::<KernelTranslationTable>(), 65536);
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
