// SPDX-License-Identifier: MIT OR Apache-2.0

//! Adventure presentation. Art: Kenney, Micro Roguelike 1.4 (CC0),
//! https://kenney.nl/assets/micro-roguelike. Like graphics.rs, keep the
//! canvas in static storage and finish each snapshot before sampling again.

use crate::adventure::{Item, State};
use crate::raster::Canvas;
use crate::sim::Action;

// Canvas packs red in the low byte.
const DARK: u32 = 0x232322;
const PANEL: u32 = 0x30231e;
const EDGE: u32 = 0x706e3d;
const GOLD: u32 = 0x78e4ff;
const MINT: u32 = 0x87de5d;
const IVORY: u32 = 0xebffff;
const RED: u32 = 0x4b56eb;

#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
  state: State,
  playing: bool,
  walking: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Camera(i32, i32);

impl View {
  fn target(self) -> Camera {
    Camera((self.state.x - 16).clamp(0, 32) * 8, (self.state.y - 12).clamp(0, 16) * 8)
  }

  // Tile appearance depends on inventory and quest flags, not on the
  // avatar or clock. Keep private quest fields in the equality check.
  fn map_key(self) -> State {
    let mut s = self.state;
    s.x = 0;
    s.y = 0;
    s.facing = Action::Idle;
    s.hp = 0;
    s.message = "";
    s.ticks = 0;
    s
  }

  fn player(self, c: &mut Canvas, camera: Camera) {
    let x = self.state.x * 8 - camera.0;
    let y = self.state.y * 8 - camera.1;
    if y >= 192 { return; }
    c.sprite(x, y, 5);
    if self.walking {
      let foot = if self.state.ticks & 1 == 0 { 2 } else { 5 };
      c.pixel(x + foot, y + 7, DARK);
      c.pixel(x + 7 - foot, y + 7, 0x5661ba);
    } else if self.playing && self.state.ticks & 8 != 0 {
      // The crest catches the light during the idle breathing cycle.
      c.rect(x + 3, y, 2, 1, DARK);
      c.rect(x + 3, y + 1, 2, 1, GOLD);
    }
    let (dx, dy) = match self.state.facing {
      Action::Up => (0, -1), Action::Down => (0, 1),
      Action::Left => (-1, 0), Action::Right => (1, 0),
      Action::Idle | Action::Interact => return,
    };
    // A two-pixel tip and swept wings, clear of the centre of the sprite.
    let (a, b) = (x + 3 + dx * 3 + dx.max(0), y + 3 + dy * 3 + dy.max(0));
    for i in -1..=2 {
      let inset = i32::from(i == -1 || i == 2);
      c.pixel(a + dy.abs() * i - dx * inset, b + dx.abs() * i - dy * inset, GOLD);
    }
  }
}

impl Camera {
  fn follow(self, target: Self) -> Self {
    Self(self.0 + (target.0 - self.0).clamp(-4, 4), self.1 + (target.1 - self.1).clamp(-4, 4))
  }
}

// Three columns, least significant bit at the top. Six pixels per letter
// leaves space for all 22 prompt characters even with the bag full.
fn glyph(ch: u8) -> [u8; 3] {
  match ch {
    b'A' => [30,5,30], b'B' => [31,21,10], b'C' => [14,17,17], b'D' => [31,17,14],
    b'E' => [31,21,17], b'F' => [31,5,1], b'G' => [14,17,29], b'H' => [31,4,31],
    b'I' => [17,31,17], b'J' => [8,16,15], b'K' => [31,4,27], b'L' => [31,16,16],
    b'M' => [31,6,31], b'N' => [31,14,31], b'O' => [14,17,14], b'P' => [31,5,2],
    b'Q' => [14,25,30], b'R' => [31,5,26], b'S' => [18,21,9], b'T' => [1,31,1],
    b'U' => [15,16,15], b'V' => [7,24,7], b'W' => [31,12,31], b'X' => [27,4,27],
    b'Y' => [3,28,3], b'Z' => [25,21,19],
    b'0' => [31,17,31], b'1' => [18,31,16], b'2' => [29,21,23], b'3' => [17,21,31],
    b'4' => [7,4,31], b'5' => [23,21,29], b'6' => [31,21,29], b'7' => [1,29,3],
    b'8' => [31,21,31], b'9' => [23,21,31], b'!' => [0,23,0], b'.' => [0,16,0],
    b':' => [0,10,0], b'-' => [4,4,4], b'+' => [4,14,4], b'/' => [24,4,3],
    b'\'' => [0,3,0], b',' => [16,8,0], b' ' => [0; 3], _ => [1,21,2],
  }
}

fn text(c: &mut Canvas, x: i32, s: &str, ink: u32) {
  for (i, ch) in s.bytes().take(22).enumerate() {
    for (col, bits) in glyph(ch).into_iter().enumerate() {
      for row in 0..5 {
        if bits & (1 << row) != 0 {
          // Widen the outer strokes, leaving a one-pixel counter and gap.
          let offset = [0, 2, 3][col];
          c.rect(x + i as i32 * 6 + offset, 196 + row * 2, [2, 1, 2][col], 2, ink);
        }
      }
    }
  }
}

fn hud(c: &mut Canvas, view: View) {
  c.rect(0, 192, 256, 16, PANEL);
  c.line(0, 192, 255, 192, EDGE);
  for i in 0..3 {
    let x = 3 + 9 * i;
    let ink = if i < i32::from(view.state.hp) { RED } else { EDGE };
    for j in [0, 4] { c.rect(x + j + 1, 197, 2, 1, ink); }
    c.rect(x, 198, 7, 3, ink);
    for j in 1..=3 { c.rect(x + j, 200 + j, 7 - j * 2, 1, ink); }
    c.pixel(x + 1, 198, if ink == RED { 0xb5b5ff } else { PANEL });

    let x = 32 + i * 13;
    c.rect(x, 195, 11, 11, EDGE);
    c.rect(x + 1, 196, 9, 9, DARK);
    match view.state.items[i as usize] {
      Some(Item::Key) => {
        c.rect(x + 2, 198, 4, 4, GOLD);
        c.rect(x + 3, 199, 2, 2, DARK);
        c.rect(x + 6, 200, 4, 1, GOLD);
        c.pixel(x + 8, 201, GOLD);
      }
      Some(Item::Gold) => {
        c.rect(x + 2, 198, 7, 5, 0x5ea6f2);
        c.rect(x + 3, 197, 5, 7, GOLD);
        c.rect(x + 4, 198, 1, 3, IVORY);
      }
      Some(Item::Potion) => {
        c.rect(x + 4, 197, 3, 3, IVORY);
        c.rect(x + 2, 200, 7, 3, MINT);
        c.rect(x + 3, 199, 5, 5, MINT);
        c.pixel(x + 4, 200, IVORY);
      }
      None => c.pixel(x + 5, 200, EDGE),
    }
  }
  text(c, 76, view.state.message, IVORY);
  let (label, ink) = if view.playing { ("PLAY", MINT) } else { ("PAUSED", GOLD) };
  c.rect(210, 195, 1, 11, ink);
  text(c, if view.playing { 223 } else { 217 }, label, ink);
}

fn layers(s: State, x: i32, y: i32) -> (u8, Option<u8>, Option<u8>) {
  let t = s.tile(x, y);
  (t.terrain, t.decoration, t.object)
}

// Standalone images own a canvas. On the desktop only this small state is
// application-specific; the explorer supplies the same canvas for every turn.
#[cfg(not(feature = "desktop"))]
pub(crate) struct Renderer {
  canvas: Canvas,
  scene: Scene,
}

#[cfg(not(feature = "desktop"))]
impl Renderer {
  pub(crate) const fn new() -> Self { Self { canvas: Canvas::new(), scene: Scene::new() } }

  pub(crate) fn submit(&mut self, state: State, playing: bool) -> bool {
    self.scene.submit(state, playing)
  }

  pub(crate) fn step(&mut self, put: impl FnMut(usize, usize, u32)) -> bool {
    self.scene.step(&mut self.canvas, put)
  }
}

pub(crate) struct Scene {
  latest: Option<View>,
  drawn: Option<View>,
  active: Option<View>,
  camera: Camera,
  scrolling: bool,
  row: i32,
  // One bit per eight logical pixels, including two HUD bands.
  dirty: [u32; 26],
}

impl Scene {
  pub(crate) const fn new() -> Self {
    Self {
      latest: None, drawn: None, active: None,
      camera: Camera(0, 0), scrolling: false, row: 0, dirty: [0; 26],
    }
  }

  pub(crate) fn submit(&mut self, mut state: State, playing: bool) -> bool {
    if !(0..64).contains(&state.x) || !(0..40).contains(&state.y) { return false; }
    if !playing { state.ticks = 0; }
    if let Some(old) = self.latest && old.state == state && old.playing == playing { return false; }
    let walking = playing && self.latest.is_some_and(|v| (v.state.x, v.state.y) != (state.x, state.y));
    if !walking { state.ticks &= 8; }
    let view = View { state, playing, walking };
    if self.latest == Some(view) { return false; }
    self.latest = Some(view);
    true
  }

  fn background(&self, canvas: &mut Canvas, x: i32, y: i32, tile: (u8, Option<u8>, Option<u8>)) {
    let (u, v) = (x * 8 - self.camera.0, y * 8 - self.camera.1);
    canvas.rect(u, v, 8, 8, DARK);
    canvas.sprite(u, v, tile.0);
    if let Some(id) = tile.1 { canvas.sprite(u, v, id); }
    if let Some(id) = tile.2 { canvas.sprite(u, v, id); }
  }

  fn compose_row(&mut self, canvas: &mut Canvas, view: View) {
    let Camera(cx, cy) = self.camera;
    let y = cy / 8 + self.row;
    // A moving camera can expose a partial 33rd column and 25th row.
    // A stationary camera is always tile-aligned, so only compare layers
    // there. This also catches distant changes such as an unlocked gate.
    for x in cx / 8..=(cx + 255) / 8 {
      let tile = layers(view.state, x, y);
      if !self.scrolling {
        if let Some(old) = self.drawn && (x, y) != (old.state.x, old.state.y)
          && (x, y) != (view.state.x, view.state.y) && tile == layers(old.state, x, y) { continue; }
        self.dirty[self.row as usize] |= 1 << (x - cx / 8);
      }
      self.background(canvas, x, y, tile);
    }
  }

  fn overlay(&mut self, canvas: &mut Canvas, view: View) {
    view.player(canvas, self.camera);
    // Repair any spill from the partial bottom row before scanout. Only
    // transfer HUD regions whose contents changed on the physical display.
    let mut mask = u32::MAX;
    if let Some(old) = self.drawn {
      mask = 0;
      if old.state.hp != view.state.hp { mask |= 0xf; }
      if old.state.items != view.state.items { mask |= 0x1f0; }
      if old.state.message != view.state.message { mask |= 0x03ff_fe00; }
      if old.playing != view.playing { mask |= 0xfc00_0000; }
    }
    if mask != 0 || self.camera.1 % 8 != 0 { hud(canvas, view); }
    self.dirty[24..].fill(mask);
  }

  fn begin(&mut self, canvas: &mut Canvas, latest: View) {
    let next = if self.drawn.is_none() { latest.target() } else { self.camera.follow(latest.target()) };
    self.scrolling = self.drawn.is_none() || next != self.camera;
    self.camera = next;
    self.active = Some(latest);
    self.dirty.fill(if self.scrolling { u32::MAX } else { 0 });
    self.row = 0;
    let Some(old) = self.drawn else { return; };
    if self.scrolling || old.map_key() != latest.map_key() { return; }

    // Skip the map pass for ordinary movement. A coalesced teleport can
    // leave the previous avatar off screen, even below the HUD boundary.
    for s in [old.state, latest.state] {
      let (col, row) = (s.x - next.0 / 8, s.y - next.1 / 8);
      if (0..32).contains(&col) && (0..24).contains(&row) {
        self.dirty[row as usize] |= 1 << col;
        self.background(canvas, s.x, s.y, layers(latest.state, s.x, s.y));
      }
    }
    self.row = 24;
  }

  // One map row, one overlay, or at most 256 * 3 * 3 output pixels per turn.
  pub(crate) fn step(&mut self, canvas: &mut Canvas, mut put: impl FnMut(usize, usize, u32)) -> bool {
    let Some(latest) = self.latest else { return false; };
    if self.active.is_none() {
      if self.drawn == Some(latest) && self.camera == latest.target() { return false; }
      self.begin(canvas, latest);
    }
    let view = self.active.unwrap();
    let rows = 24 + i32::from(self.camera.1 % 8 != 0);
    if self.row < rows {
      self.compose_row(canvas, view);
      self.row += 1;
      return true;
    }
    if self.row == rows {
      self.overlay(canvas, view);
      self.row += 1;
      return true;
    }
    let mut y = (self.row - rows - 1) as usize;
    while y < 208 && self.dirty[y / 8] == 0 { y += 8; }
    if y < 208 {
      let mut mask = self.dirty[y / 8];
      while mask != 0 {
        let left = mask.trailing_zeros() as usize * 8;
        mask &= mask - 1;
        for x in left..left + 8 {
          let color = canvas.get(x, y);
          for dy in 0..3 {
            for dx in 0..3 { put(x * 3 + dx, y * 3 + dy, color); }
          }
        }
      }
      self.row = rows + 2 + y as i32;
      if y < 207 { return true; }
    }
    self.drawn = self.active.take();
    view != latest || self.camera != latest.target()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  const START: State = State::INITIAL;
  const FRAME: usize = 768 * 624;

  fn drain(r: &mut Renderer, frame: &mut [u32]) -> (usize, usize) {
    let mut writes = 0;
    for turns in 1..=64 * 234 {
      let before = writes;
      let more = r.step(|x, y, color| {
        assert!(x < 768 && y < 624 && color <= 0xffffff);
        frame[y * 768 + x] = color;
        writes += 1;
      });
      assert!(writes - before <= 2304);
      if !more {
        assert!(!r.step(|_, _, _| panic!("writes after settling")));
        return (turns, writes);
      }
    }
    panic!("camera did not settle");
  }

  fn sample(frame: &[u32], x: usize, y: usize, color: u32) {
    for dy in 0..3 {
      for dx in 0..3 {
        assert_eq!(frame[(y * 3 + dy) * 768 + x * 3 + dx], color, "({x},{y})");
      }
    }
  }

  #[test]
  fn spawn_screenshot_and_inventory_changes_reach_the_scaled_display() {
    let mut r = Renderer::new();
    let mut frame = vec![u32::MAX; FRAME];
    assert!(r.submit(START, false));
    assert_eq!(drain(&mut r, &mut frame), (233, FRAME));
    assert!(!frame.contains(&u32::MAX));
    for (x, y, color) in [
      (0, 0, 0xd1c2c2), (19, 16, 0x70b5ff), (19, 24, 0x5661ba),
      (38, 17, GOLD), (65, 16, 0xd1c2c2), (96, 16, 0x5661ba),
      (0, 192, EDGE), (6, 199, RED), (37, 200, EDGE), (217, 196, GOLD),
      (255, 207, PANEL),
    ] { sample(&frame, x, y, color); }
    let initial = frame.clone();
    let mut s = START;
    s.hp = 1;
    s.items = [Some(Item::Key), Some(Item::Gold), Some(Item::Potion)];
    s.message = "ABCDEFGHIJKLMNOPQRSTUV";
    assert!(r.submit(s, true));
    let (turns, writes) = drain(&mut r, &mut frame);
    assert!(turns <= 50 && writes < FRAME / 8);
    for (x, y, color) in [
      (38, 17, DARK), (6, 199, RED), (15, 199, EDGE), (34, 198, GOLD),
      (49, 198, IVORY), (61, 201, MINT), (78, 196, IVORY), (206, 196, IVORY),
      (217, 196, PANEL), (223, 196, MINT),
    ] { sample(&frame, x, y, color); }
    r.submit(START, false);
    drain(&mut r, &mut frame);
    assert_eq!(frame, initial);
  }

  #[test]
  fn direction_stride_idle_and_paused_clock() {
    let mut r = Renderer::new();
    let mut frame = vec![0; FRAME];
    let mut s = START;
    for (dir, x, y) in [(Action::Up, 19, 16), (Action::Down, 19, 23),
                        (Action::Left, 16, 19), (Action::Right, 23, 19)] {
      s.facing = dir;
      assert!(r.submit(s, true));
      drain(&mut r, &mut frame);
      sample(&frame, x, y, GOLD);
    }
    s.x += 1;
    s.ticks = 1;
    assert!(r.submit(s, true));
    assert!(!r.submit(s, true));
    assert_eq!(drain(&mut r, &mut frame), (10, 1152));
    sample(&frame, 29, 23, DARK);
    sample(&frame, 26, 23, 0x5661ba);
    s.x -= 1;
    s.ticks = 2;
    r.submit(s, true);
    drain(&mut r, &mut frame);
    sample(&frame, 18, 23, DARK);
    sample(&frame, 21, 23, 0x5661ba);
    s.ticks = 3;
    assert!(r.submit(s, true));
    assert_eq!(drain(&mut r, &mut frame), (10, 576));
    sample(&frame, 19, 16, 0x70b5ff);
    s.ticks = 7;
    assert!(!r.submit(s, true));
    s.ticks = 8;
    assert!(r.submit(s, true));
    assert_eq!(drain(&mut r, &mut frame), (10, 576));
    sample(&frame, 19, 16, DARK);
    sample(&frame, 19, 17, GOLD);
    r.submit(s, false);
    drain(&mut r, &mut frame);
    for ticks in [0, 7, 8, 16, u64::MAX] {
      s.ticks = ticks;
      assert!(!r.submit(s, false));
      assert!(!r.step(|_, _, _| panic!()));
    }
  }

  #[test]
  fn camera_bounds_and_diagonal_half_tiles_never_scroll_the_hud() {
    let mut s = START;
    for y in 0..40 {
      for x in 0..64 {
        s.x = x;
        s.y = y;
        let target = View { state: s, playing: false, walking: false }.target();
        assert!((0..=256).contains(&target.0) && (0..=128).contains(&target.1));
        assert!((0..=248).contains(&(x * 8 - target.0)));
        assert!((0..=184).contains(&(y * 8 - target.1)));
        let mut camera = Camera(0, 0);
        for _ in 0..64 {
          let next = camera.follow(target);
          assert!(camera.0.abs_diff(next.0) <= 4 && camera.1.abs_diff(next.1) <= 4);
          camera = next;
        }
        assert_eq!(camera, target);
      }
    }
    assert_eq!(View { state: s, playing: false, walking: false }.target(), Camera(256, 128));
    let mut r = Renderer::new();
    let mut frame = vec![0; FRAME];
    r.submit(START, false);
    drain(&mut r, &mut frame);
    let original = frame.clone();
    s.x = 17;
    s.y = 13;
    r.submit(s, false);
    for (camera, turns) in [(Camera(4, 4), 219), (Camera(8, 8), 218)] {
      let mut writes = 0;
      for turn in 1..=turns {
        let more = r.step(|x, y, color| {
          assert!(x < 768 && y < 576);
          frame[y * 768 + x] = color;
          writes += 1;
        });
        assert_eq!(more, turn != turns || camera == Camera(4, 4));
      }
      assert_eq!(r.scene.camera, camera);
      assert_eq!(writes, 768 * 576);
      sample(&frame, 38 - camera.0 as usize, 17 - camera.1 as usize, GOLD);
      for y in 192..208 {
        for x in 0..256 { sample(&frame, x, y, r.canvas.get(x, y)); }
      }
    }
    r.submit(START, false);
    drain(&mut r, &mut frame);
    assert_eq!(frame, original);
  }

  #[test]
  fn stress_latest_wins_without_tearing_during_composition_or_scanout() {
    let mut r = Renderer::new();
    let mut frame = vec![0; FRAME];
    r.submit(START, false);
    let mut s = START;
    for i in 0..233 {
      assert!(r.step(|x, y, color| frame[y * 768 + x] = color));
      s.x = 3 + i % 5;
      s.ticks = i as u64;
      assert!(r.submit(s, true));
    }
    sample(&frame, 19, 16, 0x70b5ff);
    sample(&frame, 217, 196, GOLD);
    let original = frame.clone();
    let (_, writes) = drain(&mut r, &mut frame);
    assert_eq!(writes, (128 + 48 * 16) * 9);
    sample(&frame, s.x as usize * 8 + 3, 16, 0x70b5ff);
    sample(&frame, 223, 196, MINT);
    let start = std::time::Instant::now();
    for i in 0..4096 {
      s.x = 2 + i % 12;
      s.y = 2 + i % 9;
      s.ticks = i as u64;
      assert!(r.submit(s, true));
      let (turns, writes) = drain(&mut r, &mut frame);
      assert!(turns <= 18 && writes <= 1152);
      sample(&frame, s.x as usize * 8 + 3, s.y as usize * 8, 0x70b5ff);
    }
    let bytes = size_of::<Renderer>();
    eprintln!("4096 dirty frames: {:?}, renderer: {bytes} bytes", start.elapsed());
    assert!(bytes <= 208 * 1024 + 512);
    r.submit(START, false);
    drain(&mut r, &mut frame);
    assert_eq!(frame, original);
  }

  #[test]
  fn retarget_during_scroll_restores_even_an_offscreen_avatar() {
    let mut r = Renderer::new();
    let mut frame = vec![0; FRAME];
    r.submit(START, false);
    drain(&mut r, &mut frame);
    let original = frame.clone();
    let mut s = START;
    s.x = 63;
    s.y = 39;
    r.submit(s, false);
    for _ in 0..220 { assert!(r.step(|x, y, color| frame[y * 768 + x] = color)); }
    assert_eq!(r.scene.camera, Camera(8, 8));
    s.x = 17;
    s.y = 13;
    r.submit(s, false);
    drain(&mut r, &mut frame);
    sample(&frame, 131, 96, 0x70b5ff);
    r.submit(START, false);
    drain(&mut r, &mut frame);
    assert_eq!(frame, original);
  }

  #[test]
  fn diagnostics_invalid_coordinates_do_not_replace_pending_work() {
    let mut r = Renderer::new();
    assert!(!r.step(|_, _, _| panic!()));
    assert!(r.submit(START, false));
    for (x, y) in [(i32::MIN, 2), (64, 2), (2, -1), (2, 40), (i32::MAX, i32::MAX)] {
      let mut s = START;
      s.x = x;
      s.y = y;
      assert!(!r.submit(s, true));
    }
    let mut frame = vec![0; FRAME];
    assert_eq!(drain(&mut r, &mut frame), (233, FRAME));
    sample(&frame, 19, 16, 0x70b5ff);
    for ch in b'A'..=b'Z' { assert_ne!(glyph(ch), glyph(b'?')); }
    let mut s = START;
    s.hp = u8::MAX;
    s.message = "############################";
    s.facing = Action::Interact;
    r.submit(s, false);
    drain(&mut r, &mut frame);
    sample(&frame, 210, 196, GOLD);
    sample(&frame, 217, 196, GOLD);
  }
}
