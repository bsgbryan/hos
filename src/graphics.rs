// SPDX-License-Identifier: MIT OR Apache-2.0

//! Foreground presentation of the simulation. Art IDs refer to Kenney's
//! Micro Roguelike 1.4 packed color sheet (CC0, www.kenney.nl).

#[path = "raster.rs"]
mod raster;
use raster::Canvas;
use crate::sim::{self, State, UNIT};

const SCALE: usize = 3;
const GROUND: u32 = 0x232322;
const PANEL: u32 = 0x2c211e;
const GOLD: u32 = 0x78e4ff;
const GREEN: u32 = 0x87de5d;

#[derive(Clone, Copy, PartialEq, Eq)]
struct View { x: i32, y: i32, playing: bool }

fn floor(c: &mut Canvas, col: i32, row: i32) {
  let (x, y) = (col * 8, row * 8);
  c.rect(x, y, 8, 8, GROUND);
  let n = (row * 32 + col) as u32;
  let mixed = n.wrapping_mul(0x9e37_79b9);
  let seed = (mixed ^ (mixed >> 16)) % 97;
  let id = if sim::wall(col, row) {
    if seed < 32 { 66 } else { 1 }
  } else {
    match seed {
      0..=10 => 68, // gravel
      11..=16 => 69, // shoots
      _ => return,
    }
  };
  c.sprite(x, y, id);
}

// Five rows of three bits. Only the control legend needs lettering.
fn legend(c: &mut Canvas) {
  c.rect(0, 192, 256, 16, PANEL);
  c.line(0, 192, 255, 192, 0x706e3d);
  for (i, ch) in b"G PLAY   P PAUSE   R RESET   WASD".iter().enumerate() {
    let bits = match ch {
      b'A' => 0b010_101_111_101_101,
      b'D' => 0b110_101_101_101_110,
      b'E' => 0b111_100_110_100_111,
      b'G' => 0b111_100_101_101_111,
      b'L' => 0b100_100_100_100_111,
      b'P' => 0b110_101_110_100_100,
      b'R' => 0b110_101_110_101_101,
      b'S' => 0b111_100_111_001_111,
      b'T' => 0b111_010_010_010_010,
      b'U' => 0b101_101_101_101_111,
      b'W' => 0b101_101_101_111_101,
      b'Y' => 0b101_101_010_010_010,
      _ => continue,
    };
    let ink = if matches!(i, 0 | 9 | 19 | 29..) { GOLD } else { 0xd1c2c2 };
    for n in 0..15 {
      if bits & (1 << (14 - n)) != 0 {
        c.rect(19 + i as i32 * 7 + n % 3 * 2, 196 + n / 3 * 2, 2, 2, ink);
      }
    }
  }
}

fn indicator(c: &mut Canvas, playing: bool) {
  c.rect(4, 197, 8, 8, PANEL);
  if playing {
    for i in 0..4 { c.line(5, 200 - i, 11 - i * 2, 200 - i, GREEN); }
    for i in 1..4 { c.line(5, 200 + i, 11 - i * 2, 200 + i, GREEN); }
  } else {
    for x in [5, 9] { c.rect(x, 197, 2, 7, GOLD); }
  }
}

fn present(c: &Canvas, x: i32, y: i32, width: usize, height: usize,
           put: &mut impl FnMut(usize, usize, u32)) {
  for row in y as usize..y as usize + height {
    for col in x as usize..x as usize + width {
      let color = c.get(col, row);
      for dy in 0..SCALE {
        for dx in 0..SCALE { put(col * SCALE + dx, row * SCALE + dy, color); }
      }
    }
  }
}

pub(crate) struct Renderer {
  canvas: Canvas,
  latest: Option<View>,
  drawn: Option<View>,
  next_row: i32,
}

impl Renderer {
  pub(crate) const fn new() -> Self {
    Self { canvas: Canvas::new(), latest: None, drawn: None, next_row: 0 }
  }

  pub(crate) fn submit(&mut self, state: State, playing: bool) -> bool {
    let view = View { x: state.x / (UNIT / 8), y: state.y / (UNIT / 8), playing };
    if self.latest == Some(view) { return false; }
    self.latest = Some(view);
    true
  }

  // First compose one tile row per turn, then transfer one logical scanline
  // per turn. Keep that snapshot fixed until the final scanline is visible.
  pub(crate) fn step(&mut self, mut put: impl FnMut(usize, usize, u32)) -> bool {
    let Some(view) = self.latest else { return false };
    if self.drawn.is_none() {
      if self.next_row < 24 {
        for col in 0..32 { floor(&mut self.canvas, col, self.next_row); }
        self.next_row += 1;
        return true;
      }
      legend(&mut self.canvas);
      indicator(&mut self.canvas, view.playing);
      self.canvas.sprite(view.x, view.y, 5);
      self.drawn = Some(view);
      self.next_row = 0;
      return true;
    }
    if self.next_row < 208 {
      present(&self.canvas, 0, self.next_row, 256, 1, &mut put);
      self.next_row += 1;
      return self.next_row < 208 || self.drawn != self.latest;
    }
    let old = self.drawn.unwrap();
    if (old.x, old.y) != (view.x, view.y) {
      // A sub-tile position can cover four background tiles. Recompose
      // before transferring either rectangle so their overlap is correct.
      for row in old.y / 8..=(old.y + 7) / 8 {
        for col in old.x / 8..=(old.x + 7) / 8 { floor(&mut self.canvas, col, row); }
      }
      self.canvas.sprite(view.x, view.y, 5);
      for v in [old, view] { present(&self.canvas, v.x, v.y, 8, 8, &mut put); }
    }
    if old.playing != view.playing {
      indicator(&mut self.canvas, view.playing);
      present(&self.canvas, 4, 197, 8, 8, &mut put);
    }
    self.drawn = Some(view);
    false
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  const START: State = State { x: 512, y: 512, ticks: 0 };

  #[test]
  fn scene_uses_simulation_geometry() {
    let mut c = Canvas::new();
    for y in 0..24 {
      for x in 0..32 {
        floor(&mut c, x, y);
        let solid = (x == 6 && (1..8).contains(&y)) || (y == 12 && (10..18).contains(&x));
        assert_eq!(c.get(x as usize * 8, y as usize * 8) == 0xd1c2c2, solid);
      }
    }
  }

  #[test]
  fn bounded_scanout_holds_snapshot_and_coalesces_during_transfer() {
    assert!(size_of::<Renderer>() <= 208 * 1024 + 64);
    let mut r = Renderer::new();
    assert!(!r.step(|_, _, _| panic!()));
    assert!(r.submit(START, false));
    for _ in 0..25 { assert!(r.step(|_, _, _| panic!())); }
    let mut writes = 0;
    for row in 0..208 {
      assert!(r.submit(State { x: row * 32, ..START }, true));
      assert!(r.step(|x, y, color| {
        assert!(x < 768 && y / 3 == row as usize);
        if x / 3 == 19 && y / 3 == 16 { assert_eq!(color, 0x70b5ff); }
        writes += 1;
      }));
      assert_eq!(writes, (row + 1) * 2304);
    }
    writes = 0;
    assert!(!r.step(|_, _, _| writes += 1));
    assert_eq!(writes, 1728);
    assert_eq!(r.canvas.get(210, 16), 0x70b5ff);
    assert!(!r.submit(State { x: 207 * 32 + 31, ticks: u64::MAX, ..START }, true));
    assert!(!r.step(|_, _, _| panic!()));
    assert!(r.submit(State { x: 207 * 32, ..START }, false));
    writes = 0;
    assert!(!r.step(|_, _, _| writes += 1));
    assert_eq!(writes, 576);
  }

  #[test]
  fn dirty_updates_restore_every_pixel_after_sustained_motion() {
    let mut r = Renderer::new();
    r.submit(START, false);
    let mut frame = vec![0; 768 * 624];
    while r.step(|x, y, color| frame[y * 768 + x] = color) {}
    let original = frame.clone();
    let start = std::time::Instant::now();
    for i in 0..4096 {
      let x = (i * 13 % 249) * 32;
      let y = (i * 17 % 185) * 32;
      r.submit(State { x, y, ..START }, i % 2 == 0);
      let mut count = 0;
      assert!(!r.step(|x, y, color| {
        assert!(x < 768 && y < 624);
        frame[y * 768 + x] = color;
        count += 1;
      }));
      assert!(count <= 1728);
      assert_eq!(frame[(y as usize / 32 * 768 + x as usize / 32 + 3) * 3], 0x70b5ff);
    }
    let elapsed = start.elapsed();
    eprintln!("4096 dirty frames: {elapsed:?}");
    assert!(elapsed.as_secs() < 3);
    r.submit(START, false);
    assert!(!r.step(|x, y, color| frame[y * 768 + x] = color));
    assert_eq!(frame, original);
  }
}
