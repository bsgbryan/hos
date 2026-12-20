// SPDX-License-Identifier: MIT OR Apache-2.0

//! Boot-only Raspberry Pi property mailbox and fixed, single-buffer scanout.
//! Protocol: Raspberry Pi firmware wiki, Mailbox property interface (channel 8).

use crate::memory::{FRAME_SIZE, Frames, mmu::BootLayout};

const WIDTH: usize = 768;
const HEIGHT: usize = 624;
const RGB: u32 = 1;
const RESPONSE: u32 = 1 << 31;
const CHANNEL: u32 = 8;
const POLLS: usize = 1_000_000;

// Set physical/virtual dimensions, depth, pixel order, offset and allocate.
// The allocation request takes one word, but the reply needs two.
pub(crate) const MODE: [u32; 31] = [
  124, 0,
  0x48003, 8, 8, WIDTH as u32, HEIGHT as u32,
  0x48004, 8, 8, WIDTH as u32, HEIGHT as u32,
  0x48005, 4, 4, 32,
  0x48006, 4, 4, RGB,
  0x48009, 8, 8, 0, 0,
  0x40001, 8, 4, FRAME_SIZE as u32, 0,
  0,
];
// Query after the mode change has taken effect, not against the old mode.
pub(crate) const PITCH: [u32; 7] = [28, 0, 0x40008, 4, 0, 0, 0];

pub(crate) struct Framebuffer {
  base: usize,
  pitch: usize,
}

impl Framebuffer {
  pub(crate) fn pixel(&self, x: usize, y: usize) -> Option<usize> {
    if x >= WIDTH || y >= HEIGHT { return None; }
    // Validation bounds every row, including the final row's padding.
    Some(self.base + y * self.pitch + x * 4)
  }
}

fn check_tags(request: &[u32], reply: &[u32]) -> Result<(), &'static str> {
  if reply[0] != request[0] || reply[1] != RESPONSE || reply.last() != Some(&0) {
    return Err("Invalid framebuffer property response");
  }
  let mut i = 2;
  while request[i] != 0 {
    let size = request[i + 1];
    if reply[i] != request[i] || reply[i + 1] != size || reply[i + 2] != (RESPONSE | size) {
      return Err("Missing or malformed framebuffer property tag");
    }
    i += 3 + size as usize / 4;
  }
  Ok(())
}

pub(crate) fn validate(mode: &[u32; 31], stride: &[u32; 7], layout: &mut BootLayout, frames: &Frames)
  -> Result<Framebuffer, &'static str> {
  check_tags(&MODE, mode)?;
  check_tags(&PITCH, stride)?;
  for i in [5, 6, 10, 11, 15, 19, 23, 24] {
    if mode[i] != MODE[i] { return Err("Expected 768x624 RGB32 at offset zero"); }
  }
  let pitch = stride[5] as usize;
  let size = mode[29] as usize;
  if pitch < WIDTH * 4 || !pitch.is_multiple_of(4) || pitch > size / HEIGHT {
    return Err("Invalid framebuffer pitch or allocation size");
  }
  // Both QEMU machines reserve the top 64 MiB of the low GiB for VideoCore.
  // Accept physical and direct bus addresses only; never mask peripheral aliases.
  let bus = mode[28] as usize;
  let base = match bus >> 30 {
    0 | 3 => bus & 0x3fff_ffff,
    _ => return Err("Unsupported framebuffer bus alias"),
  };
  let end = base + size; // 30-bit base + 32-bit size on AArch64.
  if base < 0x3c00_0000 || !base.is_multiple_of(4) || end > 0x4000_0000 {
    return Err("Framebuffer outside VideoCore memory or misaligned");
  }
  let pages = (base & !(FRAME_SIZE - 1))..end.next_multiple_of(FRAME_SIZE);
  if pages.start < layout.kernel_end || pages.end > layout.devices.start {
    return Err("Framebuffer overlaps kernel or peripherals");
  }
  if pages.clone().step_by(FRAME_SIZE).any(|pa| frames.maps_ram(pa, layout.kernel_end)) {
    return Err("Framebuffer overlaps allocatable RAM");
  }
  layout.framebuffer = pages;
  Ok(Framebuffer { base, pitch })
}

// One shared budget covers a full transmit FIFO, empty receive FIFO and
// arbitrarily many replies for other channels or other property buffers.
pub(crate) fn exchange(address: u32, mut read: impl FnMut(usize) -> u32, mut send: impl FnMut(u32))
  -> Result<(), &'static str> {
  let token = address | CHANNEL;
  let mut sent = false;
  for _ in 0..POLLS {
    if !sent {
      if read(0x38) & (1 << 31) == 0 {
        send(token);
        sent = true;
      }
    } else if read(0x18) & (1 << 30) == 0 && read(0) == token {
      return Ok(());
    }
  }
  Err(if sent { "Framebuffer mailbox reply timeout" } else { "Framebuffer mailbox full" })
}

#[cfg(not(test))]
mod hardware {
  use super::*;
  use crate::{bsp::memory::MAILBOX, common::BootMapping, cpu::complete_accesses, memory::mmu};
  use core::sync::atomic::{AtomicU64, Ordering};

  // Never reuse the storage after timeout: firmware may still own the buffer.
  #[repr(align(64))]
  struct Message([u32; MODE.len()]);
  static mut MESSAGE: Message = Message([0; MODE.len()]);

  unsafe fn property<const N: usize>(request: [u32; N]) -> Result<[u32; N], &'static str> {
    let ptr = unsafe { (&raw mut MESSAGE.0).cast::<[u32; N]>() };
    if N > MODE.len() || ptr.addr() >= 0x3c00_0000 { return Err("Invalid mailbox buffer"); }

    // SAFETY: aligned low physical BSS, caches off. No CPU access while
    // firmware owns the message. Both boards use mailbox 1 TX, mailbox 0 RX.
    unsafe {
      ptr.write_volatile(request);
      complete_accesses();
      exchange(ptr.addr() as u32, |offset| ((MAILBOX + offset) as *const u32).read_volatile(),
        |word| ((MAILBOX + 0x20) as *mut u32).write_volatile(word))?;
      complete_accesses();
      Ok(ptr.read_volatile())
    }
  }

  /// # Safety
  /// Once on core zero with translation and caches off, before issuing frames.
  pub(crate) unsafe fn negotiate(layout: &mut BootLayout, frames: &Frames) -> Result<Framebuffer, &'static str> {
    let mode = unsafe { property(MODE)? };
    let stride = unsafe { property(PITCH)? };
    validate(&mode, &stride, layout, frames)
  }

  // Publish address and byte stride together only after the live AT checks.
  static ACTIVE: AtomicU64 = AtomicU64::new(0);

  pub(crate) fn activate(fb: Framebuffer) -> Result<(), &'static str> {
    let last = fb.pixel(WIDTH - 1, HEIGHT - 1).unwrap();
    let first_page = fb.base & !(FRAME_SIZE - 1);
    for pa in (first_page..=last).step_by(FRAME_SIZE) {
      mmu::verify_translation(pa, BootMapping::Device)?;
    }
    ACTIVE.store((fb.pitch as u64) << 32 | fb.base as u64, Ordering::Release);
    crate::info!("Framebuffer: 768x624 RGB32 at {:#x}, pitch {} bytes", fb.base, fb.pitch);
    Ok(())
  }

  /// Core zero only. Ignore inactive, worker and out-of-bounds writes.
  /// Little-endian RGB32: red in bits 0..7, green 8..15, blue 16..23.
  #[inline]
  pub(crate) fn write(x: usize, y: usize, color: u32) {
    let active = ACTIVE.load(Ordering::Acquire);
    if active == 0 || crate::smp::current_core() != 0 { return; }
    let fb = Framebuffer { base: active as u32 as usize, pitch: (active >> 32) as usize };
    if let Some(address) = fb.pixel(x, y) {
      // SAFETY: validated aligned pixel in permanently mapped Device memory;
      // never leased as a Rust allocation, with a single CPU writer.
      unsafe { (address as *mut u32).write_volatile(color) };
    }
  }
}

#[cfg(not(test))]
pub(crate) use hardware::{activate, negotiate, write};
