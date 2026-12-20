// SPDX-License-Identifier: MIT OR Apache-2.0

//! Opaque logical framebuffer. Use `Canvas::new()` in static storage rather
//! than putting a 208 KiB temporary on a kernel stack.

const WIDTH: usize = 256;
const HEIGHT: usize = 208;
const RGB: u32 = 0x00ff_ffff;
const TILES: usize = 160;
const SIDE: usize = 8;
const PALETTE: usize = TILES * SIDE * SIDE;

// Art: Kenney, Micro Roguelike 1.4 (CC0), https://kenney.nl/assets/micro-roguelike
// Repacked as consecutive indexed tiles followed by 256 RGBA entries.
static ART: &[u8; PALETTE + 256 * 4] = include_bytes!("kenney.bin");

pub(crate) struct Canvas {
  rows: [[u32; WIDTH]; HEIGHT],
}

impl Canvas {
  pub(crate) const fn new() -> Self {
    Self {
      rows: [[0; WIDTH]; HEIGHT],
    }
  }

  /// Red occupies bits 0..8, green 8..16 and blue 16..24. Outside is black.
  pub(crate) fn get(&self, x: usize, y: usize) -> u32 {
    if x < WIDTH && y < HEIGHT {
      self.rows[y][x]
    } else {
      0
    }
  }

  pub(crate) fn pixel(&mut self, x: i32, y: i32, color: u32) {
    if (x as usize) < WIDTH && (y as usize) < HEIGHT {
      self.rows[y as usize][x as usize] = color & RGB;
    }
  }

  /// Half-open extents; nonpositive dimensions are empty.
  pub(crate) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let left = x.max(0);
    let top = y.max(0);
    let right = x.saturating_add(w).min(WIDTH as i32);
    let bottom = y.saturating_add(h).min(HEIGHT as i32);
    if left >= right || top >= bottom {
      return;
    }
    for row in &mut self.rows[top as usize..bottom as usize] {
      row[left as usize..right as usize].fill(color & RGB);
    }
  }

  /// Inclusive endpoints. Traverse in increasing major coordinate so reversing
  /// the endpoints cannot change which pixel wins a half-step tie.
  pub(crate) fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
    let steep = y0.abs_diff(y1) > x0.abs_diff(x1);
    let (mut a, mut b, limit) = if steep {
      ((y0, x0), (y1, x1), HEIGHT)
    } else {
      ((x0, y0), (x1, y1), WIDTH)
    };
    if a.0 > b.0 {
      core::mem::swap(&mut a, &mut b);
    }
    let start = a.0.max(0);
    let end = b.0.min(limit as i32 - 1);
    if start > end {
      return;
    }
    let span = u64::from(a.0.abs_diff(b.0));
    if span == 0 {
      self.pixel(x0, y0, color);
      return;
    }

    // Jump directly to the first visible major coordinate, retaining the
    // rounding error from the skipped steps. (2^32-1)^2 + span/2 fits u64.
    let rise = u64::from(a.1.abs_diff(b.1));
    let direction = if b.1 < a.1 { -1 } else { 1 };
    let phase = u64::from(start.abs_diff(a.0)) * rise + span / 2;
    let mut minor = i64::from(a.1) + direction * (phase / span) as i64;
    let mut error = phase % span;
    for major in start..=end {
      if steep {
        self.pixel(minor as i32, major, color);
      } else {
        self.pixel(major, minor as i32, color);
      }
      error += rise;
      if error >= span {
        error -= span;
        minor += direction;
      }
    }
  }

  /// Tile IDs are zero-based. Transparent entries and unknown IDs write nothing.
  pub(crate) fn sprite(&mut self, x: i32, y: i32, id: u8) {
    if id as usize >= TILES
      || x <= -(SIDE as i32)
      || y <= -(SIDE as i32)
      || x >= WIDTH as i32
      || y >= HEIGHT as i32
    {
      return;
    }
    let base = id as usize * SIDE * SIDE;
    for dy in 0..SIDE {
      for dx in 0..SIDE {
        let index = ART[base + dy * SIDE + dx] as usize;
        let p = PALETTE + index * 4;
        if ART[p + 3] != 0 {
          let color = u32::from_le_bytes([ART[p], ART[p + 1], ART[p + 2], 0]);
          self.pixel(x + dx as i32, y + dy as i32, color);
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  const MAX: i32 = i32::MAX;
  const MIN: i32 = i32::MIN;

  static BLACK: Canvas = Canvas::new();

  #[test]
  fn pixels_and_half_open_rectangles() {
    let mut c = Canvas::new();
    assert_eq!(c.rows, BLACK.rows);
    c.rect(-2, -1, 5, 3, 0xff33_2211);
    c.rect(254, 207, MAX, MAX, 7);
    c.pixel(255, 207, 0xff00_0009);
    for y in 0..HEIGHT {
      for x in 0..WIDTH {
        let expected = match (x, y) {
          (0..=2, 0..=1) => 0x33_2211,
          (254, 207) => 7,
          (255, 207) => 9,
          _ => 0,
        };
        assert_eq!(c.get(x, y), expected, "({x},{y})");
      }
    }
  }

  #[test]
  fn diagnostics_invalid_requests_leave_no_partial_writes() {
    let mut c = Canvas::new();
    c.rect(0, 0, MAX, MAX, 42);
    for v in [MIN, -8, 256, MAX] {
      c.pixel(v, 0, 1);
      c.pixel(0, v, 1);
      c.sprite(v, 0, 0);
      c.sprite(0, v, 0);
      c.line(v, MIN, v, MAX, 1);
      c.line(MIN, v, MAX, v, 1);
    }
    for size in [MIN, -1, 0] {
      c.rect(1, 1, size, MAX, 1);
      c.rect(1, 1, MAX, size, 1);
    }
    for id in 160..=255 {
      c.sprite(0, 0, id);
    }
    assert_eq!(c.get(256, 0), 0);
    assert_eq!(c.get(0, 208), 0);
    assert_eq!(c.get(usize::MAX, usize::MAX), 0);
    assert!(c.rows.iter().flatten().all(|&p| p == 42));
  }

  #[test]
  fn lines_cover_all_octants_ties_and_points_in_both_directions() {
    let mut c = Canvas::new();
    for steep in [false, true] {
      for dy in -6i32..=6 {
        for reverse in [false, true] {
          let point = |i, j| {
            if steep {
              (10 + j, 10 + i)
            } else {
              (10 + i, 10 + j)
            }
          };
          let (x, y) = point(6, dy);
          if reverse {
            c.line(x, y, 10, 10, u32::MAX);
          } else {
            c.line(10, 10, x, y, u32::MAX);
          }
          for i in 0..=6 {
            let (x, y) = point(i, (i * dy + 3 * dy.signum()) / 6);
            assert_eq!(c.get(x as usize, y as usize), RGB);
            c.pixel(x, y, 0);
          }
          assert_eq!(c.rows, BLACK.rows);
        }
      }
    }
    c.line(4, 5, 4, 5, 3);
    assert_eq!(c.get(4, 5), 3);
  }

  #[test]
  fn clipping_preserves_line_phase_and_extreme_diagonals() {
    let mut c = Canvas::new();
    c.line(-3, 0, 3, 2, 1);
    for (x, y) in [(0, 1), (1, 1), (2, 2), (3, 2)] {
      assert_eq!(c.get(x, y), 1);
      c.pixel(x as i32, y as i32, 0);
    }
    c.line(MAX, MAX, MIN, MIN, 2);
    c.line(MIN, MAX, MAX, MIN, 3);
    for i in 0..208 {
      assert_eq!(c.get(i, i), 2);
      c.pixel(i as i32, i as i32, 0);
    }
    assert_eq!(c.rows, BLACK.rows);
  }

  #[test]
  fn integration_all_tiles_over_background_and_clipped_corners() {
    let mut c = Canvas::new();
    let mut seen = [false; 2];
    for id in 0..160u8 {
      for (x, y) in [(10, 10), (-3, -5), (251, 205), (-7, 207), (255, -7)] {
        c.rect(x, y, 8, 8, 0xff12_3456);
        c.sprite(x, y, id);
        for i in 0..64 {
          let px = (x + (i % 8) as i32) as usize;
          let py = (y + (i / 8) as i32) as usize;
          if px >= WIDTH || py >= HEIGHT {
            continue;
          }
          let p = 10240 + 4 * ART[id as usize * 64 + i] as usize;
          let rgba = u32::from_le_bytes(ART[p..p + 4].try_into().unwrap());
          let visible = rgba >> 24 != 0;
          seen[visible as usize] = true;
          let expected = if visible { rgba & RGB } else { 0x12_3456 };
          assert_eq!(c.get(px, py), expected, "tile {id}, offset {i}");
          c.pixel(px as i32, py as i32, 0);
        }
      }
    }
    assert_eq!(seen, [true, true]);
    assert_eq!(c.rows, BLACK.rows);
  }

  #[test]
  fn performance_storage_budget_and_full_span_lines() {
    // Deterministic budgets: one u32 per pixel and at most one sample per
    // major coordinate, even when each segment spans the entire i32 range.
    assert_eq!(core::mem::size_of::<Canvas>(), 208 * 1024);
    let mut c = Canvas::new();
    for y in 0..208 {
      c.line(MIN, y, MAX, y, y as u32 + 1);
    }
    for (y, row) in c.rows.iter().enumerate() {
      assert_eq!(row, &[y as u32 + 1; 256]);
    }
  }

  #[test]
  fn stress_mixed_workload_is_reversible_and_canvas_recovers() {
    let mut c = Canvas::new();
    let mut seed = 17u32;
    let mut next = || {
      seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
      seed as i32
    };
    for i in 0..8192 {
      let (x, y) = (next().rem_euclid(256), next().rem_euclid(208));
      let (a, b) = (next(), next());
      c.sprite(x, y, i as u8);
      c.rect(x, y, 8, 8, 0);
      c.line(x, y, a, b, RGB);
      assert_eq!(c.get(x as usize, y as usize), RGB);
      c.line(a, b, x, y, 0);
      if i % 128 == 127 {
        assert_eq!(c.rows, BLACK.rows);
      }
    }
    c.rect(-1, -1, MAX, MAX, 7);
    assert!(c.rows.iter().flatten().all(|&p| p == 7));
  }
}
