// SPDX-License-Identifier: MIT OR Apache-2.0

//! SD Host Controller standard register layout, 32-bit accesses, one-bit bus.
//! QEMU raspi3b/raspi4b routing. No DMA, external interrupt or firmware calls.

use super::*;

const STATE: usize = 0x24;
const CLOCK: usize = 0x2c;
const STATUS: usize = 0x30;
const PRESENT: u32 = 1 << 16;
const RESET: u32 = 1 << 24;
const FIFO: usize = 0x20;
const RESPONSE: usize = 0x10;
const COMMAND_DONE: u32 = 1;
const DATA_DONE: u32 = 2;
const READ_READY: u32 = 32;
const WRITE_READY: u32 = 16;

pub(super) trait Registers {
  fn read(&mut self, offset: usize) -> u32;
  fn write(&mut self, offset: usize, value: u32);
  fn millis(&self) -> u64;
}

#[cfg(not(test))]
pub(super) struct Host;

#[cfg(not(test))]
impl Registers for Host {
  fn read(&mut self, offset: usize) -> u32 {
    // SAFETY: aligned SDHCI registers in the BSP device mapping, owned by this task.
    unsafe { ((crate::bsp::memory::SDHCI + offset) as *const u32).read_volatile() }
  }
  fn write(&mut self, offset: usize, value: u32) {
    // SAFETY: same exclusive device mapping as read.
    unsafe { ((crate::bsp::memory::SDHCI + offset) as *mut u32).write_volatile(value); }
  }
  fn millis(&self) -> u64 {
    let clock = crate::time::time_manager();
    clock.now() / u64::from(clock.frequency().get()).div_ceil(1000)
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase { Off, Reset, Clock, Power, Issue(u32), Reply(u32), Select, Idle, Data, Finish }
use Phase::*;

pub(super) struct Sd<R> {
  regs: R,
  phase: Phase,
  since: u64,
  rca: u32,
  high: bool,
  sectors: u64,
}

// CSD v1 reports native blocks, CSD v2 counts 512 KiB units.
fn capacity(csd: u128, high: bool) -> Result<u64, Error> {
  match (csd >> 126, high) {
    (0, false) => {
      let size = ((csd >> 62) & 0xfff) as u64 + 1;
      let mult = (csd >> 47) & 7;
      let bits = (csd >> 80) & 15;
      if !(9..=11).contains(&bits) { return Err(Error::Unsupported); }
      Ok(size << (mult + 2 + bits - 9))
    }
    (1, true) => Ok((((csd >> 48) & 0x3f_ffff) as u64 + 1) << 10),
    _ => Err(Error::Unsupported),
  }
}

fn address(lba: u64, high: bool) -> Result<u32, Error> {
  let arg = if high { lba } else { lba.checked_mul(512).ok_or(Error::Overflow)? };
  arg.try_into().map_err(|_| Error::Overflow)
}

impl<R: Registers> Sd<R> {
  pub(super) fn new(regs: R) -> Self {
    Self { regs, phase: Off, since: 0, rca: 0, high: false, sectors: 0 }
  }

  fn event(&mut self, bit: u32) -> Result<bool, Error> {
    let status = self.regs.read(STATUS);
    if status & 0xffff_8000 != 0 { return Err(Error::Host(status)); }
    if status & bit == 0 { return Ok(false); }
    self.regs.write(STATUS, bit);
    Ok(true)
  }

  fn issue(&mut self, cmd: u32, lba: u64) -> Result<(), Error> {
    if self.regs.read(STATE) & 3 != 0 { return Ok(()); }
    let arg = match cmd {
      8 => 0x1aa,
      41 => 0x40ff_8000,
      7 | 9 => self.rca,
      16 => 512,
      17 | 24 => address(lba, self.high)?,
      _ => 0,
    };
    // Response length/busy, CRC, index and data-present bits in CMDTM.
    let flags = match cmd {
      0 => 0,
      2 | 9 => 0x09,
      41 => 0x02,
      7 => 0x1b,
      17 | 24 => 0x3a,
      _ => 0x1a,
    };
    self.regs.write(STATUS, 0xffff_ffff);
    if matches!(cmd, 17 | 24) { self.regs.write(4, (1 << 16) | 512); }
    self.regs.write(8, arg);
    self.regs.write(12, cmd << 24 | flags << 16 | if cmd == 17 { 16 } else { 0 });
    self.phase = Reply(cmd);
    Ok(())
  }

  fn reply(&mut self, cmd: u32) -> Result<(), Error> {
    if !self.event(COMMAND_DONE)? { return Ok(()); }
    let word = self.regs.read(RESPONSE);
    if matches!(cmd, 7 | 16 | 17 | 24 | 55) && word & 0xfdff_e008 != 0 {
      return Err(Error::Card(word));
    }
    self.phase = match cmd {
      0 => Issue(8),
      8 if word & 0xfff == 0x1aa => Issue(55),
      8 => return Err(Error::Unsupported),
      55 => Issue(41),
      41 if word >> 31 == 0 => Issue(55),
      41 => { self.high = word & (1 << 30) != 0; Issue(2) }
      2 => Issue(3),
      3 => {
        self.rca = word & 0xffff_0000;
        if self.rca == 0 || word & 0xe000 != 0 { return Err(Error::Card(word)); }
        Issue(9)
      }
      9 => {
        // SDHCI strips the low CRC/end byte from the R2 response.
        let mut csd = u128::from(word) << 8;
        for n in 1..4 { csd |= u128::from(self.regs.read(RESPONSE + n * 4)) << (8 + n * 32); }
        self.sectors = capacity(csd, self.high)?;
        Issue(7)
      }
      7 => Select,
      16 => Idle,
      17 | 24 => Data,
      _ => unreachable!(),
    };
    Ok(())
  }

  fn init(&mut self) -> Result<(), Error> {
    match self.phase {
      Off => {
        self.since = self.regs.millis();
        self.regs.write(CLOCK, RESET);
        self.phase = Reset;
      }
      Reset if self.regs.read(CLOCK) & RESET == 0 => {
        self.regs.write(0x28, 0xf00); // 3.3 V bus power
        self.regs.write(CLOCK, 0xe8001); // timeout exponent 14, base / 256, internal clock
        self.phase = Clock;
      }
      Clock if self.regs.read(CLOCK) & 2 != 0 => {
        self.regs.write(CLOCK, 0xe8005);
        self.regs.write(0x34, 0x03ff_0033); // latch events, leave signal IRQs disabled
        self.since = self.regs.millis();
        self.phase = Power;
      }
      Power if self.regs.millis().wrapping_sub(self.since) >= 2 => self.phase = Issue(0),
      Issue(cmd) => self.issue(cmd, 0)?,
      Reply(cmd) => self.reply(cmd)?,
      Select => {
        if !self.event(DATA_DONE)? { return Ok(()); }
        self.phase = if self.high { Idle } else { Issue(16) };
      }
      _ => {}
    }
    Ok(())
  }

  fn io(&mut self, op: Op, lba: u64, data: &mut Sector) -> Result<(), Error> {
    match self.phase {
      Idle => {
        self.since = self.regs.millis();
        self.phase = Issue(if op == Op::Read { 17 } else { 24 });
      }
      Issue(cmd) => self.issue(cmd, lba)?,
      Reply(cmd) => self.reply(cmd)?,
      Data => {
        if !self.event(if op == Op::Read { READ_READY } else { WRITE_READY })? { return Ok(()); }
        for bytes in data.as_chunks_mut::<4>().0 {
          match op {
            Op::Read => *bytes = self.regs.read(FIFO).to_le_bytes(),
            Op::Write => self.regs.write(FIFO, u32::from_le_bytes(*bytes)),
          }
        }
        self.phase = Finish;
      }
      Finish => { if self.event(DATA_DONE)? { self.phase = Idle; } }
      _ => unreachable!(),
    }
    Ok(())
  }
}

impl<R: Registers> Device for Sd<R> {
  fn capacity(&mut self) -> Poll<Result<u64, Error>> {
    let error = if self.regs.read(STATE) & PRESENT == 0 {
      Error::NoMedia
    } else if !matches!(self.phase, Off | Idle) && self.regs.millis().wrapping_sub(self.since) >= 2000 {
      Error::Timeout
    } else if self.phase == Idle || matches!(self.phase, Issue(17 | 24) | Reply(17 | 24) | Data | Finish) {
      return Ready(Ok(self.sectors));
    } else {
      match self.init() {
        Ok(()) => return Pending,
        Err(e) => e,
      }
    };
    self.phase = Off;
    Ready(Err(error))
  }

  fn transfer(&mut self, op: Op, lba: u64, data: &mut Sector) -> Poll<Result<(), Error>> {
    if let Err(e) = self.io(op, lba, data) {
      self.phase = Off;
      return Ready(Err(e));
    }
    if self.phase == Idle { Ready(Ok(())) } else { Pending }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn csd_versions_and_command_argument_limits() {
    let v1 = (9 << 80) | (1023 << 62) | (4 << 47);
    let v2 = (1 << 126) | (0x3f_ffff << 48);
    assert_eq!(capacity(v1, false), Ok(65536));
    assert_eq!(capacity(v2, true), Ok(1 << 32));
    for (csd, high) in [(0, false), (v2, false), (v1, true), (2 << 126, true)] {
      assert_eq!(capacity(csd, high), Err(Error::Unsupported));
    }
    assert_eq!(address(1, false), Ok(512));
    assert_eq!(address(1 << 23, false), Err(Error::Overflow));
    assert_eq!(address(u64::MAX, false), Err(Error::Overflow));
    assert_eq!(address(0xffff_ffff, true), Ok(u32::MAX));
    assert_eq!(address(1 << 32, true), Err(Error::Overflow));
  }

  struct Mock { words: [u32; 16], now: u64, fifo: usize }
  impl Registers for Mock {
    fn millis(&self) -> u64 { self.now }
    fn read(&mut self, offset: usize) -> u32 {
      if offset == FIFO { self.fifo += 1; }
      self.words[offset / 4]
    }
    fn write(&mut self, offset: usize, value: u32) {
      if offset == STATUS { self.words[offset / 4] &= !value; }
      else { self.words[offset / 4] = value; }
    }
  }

  fn host() -> Sd<Mock> {
    let mut sd = Sd::new(Mock { words: [0; 16], now: 0, fifo: 0 });
    sd.regs.write(STATE, PRESENT);
    sd
  }

  #[test]
  fn timeout_removal_and_reprobe_restart_from_reset() {
    let mut sd = host();
    assert_eq!(sd.capacity(), Pending);
    sd.regs.now = 1999;
    assert_eq!(sd.capacity(), Pending);
    sd.regs.now += 1;
    assert_eq!(sd.capacity(), Ready(Err(Error::Timeout)));
    sd.regs.write(STATE, 0);
    assert_eq!(sd.capacity(), Ready(Err(Error::NoMedia)));
    sd.regs.write(STATE, PRESENT);
    assert_eq!(sd.capacity(), Pending);
    assert_eq!(sd.phase, Reset);
    assert_eq!(sd.regs.read(CLOCK), RESET);
  }

  #[test]
  fn host_and_card_errors_preserve_diagnostics_and_abort_before_fifo() {
    for (status, word, expected) in [(0x18001, 0, Error::Host(0x18001)),
      (1, 1 << 22, Error::Card(1 << 22))] {
      let mut sd = host();
      sd.phase = Reply(17);
      sd.regs.words[STATUS / 4] = status;
      sd.regs.write(RESPONSE, word);
      assert_eq!(sd.transfer(Op::Read, 0, &mut [0; 512]), Ready(Err(expected)));
      assert_eq!(sd.regs.fifo, 0);
      assert_eq!(sd.phase, Off);
    }
  }

  #[test]
  fn one_pio_burst_per_turn_and_separate_transfer_confirmation() {
    let mut sd = host();
    sd.phase = Reply(17);
    sd.regs.words[STATUS / 4] = COMMAND_DONE | READ_READY | DATA_DONE;
    sd.regs.write(FIFO, 0x04030201);
    let mut bytes = [0; 512];
    assert_eq!(sd.transfer(Op::Read, 0, &mut bytes), Pending);
    assert_eq!(sd.regs.fifo, 0);
    assert_eq!(sd.transfer(Op::Read, 0, &mut bytes), Pending);
    assert_eq!(sd.regs.fifo, 128);
    let (words, tail) = bytes.as_chunks::<4>();
    assert!(tail.is_empty() && words.iter().all(|b| *b == [1, 2, 3, 4]));
    assert_eq!(sd.transfer(Op::Read, 0, &mut bytes), Ready(Ok(())));
    assert_eq!(sd.regs.read(STATUS), 0);
  }
}
