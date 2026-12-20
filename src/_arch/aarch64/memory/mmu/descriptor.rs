// SPDX-License-Identifier: MIT OR Apache-2.0

//! Arm DDI 0487, VMSAv8-64 stage 1 descriptor formats and memory attributes.
//! HOS uses 64 KiB granules and the non-LPA address field [47:16]. This checks
//! representability in that format, not the board's installed physical memory.

const TABLE_OR_PAGE: u64 = 0b11;
const AF: u64 = 1 << 10;
const EL1_READ_ONLY: u64 = 0b10 << 6;
const OUTER_SHAREABLE: u64 = 0b10 << 8;
const INNER_SHAREABLE: u64 = 0b11 << 8;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;

pub(super) enum Memory {
  Normal(u64),
  Device(u64),
}

fn checked_address(address: u64) -> Result<u64, &'static str> {
  if address & 0xffff != 0 { return Err("Descriptor address is not 64 KiB aligned"); }
  if address >= 1 << 48 { return Err("Descriptor address exceeds 48 bits"); }
  Ok(address)
}

pub(super) fn table(next: u64) -> Result<u64, &'static str> {
  Ok(checked_address(next)? | TABLE_OR_PAGE)
}

pub(super) fn page(output: u64, memory: Memory, read_only: bool, execute_never: bool) -> Result<u64, &'static str> {
  let address = checked_address(output)?;
  let (index, shareability) = match memory {
    Memory::Normal(index) => (index, INNER_SHAREABLE),
    Memory::Device(index) => (index, OUTER_SHAREABLE),
  };
  if index > 7 { return Err("Descriptor MAIR index exceeds 3 bits"); }

  // AP[1] stays clear (EL1 only). No userspace yet, so always prohibit EL0 execution.
  let mut word = address | TABLE_OR_PAGE | (index << 2) | shareability | AF | UXN;
  if read_only { word |= EL1_READ_ONLY; }
  if execute_never { word |= PXN; }
  Ok(word)
}
