// SPDX-License-Identifier: MIT OR Apache-2.0
//! Standalone host tests: rustc --edition=2024 --test tests/status.rs

#[path = "../src/_arch/aarch64/exception/status.rs"]
mod status;

use status::*;
use std::{fmt, mem::{align_of, offset_of, size_of}};

fn frame(esr: u64) -> ExceptionContext {
  ExceptionContext {
    gpr: std::array::from_fn(|i| i as u64),
    lr: 30,
    elr_el1: 0x80000,
    spsr_el1: SpsrEL1(0xa010_0280),
    esr_el1: EsrEL1(esr),
  }
}

#[test]
fn current_el_and_daif_ignore_neighbor_bits() {
  for el in 0..4 {
    assert_eq!(current_el(!0xc | el << 2), el);
  }
  for bits in 0..16 {
    let raw = !0x3c0 | bits << 6;
    for (i, mask) in [FIQ, IRQ, SERROR, DEBUG].into_iter().enumerate() {
      assert_eq!(masked(raw, mask), bits & (1 << i) != 0);
    }
  }
}

#[test]
fn saved_flags_are_independent() {
  for (line, bit) in [(2,31), (3,30), (4,29), (5,28), (11,20)] {
    for set in [false, true] {
      let raw = if set { 1 << bit } else { !(1 << bit) };
      let text = SpsrEL1(raw).to_string();
      assert_eq!(text.lines().nth(line).unwrap().split_once(": ").unwrap().1,
                 if set { "Set" } else { "Not set" });
    }
  }
}

#[test]
fn assembly_frame_offsets_and_storage_budget() {
  // The vector pre-indexed STP reserves exactly 17 pairs.
  assert_eq!(size_of::<ExceptionContext>(), 17 * 16);
  assert_eq!(align_of::<ExceptionContext>(), 8);
  assert_eq!(offset_of!(ExceptionContext, gpr), 0);
  assert_eq!(offset_of!(ExceptionContext, lr), 240);
  assert_eq!(offset_of!(ExceptionContext, elr_el1), 248);
  assert_eq!(offset_of!(ExceptionContext, spsr_el1), 256);
  assert_eq!(offset_of!(ExceptionContext, esr_el1), 264);
}

#[test]
fn only_seven_classes_read_and_print_far() {
  for ec in 0..64 {
    let expected = [32, 33, 34, 36, 37, 52, 53].contains(&ec);
    let mut output = String::new();
    let mut read = false;
    frame(ec << 26 | 0x03ff_ffff).write_to(&mut output, || {
      read = true;
      8 << 30
    }).unwrap();
    assert_eq!(read, expected, "EC {ec}");
    assert_eq!(output.contains("\nFAR_EL1 0x0000000200000000\n"), expected);
    assert_eq!(output.contains("Data Abort; current EL"), ec == 37);
  }
}

#[test]
fn stress_noisy_syndromes() {
  let mut state = 1u64;
  for i in 0..262144 {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    let ec = i % 64;
    let raw = (state & !0xfc00_0000) | ec << 26;
    let esr = EsrEL1(raw);
    assert_eq!(esr.exception_class(), ec);
    assert_eq!(esr.current_data_abort(), ec == 37);
    assert_eq!(esr.iss(), state % (1 << 25));
    assert_eq!(esr.fault_address_valid(), [32,33,34,36,37,52,53].contains(&ec));
  }
}

#[test]
fn diagnostic_text_and_register_pairing() {
  assert_eq!(EsrEL1(u64::MAX).to_string(),
    "ESR_EL1: 0xffffffffffffffff\nException Class (EC): 0x3f - N/A\n Instruction Specific Syndrome (ISS): 0x1ffffff");
  let mut output = String::new();
  frame(0x9600_000f).write_to(&mut output, || 9 << 30).unwrap();
  let mut expected = String::from("ESR_EL1: 0x9600000f
Exception Class (EC): 0x25 - Data Abort; current EL
 Instruction Specific Syndrome (ISS): 0xf
ELR_EL1: 0x0000000000080000
FAR_EL1 0x0000000240000000
SPSR_EL1: 0xa0100280
Flags:
Negative (N): Set
Zero     (Z): Not set
Carry    (C): Set
Overflow (V): Not set
Exception Handling State:
Debug  (D): Masked
SError (A): Unmasked
IRQ    (I): Masked
FIQ    (F): Unmasked
Illegal Execution State (IL): Set

General Purpose Registers:
");
  for i in 0..30 {
    expected.push_str(&format!("x{i:<2}: 0x{i:016x}"));
    expected.push_str(if i % 2 == 0 { "   " } else { "\n" });
  }
  expected.push_str("lr: 0x000000000000001e");
  assert_eq!(output, expected);
}

#[test]
fn diagnostic_failure_stops_before_far() {
  struct Failed;
  impl fmt::Write for Failed {
    fn write_str(&mut self, _: &str) -> fmt::Result { Err(fmt::Error) }
  }
  assert_eq!(frame(0x9600_000f).write_to(&mut Failed, || panic!("late FAR read")), Err(fmt::Error));
}

#[test]
fn worst_case_diagnostic_fits_1280_byte_budget() {
  // Bound bytes sent to the console, not host-dependent elapsed time.
  let mut context = frame(0xffff_ffff_97ff_ffff);
  context.spsr_el1 = SpsrEL1(1 << 63); // Full width, all long Not set/Unmasked strings.
  let mut buffer = [0u8; 1280];
  let sink = std::io::Cursor::new(&mut buffer[..]);
  struct Sink<'a>(std::io::Cursor<&'a mut [u8]>);
  impl fmt::Write for Sink<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
      std::io::Write::write_all(&mut self.0, s.as_bytes()).map_err(|_| fmt::Error)
    }
  }
  let mut writer = Sink(sink);
  context.write_to(&mut writer, || u64::MAX).unwrap();
  println!("Worst-case diagnostic: {} / 1280 bytes", writer.0.position());
}

#[test]
fn unit_vector_offsets_follow_arm_origins() {
  for offset in (0..0x800).step_by(128) {
    let expected = match offset {
      0x000 | 0x080 | 0x180 => Route::UnsupportedStack,
      0x200 => Route::Synchronous,
      0x280 => Route::Irq,
      _ => Route::Fatal,
    };
    assert_eq!(route(offset / 128), expected, "VBAR + {offset:#x}");
  }
}

#[test]
fn diagnostics_invalid_slot_never_aliases_a_resumable_origin() {
  for high in 4..usize::BITS {
    for slot in 0..16 {
      assert_eq!(route((1usize << high) | slot), Route::Fatal);
    }
  }
  assert_eq!(route(usize::MAX), Route::Fatal);
}
