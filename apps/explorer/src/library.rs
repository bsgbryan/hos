// SPDX-License-Identifier: MIT OR Apache-2.0

//! HOSFS lantern library. Original room and lettering drawn directly in pixels.
//! Player: Kenney, Micro Roguelike 1.4 (CC0), https://kenney.nl/assets/micro-roguelike
//! Keep the renderer in static storage: the canvas alone is 208 KiB.

use crate::explorer::{Mode, Prompt, View};
use crate::fs::{Info, Kind};
use crate::raster::Canvas;

// Canvas stores red first, in the low byte.
const NIGHT: u32 = 0x241522;
const PANEL: u32 = 0x382239;
const EDGE: u32 = 0x675077;
const PAPER: u32 = 0xcfeaff;
const WHITE: u32 = 0xeaffff;
const GOLD: u32 = 0x71daff;
const JADE: u32 = 0xc1ed73;
const ROSE: u32 = 0x9190ff;
const WOOD: u32 = 0x364886;
const BRASS: u32 = 0x4771ba;

// Five columns, bit zero at the cap line. Descenders use the eighth row.
// Keep the one-pixel gutter even at the reader's full 40-character measure.
#[rustfmt::skip]
const FONT: [[u8; 5]; 95] = [
  [0,0,0,0,0], [0,0,95,0,0], [0,7,0,7,0], [20,127,20,127,20], // space ! " #
  [36,42,127,42,18], [67,35,8,98,97], [54,73,86,32,80], [0,0,3,0,0], // $ % & '
  [0,28,34,65,0], [0,65,34,28,0], [20,8,62,8,20], [8,8,62,8,8], // ( ) * +
  [0,128,96,0,0], [8,8,8,8,8], [0,0,96,0,0], [64,48,8,6,1], // , - . /
  [62,81,73,69,62], [0,66,127,64,0], [98,81,73,73,70], [34,65,73,73,54], // 0123
  [24,20,18,127,16], [39,69,69,69,57], [60,74,73,73,48], [1,97,17,9,7], // 4567
  [54,73,73,73,54], [6,73,73,41,30], [0,0,54,0,0], [0,128,102,0,0], // 89 : ;
  [8,20,34,65,0], [20,20,20,20,20], [0,65,34,20,8], [2,1,89,9,6], // < = > ?
  [62,65,93,85,30], [126,9,9,9,126], [127,73,73,73,54], [62,65,65,65,34], // @ ABC
  [127,65,65,34,28], [127,73,73,73,65], [127,9,9,9,1], [62,65,73,73,122], // DEFG
  [127,8,8,8,127], [0,65,127,65,0], [32,64,65,63,1], [127,8,20,34,65], // HIJK
  [127,64,64,64,64], [127,2,12,2,127], [127,4,8,16,127], [62,65,65,65,62], // LMNO
  [127,9,9,9,6], [62,65,81,33,94], [127,9,25,41,70], [38,73,73,73,50], // PQRS
  [1,1,127,1,1], [63,64,64,64,63], [15,48,64,48,15], [63,64,56,64,63], // TUVW
  [99,20,8,20,99], [3,4,120,4,3], [97,81,73,69,67], [0,127,65,65,0], // XYZ [
  [1,6,8,48,64], [0,65,65,127,0], [4,2,1,2,4], [128,128,128,128,128], // \ ] ^ _
  [0,1,2,0,0], [32,84,84,84,120], [127,72,68,68,56], [56,68,68,68,40], // ` abc
  [56,68,68,72,127], [56,84,84,84,24], [8,126,9,1,2], [24,164,164,164,124], // defg
  [127,8,4,4,120], [0,68,125,64,0], [64,128,132,125,0], [127,16,40,68,0], // hijk
  [0,65,127,64,0], [124,4,56,4,120], [124,8,4,4,120], [56,68,68,68,56], // lmno
  [252,36,36,36,24], [24,36,36,36,252], [124,8,4,4,8], [72,84,84,84,36], // pqrs
  [4,63,68,64,32], [60,64,64,32,124], [28,32,64,32,28], [60,64,48,64,60], // tuvw
  [68,40,16,40,68], [28,160,160,160,124], [68,100,84,76,68], [0,8,54,65,0], // xyz {
  [0,0,127,0,0], [0,65,54,8,0], [8,4,8,16,8], // | } ~
];

fn text(c: &mut Canvas, mut x: i32, y: i32, bytes: &[u8], ink: u32) {
  for &ch in bytes.iter().take(40) {
    let ch = if (32..=126).contains(&ch) { ch } else { b'?' };
    for (dx, mut bits) in FONT[(ch - 32) as usize].into_iter().enumerate() {
      while bits != 0 {
        c.pixel(x + dx as i32, y + bits.trailing_zeros() as i32, ink);
        bits &= bits - 1;
      }
    }
    x += 6;
  }
}

fn number(c: &mut Canvas, x: i32, y: i32, mut n: usize, ink: u32) -> i32 {
  let mut buf = [0; 20];
  let mut i = buf.len();
  loop {
    i -= 1;
    buf[i] = b'0' + (n % 10) as u8;
    n /= 10;
    if n == 0 { break; }
  }
  text(c, x, y, &buf[i..], ink);
  x + 6 * (buf.len() - i) as i32
}

fn selected(v: &View) -> Option<&Info> {
  v.entries.get(v.selected).filter(|_| v.selected < v.len)?.as_ref()
}

fn path(c: &mut Canvas, v: &View) {
  c.rect(0, 0, 256, 32, NIGHT);
  c.rect(0, 0, 3, 32, BRASS);
  text(c, 8, 2, b"HOSFS", GOLD);
  let bytes = v.path.as_str().as_bytes();
  let split = bytes.len().min(34);
  text(c, 44, 2, &bytes[..split], WHITE);
  for (i, line) in bytes[split..].chunks(40).enumerate() {
    text(c, 8, 12 + i as i32 * 10, line, WHITE);
  }
  if bytes.len() <= 34 {
    text(c, 8, 17, b"Lantern Library", JADE);
    text(c, 194, 17, b"READ ONLY", PAPER);
  }
  c.rect(0, 31, 256, 1, GOLD);
}

fn lamp(c: &mut Canvas, x: i32, y: i32) {
  c.rect(x - 6, y - 4, 13, 9, WOOD);
  c.rect(x - 4, y - 6, 9, 13, WOOD);
  c.rect(x - 3, y - 4, 7, 9, NIGHT);
  c.rect(x - 2, y - 3, 5, 7, BRASS);
  c.rect(x - 1, y - 3, 3, 6, GOLD);
  c.rect(x, y - 1, 1, 4, WHITE);
  for dy in [-5, 5] { c.rect(x - 1, y + dy, 3, 1, GOLD); }
}

fn shelves(c: &mut Canvas) {
  c.rect(0, 32, 256, 16, NIGHT);
  for bay in 0..8 {
    let x = bay * 32;
    c.rect(x, 32, 2, 15, WOOD);
    for tier in 0..2 {
      let y = 38 + tier * 7;
      c.rect(x, y, 32, 1, BRASS);
      c.rect(x, y + 1, 32, 1, WOOD);
      for book in 0..9 {
        let seed = (bay * 13 + book * 7 + tier * 3) as usize;
        let h = 3 + (seed % 3) as i32;
        let ink = [0x635dc1, 0x827345, 0x8b558c, 0x416da2, 0x56539a][seed % 5];
        let left = x + 3 + book * 3;
        c.rect(left, y - h, 2, h, ink);
        if h == 5 { c.rect(left, y - 4, 2, 1, PAPER); }
      }
    }
  }
  for x in [16, 96, 160, 240] { lamp(c, x, 39); }
}

fn wall(c: &mut Canvas, x: i32, row: i32) {
  let y = 48 + row * 22;
  c.rect(x, y, 20, 22, NIGHT);
  for i in 0..4 {
    let top = y + i * 5;
    c.rect(x + 2, top, 16, 4, PANEL);
    c.rect(x + 5 + i % 2 * 8, top, 1, 4, NIGHT);
  }
  c.rect(x + 1, y, 1, 22, EDGE);
  c.rect(x + 18, y, 1, 22, EDGE);
  if row % 2 == 1 {
    lamp(c, x + 10, y + 10);
  } else {
    // Swallowtail tapestry with an embroidered star.
    c.rect(x + 4, y + 2, 12, 1, GOLD);
    c.rect(x + 5, y + 3, 10, 13, 0x603395);
    for i in 0..4 {
      c.rect(x + 5, y + 16 + i, 4 - i, 1, 0x603395);
      c.rect(x + 11 + i, y + 16 + i, 4 - i, 1, 0x603395);
    }
    c.rect(x + 9, y + 5, 2, 8, GOLD);
    c.rect(x + 7, y + 8, 6, 2, GOLD);
  }
}

fn object(c: &mut Canvas, x: i32, y: i32, kind: Kind) {
  c.rect(x - 9, y + 6, 18, 2, NIGHT);
  if kind == Kind::Directory {
    // Stepped arch, recessed oak door and luminous transom.
    for i in 0..4 {
      c.rect(x - 8 + i, y - 5 - i, 16 - i * 2, 12 + i, JADE);
    }
    c.rect(x - 6, y - 4, 12, 11, NIGHT);
    c.rect(x - 4, y - 6, 8, 3, NIGHT);
    c.rect(x - 3, y - 5, 6, 2, JADE);
    for i in 0..3 { c.rect(x - 5 + i * 4, y - 2, 3, 9, WOOD); }
    c.rect(x + 2, y + 1, 2, 2, GOLD);
    c.rect(x - 7, y + 6, 14, 1, PAPER);
  } else {
    let sealed = kind == Kind::ReadOnly;
    let trim = if sealed { ROSE } else { GOLD };
    c.rect(x - 8, y - 3, 16, 10, NIGHT);
    c.rect(x - 6, y - 5, 12, 3, NIGHT);
    c.rect(x - 7, y - 2, 14, 8, if sealed { EDGE } else { WOOD });
    c.rect(x - 6, y - 4, 12, 2, trim);
    for dx in [-6, 5] { c.rect(x + dx, y - 3, 1, 9, trim); }
    c.rect(x - 7, y, 14, 2, NIGHT);
    c.rect(x - 2, y, 4, 3, trim);
    if sealed {
      c.line(x - 5, y - 4, x + 5, y + 6, ROSE);
      c.line(x + 5, y - 4, x - 5, y + 6, ROSE);
      c.rect(x - 1, y, 2, 2, WHITE);
    } else {
      c.pixel(x, y + 1, NIGHT);
    }
  }
}

fn cell(c: &mut Canvas, index: usize, kind: Option<Kind>, focus: bool) {
  let col = (index % 6) as i32;
  let row = (index / 6) as i32;
  let (x, y) = (20 + col * 36, 48 + row * 22);
  c.rect(x, y, 36, 22, 0x322235);
  for i in 0..2 {
    for j in 0..2 {
      let left = x + i * 18;
      let top = y + j * 11;
      let shade = if (i + row + j + col) % 2 == 0 { 0x49344e } else { 0x432e47 };
      c.rect(left + 1, top + 1, 17, 10, shade);
      c.rect(left + 2, top + 1, 15, 1, 0x543e59);
      c.rect(left + 4 + (col + row * 3 + i * 5) % 10, top + 7, 2, 1, PANEL);
    }
  }
  if focus {
    c.rect(x, y, 36, 22, BRASS);
    c.rect(x + 1, y + 1, 34, 20, GOLD);
    c.rect(x + 2, y + 2, 32, 18, 0x406ca1);
    c.rect(x + 3, y + 3, 30, 16, 0x403d69);
    for dx in [1, 32] {
      for dy in [1, 19] { c.rect(x + dx, y + dy, 3, 2, WHITE); }
    }
    c.sprite(x + 4, y + 9, 5);
  }
  if let Some(kind) = kind { object(c, x + if focus { 22 } else { 18 }, y + 11, kind); }
}

fn details(c: &mut Canvas, v: &View) {
  c.rect(0, 158, 256, 24, PANEL);
  c.rect(0, 158, 256, 1, BRASS);
  if let Some(info) = selected(v) {
    text(c, 8, 161, info.name().as_bytes(), WHITE);
    let (label, ink): (&[u8], _) = match info.kind {
      Kind::Directory => (b"Directory", JADE),
      Kind::File => (b"File", GOLD),
      Kind::ReadOnly => (b"Sealed file", ROSE),
    };
    text(c, 8, 172, label, ink);
    let end = number(c, 86, 172, info.size, PAPER);
    text(c, end, 172, b" bytes", PAPER);
  } else {
    text(c, 8, 161, b"Empty directory", PAPER);
  }
  text(c, 176, 161, b"Item", GOLD);
  let end = number(c, 206, 161, if v.len == 0 { 0 } else { v.selected + 1 }, WHITE);
  text(c, end, 161, b"/", GOLD);
  number(c, end + 6, 161, v.len, WHITE);
}

fn footer(c: &mut Canvas, v: &View) {
  let menu = v.mode == Mode::Menu;
  c.rect(0, 184, 256, 24, NIGHT);
  if let Some(free) = v.free {
    let controls: &[u8] = match v.prompt {
      Prompt::Name(action) => {
        let label: &[u8] = match action {
          crate::fs::Change::Create(Kind::Directory) => b"New door:",
          crate::fs::Change::Create(_) => b"New file:",
          crate::fs::Change::Copy(_) => b"Copy as:",
          _ => b"Move as:",
        };
        text(c, 8, 187, label, GOLD);
        let n = v.name.iter().position(|&b| b == 0).unwrap_or(20);
        text(c, 72, 187, &v.name[..n], WHITE);
        c.rect(72 + 6 * n as i32, 195, 5, 1, JADE);
        b"Enter Confirm    Esc Cancel"
      }
      Prompt::Delete => b"Delete selected? Y Yes / other Cancel",
      Prompt::Discard => b"Discard draft? Y Yes / other Resume",
      Prompt::Edit => b"Ctrl-S Save  Ctrl-B/F Move  Esc Exit",
      Prompt::None if menu => b"E Open  T Rename  C Copy  M Move  X Del",
      Prompt::None if v.mode == Mode::Reader => b"A/D Page  I Edit text  B Close",
      Prompt::None if v.quick && v.carrying => b"E Open  B Parent  V Paste  Esc Cancel",
      Prompt::None if v.quick => b"WASD Move E Open B Back N Door F File",
      Prompt::None if v.carrying => b"E Menu  B Parent  V Paste  Esc Cancel",
      Prompt::None => b"WASD Move E Menu B Back N Door F File",
    };
    if !matches!(v.prompt, Prompt::Name(_)) {
      if let Some(msg) = v.notice { text(c, 8, 187, msg.as_bytes(), ROSE); }
      else if v.busy { text(c, 8, 187, b"Working...", GOLD); }
      else {
        text(c, 8, 187, b"WORKSHOP", JADE);
        let end = number(c, 86, 187, free, GOLD);
        text(c, end, 187, b" bytes free", PAPER);
      }
    }
    text(c, 8, 198, if matches!(v.prompt, Prompt::Name(_)) && let Some(msg) = v.notice {
      msg.as_bytes()
    } else { controls }, WHITE);
    return;
  }
  if menu {
    c.rect(4, 184, 248, 23, GOLD);
    c.rect(5, 185, 246, 21, PANEL);
    text(c, 10, 187, b"Actions", GOLD);
  }
  let (status, ink): (&[u8], _) = match (v.busy, v.notice) {
    (_, Some(msg)) => (msg.as_bytes(), ROSE),
    (true, _) => (b"Loading...", GOLD),
    _ if menu => (b"Choose an action", PAPER),
    _ if v.mode == Mode::Reader && v.page.binary => (b"Binary data", ROSE),
    _ if v.mode == Mode::Reader && v.page.more => (b"More pages >", JADE),
    _ if v.mode == Mode::Reader => (b"End of file", GOLD),
    _ => (b"HOSFS  /  Read only", JADE),
  };
  text(c, if menu { 66 } else { 8 }, 187, status, ink);
  let controls: &[u8] = match v.mode {
    Mode::Room if v.quick => b"WASD Move  E Open  B Parent  R Refresh",
    Mode::Room => b"WASD Move  E Menu  B Parent  R Refresh",
    Mode::Menu if selected(v).is_some_and(|i| i.kind == Kind::Directory) => b"> E Enter     B Close",
    Mode::Menu => b"> E Open      B Close",
    Mode::Reader => b"A/W Prev    D/S Next    B Close",
  };
  text(c, 10, 197, controls, WHITE);
}

fn reader_header(c: &mut Canvas, v: &View) {
  c.rect(0, 0, 256, 24, NIGHT);
  if let Some(info) = selected(v) { text(c, 8, 2, info.name().as_bytes(), WHITE); }
  text(c, 8, 13, b"Page", GOLD);
  number(c, 38, 13, v.page.number, PAPER);
  if v.prompt.editing() { text(c, 188, 13, b"EDITING", GOLD); }
  else { text(c, 188, 13, b"READ ONLY", JADE); }
  c.rect(0, 23, 256, 1, BRASS);
}

#[cfg(any(feature = "desktop", test))]
fn village_band(c: &mut Canvas, village: crate::explorer::Village, phase: usize) {
  use crate::explorer::{Place, desktop::REGISTRY};
  let stats = village.place == Place::Observatory;
  let settings = village.place == Place::Settings;
  let (grass, shade, road) = if village.bright {
    (0x70b75c, 0x498740, 0x86c6ee)
  } else {
    (0x486737, 0x355329, BRASS)
  };
  match phase {
    0..=12 => {
      let y = phase as i32 * 16;
      c.rect(0, y, 256, 16, if stats || settings { PANEL } else { grass });
      if !stats && !settings {
        for x in (0..256).step_by(16) {
          c.rect(x + y / 2 % 16, y + 5, 2, 3, JADE);
          c.rect(x + 3, y + 7, 2, 2, shade);
        }
        c.rect(120, y, 16, 16, road);
      }
    }
    13 => {
      c.rect(0, 0, 256, 20, NIGHT);
      c.rect(0, 188, 256, 20, NIGHT);
      if settings {
        text(c, 104, 6, REGISTRY[4].name.as_bytes(), GOLD);
        text(c, 104, 194, b"Q RETURN", PAPER);
      } else if stats {
        text(c, 80, 6, b"HOS", GOLD);
        text(c, 104, 6, REGISTRY[3].name.as_bytes(), GOLD);
        if village.apps {
          text(c, 8, 194, b"A COUNTERS", JADE);
          text(c, 134, 194, b"Q VILLAGE", PAPER);
        } else {
          text(c, 8, 194, b"A APPS", JADE);
          text(c, 56, 194, b"R REFRESH    Q VILLAGE", PAPER);
        }
      } else {
        text(c, 95, 6, b"HOS VILLAGE", GOLD);
        text(c, 192, 6, b"0 ACTIONS", JADE);
        if let Some(failure) = village.failure {
          text(c, 8, 194, failure.as_bytes(), ROSE);
        } else {
          text(c, 8, 194, b"WASD WALK  C SETTINGS  E ENTER  Q RETURN", PAPER);
        }
        for y in [86, 170] { c.rect(57, y, 142, 12, road); }
      }
    }
    14..=16 if settings => {
      let rows: [(&[u8], bool); 3] = [
        (b"P REMEMBER SESSION", village.remember),
        (b"T BRIGHT VILLAGE", village.bright),
        (b"I QUICK OPEN", village.quick),
      ];
      let (label, enabled) = rows[phase - 14];
      let y = 40 + (phase as i32 - 14) * 28;
      text(c, 28, y, label, PAPER);
      text(c, 204, y, if enabled { b"ON" } else { b"OFF" }, if enabled { JADE } else { GOLD });
    }
    _ if settings => {
      text(c, 28, 124, b"X CLEAR BOOKMARKS", ROSE);
      text(c, 28, 142, if village.swapped { b"Z SWAP    3 OK    1 BACK" } else { b"Z SWAP    1 OK    3 BACK" }, JADE);
      if !village.available { text(c, 104, 160, b"RAM ONLY", GOLD); }
    }
    14..=16 if stats && village.apps => {
      if phase == 14 {
        text(c, 8, 26, b"APPLICATION", GOLD);
        text(c, 92, 26, b"PHASE", GOLD);
        text(c, 176, 26, b"RESOURCES", GOLD);
      }
      for (i, spec) in REGISTRY.iter().enumerate().skip((phase - 14) * 2).take(2) {
        let y = 42 + i as i32 * 16;
        text(c, 8, y, spec.name.as_bytes(), PAPER);
        text(c, 92, y, village.phases[i].label().as_bytes(), JADE);
        text(c, 176, y, spec.resources.as_bytes(), PAPER);
      }
      if phase == 16 {
        text(c, 8, 126, b"LAUNCHES", GOLD);
        number(c, 62, 126, village.launches as usize, PAPER);
        text(c, 134, 126, b"FAILURES", GOLD);
        number(c, 188, 126, village.failures as usize, ROSE);
      }
    }
    _ if stats && village.apps => {
      // Observatory snapshots are taken outside storage and game activity.
      text(c, 8, 148, b"DISPLAY OWNER", GOLD);
      text(c, 92, 148, REGISTRY[3].name.as_bytes(), PAPER);
      if village.storage_locked {
        text(c, 8, 166, b"STORAGE LOCKED  GAME TIMER OFF", ROSE);
      } else { text(c, 8, 166, b"STORAGE FREE    GAME TIMER OFF", JADE); }
    }
    _ if stats => {
      let labels: [&[u8]; 7] = [b"CORES ONLINE", b"UPTIME SEC", b"TIMER HZ", b"64K FRAMES USED",
        b"64K FRAMES FREE", b"UART COMPLETED", b"UART BYTES"];
      for i in ((phase - 14) * 2..(phase - 13) * 2).take_while(|&i| i < labels.len()) {
        let y = 34 + i as i32 * 21;
        text(c, 14, y, labels[i], PAPER);
        number(c, 120, y, village.counters[i], JADE);
      }
    }
    _ => {
      let i = phase - 14;
      let name = REGISTRY[i].name.as_bytes();
      let x = 64 + (i as i32 % 2) * 128;
      let y = 27 + (i as i32 / 2) * 84;
      let focus = village.door == i;
      c.rect(x - 43, y + 14, 86, 45, WOOD);
      for r in 0..5 { c.rect(x - 36 - r * 3, y + r * 4, 72 + r * 6, 4, [EDGE, ROSE, PANEL, NIGHT][i]); }
      c.rect(x - 41, y + 21, 82, 14, NIGHT);
      text(c, x - name.len() as i32 * 3, y + 24, name, if focus { GOLD } else { PAPER });
      for dx in [-28, 28] {
        c.rect(x + dx - 6, y + 40, 12, 10, GOLD);
        c.rect(x + dx, y + 40, 1, 10, WOOD);
      }
      c.rect(x - 9, y + 37, 18, 22, if focus { GOLD } else { EDGE });
      c.rect(x - 7, y + 39, 14, 20, NIGHT);
      // The sprite extends six rows beyond the door onto the path.
      c.rect(x - 4, y + 59, 8, 6, road);
      if focus { c.sprite(x - 4, y + 57, 5); }

      // The wide sign fits between the two rows; only the narrow doorway
      // extends into the gap between the lower roofs. Paint it last.
      if phase == 17 {
        let focus = village.door == 4;
        for r in 0..3 { c.rect(106 - r * 4, 86 + r * 3, 44 + r * 8, 3, JADE); }
        c.rect(100, 95, 56, 16, WOOD);
        c.rect(102, 96, 52, 12, NIGHT);
        text(c, 104, 98, REGISTRY[4].name.as_bytes(), if focus { GOLD } else { PAPER });
        c.rect(120, 109, 16, 16, if focus { GOLD } else { EDGE });
        c.rect(122, 111, 12, 14, NIGHT);
        if focus { c.sprite(124, 123, 5); }
      }
    }
  }
}

#[cfg(any(feature = "desktop", test))]
fn panel_band(c: &mut Canvas, v: &View, panel: &crate::explorer::Panel, phase: usize) {
  match phase {
    0 => {
      c.rect(0, 0, 256, 16, NIGHT);
      text(c, 8, 4, panel.title.as_bytes(), GOLD);
    }
    1 => {
      c.rect(0, 16, 256, 16, PANEL);
      if matches!(v.prompt, Prompt::Name(_)) {
        let end = v.name.iter().position(|&b| b == 0).unwrap_or(v.name.len());
        text(c, 8, 20, b"Name:", JADE);
        text(c, 44, 20, &v.name[..end], WHITE);
        c.rect(44 + 6 * end as i32, 29, 5, 1, JADE);
      } else if v.prompt.editing() {
        // At page capacity the insertion point follows the last glyph.
        let lines = &v.page.lines;
        let width = lines[0].len();
        let row = (v.cursor / width).min(lines.len() - 1);
        let col = (v.cursor - row * width).min(width);
        text(c, 8, 20, &lines[row], WHITE);
        c.rect(8 + 6 * col as i32, 29, 5, 1, JADE);
      } else if !panel.keyboard {
        text(c, 8, 20, b"Choose an action", PAPER);
      }
    }
    2..=13 if panel.keyboard => {
      // Two independent half-rows per keyboard row, five keys per turn.
      let half = phase - 2;
      let left = (half % 2) as i32 * 128;
      let y = 32 + (half / 2) as i32 * 24;
      c.rect(left, y, 128, 24, NIGHT);
      for i in half * 5..half * 5 + 5 {
        let x = 9 + (i % 10) as i32 * 24;
        let focus = panel.cursor == i;
        c.rect(x, y + 2, 22, 20, if focus { GOLD } else { PANEL });
        let label = panel.label(i).as_bytes();
        text(c, x + 11 - 3 * label.len() as i32, y + 8, label, if focus { NIGHT } else { WHITE });
      }
    }
    2..=13 => {
      let i = phase - 2;
      let y = 32 + i as i32 * 12;
      c.rect(0, y, 256, 12, NIGHT);
      if i < panel.len {
        let focus = panel.cursor == i;
        if focus { c.rect(8, y, 240, 12, GOLD); }
        text(c, 14, y + 2, panel.label(i).as_bytes(), if focus { NIGHT } else { WHITE });
      }
    }
    14 => c.rect(0, 176, 256, 2, BRASS),
    15 => {
      c.rect(0, 178, 256, 10, NIGHT);
      if let Some(msg) = v.notice { text(c, 8, 179, msg.as_bytes(), ROSE); }
    }
    16 => {
      c.rect(0, 188, 256, 10, PANEL);
      text(c, 8, 189, if panel.keyboard { b"8246 Move" } else { b"8/2 Move" }, JADE);
    }
    _ => {
      let hints: &[u8] = match (panel.keyboard, panel.swapped) {
        (false, false) => b"1 OK  3 Back  0 Close",
        (false, true) => b"3 OK  1 Back  0 Close",
        (true, false) => b"1 Pick  3 Erase  5 Done  0 Hide",
        (true, true) => b"3 Pick  1 Erase  5 Done  0 Hide",
      };
      c.rect(0, 198, 256, 10, PANEL);
      text(c, 8, 199, hints, WHITE);
    }
  }
}

pub(crate) struct Renderer {
  canvas: Canvas,
  #[cfg(any(feature = "desktop", test))]
  game: Option<crate::scene::Scene>,
  current: View,
  latest: View,
  initialized: bool,
  pending: bool,
  // Each bit covers eight horizontal pixels. Composition precedes scanout.
  dirty: [u32; 208],
  phase: usize,
  scan: usize,
}

const IDLE: usize = usize::MAX;
const SCAN: usize = 18;

impl Renderer {
  pub(crate) const fn new() -> Self {
    Self {
      #[cfg(any(feature = "desktop", test))]
      game: None,
      canvas: Canvas::new(), current: View::new(), latest: View::new(),
      initialized: false, pending: false, dirty: [0; 208], phase: IDLE, scan: 0,
    }
  }

  #[cfg(any(feature = "desktop", test))]
  pub(crate) fn submit_game(&mut self, state: crate::adventure::State, playing: bool) -> bool {
    self.game.get_or_insert_with(crate::scene::Scene::new).submit(state, playing)
  }

  /// A newer request replaces only the waiting frame, never the one in flight.
  pub(crate) fn submit(&mut self, view: &View) -> bool {
    if view.len > view.entries.len() || view.selected >= view.len.max(1) { return false; }
    #[cfg(any(feature = "desktop", test))]
    if view.village.is_some_and(|v| v.door > 4) || view.panel.is_some_and(|p| !p.valid()) {
      return false;
    }
    #[cfg(any(feature = "desktop", test))]
    if self.game.take().is_some() {
      // The game may have overwritten any part of the shared canvas.
      self.initialized = false;
      self.pending = false;
      self.phase = IDLE;
    }
    if (self.initialized || self.pending) && self.latest == *view { return false; }
    self.latest = *view;
    self.pending = !self.initialized || self.current != *view;
    true
  }

  fn begin(&mut self) {
    let old = &self.current;
    let new = &self.latest;
    #[cfg(any(feature = "desktop", test))]
    if self.initialized && let (Some(from), Some(to)) = (old.panel, new.panel)
      && from.cursor != to.cursor && from.same_layout(to)
      && old.name == new.name && old.prompt == new.prompt && old.notice == new.notice
      && old.cursor == new.cursor && old.page == new.page {
      // Moving focus changes two key caps or two menu rows, not the preview.
      for i in [from.cursor, to.cursor] {
        if to.keyboard {
          let y = 34 + i / 10 * 24;
          let mask = 7 << (1 + i % 10 * 3);
          for row in &mut self.dirty[y..y + 20] { *row |= mask; }
        } else {
          let y = 32 + i * 12;
          self.dirty[y..y + 12].fill(0x7fff_fffe);
        }
      }
      self.start_frame();
      return;
    } else if old.panel.is_some() || new.panel.is_some() {
      // Panels replace the whole scene, even when the village hasn't moved.
      self.initialized = false;
    } else if self.initialized && let (Some(from), Some(to)) = (old.village, new.village)
      && from.place == crate::explorer::Place::Home && from.place == to.place
      && from.door < 4 && to.door < 4 && from.bright == to.bright && from.failure == to.failure {
      // Only the sign, door outline and player can differ. Skip the lawn.
      for door in [from.door, to.door] {
        let y = 27 + door / 2 * 84;
        let center = 8 + door % 2 * 16;
        for mask in &mut self.dirty[y + 24..y + 32] { *mask |= 1023 << (center - 5); }
        for mask in &mut self.dirty[y + 37..y + 65] { *mask |= 15 << (center - 2); }
      }
    } else if old.village.is_some() || new.village.is_some() { self.initialized = false; }
    let reader = new.mode == Mode::Reader;
    if old.quick != new.quick || old.prompt != new.prompt || old.name != new.name || old.free != new.free || old.carrying != new.carrying {
      self.dirty[184..].fill(u32::MAX);
    }
    if !self.initialized || reader != (old.mode == Mode::Reader) {
      self.dirty.fill(u32::MAX);
    } else if reader {
      if old.page.number != new.page.number || selected(old) != selected(new) || old.prompt != new.prompt {
        self.dirty[..24].fill(u32::MAX);
      }
      for i in 0..16 {
        let cursor = |v: &View| v.prompt.editing() && v.cursor / 40 == i;
        if old.page.lines[i] != new.page.lines[i] || cursor(old) || cursor(new) {
          let y = 24 + i * 10;
          self.dirty[y..y + 10].fill(u32::MAX);
        }
      }
      if old.busy != new.busy || old.notice != new.notice || old.page.more != new.page.more
        || old.page.binary != new.page.binary {
        self.dirty[184..].fill(u32::MAX);
      }
    } else {
      if old.path != new.path { self.dirty[..32].fill(u32::MAX); }
      for i in 0..30 {
        if slot(old, i) == slot(new, i) { continue; }
        let x = 20 + i % 6 * 36;
        let y = 48 + i / 6 * 22;
        // Both possible alignments of a 36px cell touch five 8px blocks.
        for mask in &mut self.dirty[y..y + 22] { *mask |= 31 << (x / 8); }
      }
      if old.selected != new.selected || old.len != new.len || selected(old) != selected(new) {
        self.dirty[158..184].fill(u32::MAX);
      }
      if old.mode != new.mode || old.busy != new.busy || old.notice != new.notice
        || (new.mode == Mode::Menu && selected(old) != selected(new)) {
        self.dirty[184..].fill(u32::MAX);
      }
    }
    self.start_frame();
  }

  fn start_frame(&mut self) {
    self.current = self.latest;
    self.initialized = true;
    self.pending = false;
    self.phase = 0;
    #[cfg(any(feature = "desktop", test))]
    if self.current.village.is_some() && self.current.panel.is_none() && self.dirty[0] == 0 { self.phase = 14; }
    self.scan = 0;
  }

  // Compose one band at a time. Never paint a neighbouring band: it may
  // already be correct on the display and omitted from this transfer.
  fn compose(&mut self) -> bool {
    let v = &self.current;
    let c = &mut self.canvas;
    let phase = self.phase;
    self.phase += 1;
    #[cfg(any(feature = "desktop", test))]
    if let Some(panel) = &v.panel {
      if self.dirty[0] == 0 {
        if !(2..=13).contains(&phase) { return false; }
        let row = phase - 2;
        if panel.keyboard {
          let half = 0xffff << (row % 2 * 16);
          if self.dirty[34 + row / 2 * 24] & half == 0 { return false; }
        } else if self.dirty[32 + row * 12] == 0 { return false; }
      }
      panel_band(c, v, panel, phase);
      return true;
    }
    #[cfg(any(feature = "desktop", test))]
    if let Some(village) = v.village {
      village_band(c, village, phase);
      return true;
    }
    if v.mode == Mode::Reader {
      if phase == 0 && self.dirty[0] == 0 { return false; }
      if phase > 0 && self.dirty[24 + (phase - 1) * 10] == 0 { return false; }
      match phase {
        0 => reader_header(c, v),
        1..=16 => {
          let y = 24 + (phase as i32 - 1) * 10;
          c.rect(0, y, 256, 10, PAPER);
          for x in [3, 252] { c.rect(x, y, 1, 10, BRASS); }
          text(c, 8, y + 1, &v.page.lines[phase - 1], NIGHT);
          if v.prompt.editing() && v.cursor / 40 == phase - 1 {
            c.rect(8 + (v.cursor % 40) as i32 * 6, y + 9, 5, 1, NIGHT);
          }
        }
        _ => footer(c, v),
      }
      return true;
    }
    match phase {
      0 if self.dirty[0] != 0 => path(c, v),
      1 if self.dirty[32] != 0 => shelves(c),
      2..=6 => {
        let row = phase - 2;
        let mask = self.dirty[48 + row * 22];
        if mask == 0 { return false; }
        if mask == u32::MAX {
          for x in [0, 236] { wall(c, x, row as i32); }
        }
        for i in row * 6..row * 6 + 6 {
          let center = 38 + i % 6 * 36;
          if mask & (1 << (center / 8)) != 0 {
            let (kind, focus) = slot(v, i);
            cell(c, i, kind, focus);
          }
        }
      }
      7 if self.dirty[158] != 0 => {
        details(c, v);
        c.rect(0, 182, 256, 2, NIGHT);
      }
      8 => {
        self.phase = SCAN;
        if self.dirty[184] == 0 { return false; }
        footer(c, v);
      }
      _ => return false,
    }
    true
  }

  /// True means schedule another turn. One composition band or at most
  /// 256 * 3 * 3 physical writes, including on the final (false) turn.
  pub(crate) fn step(&mut self, mut put: impl FnMut(usize, usize, u32)) -> bool {
    #[cfg(any(feature = "desktop", test))]
    if let Some(game) = &mut self.game { return game.step(&mut self.canvas, put); }
    if self.phase == IDLE {
      if !self.pending { return false; }
      self.begin();
    }
    while self.phase < SCAN {
      if self.compose() { return true; }
    }
    while self.scan < 208 && self.dirty[self.scan] == 0 { self.scan += 1; }
    if self.scan < 208 {
      let y = self.scan;
      let mut mask = core::mem::take(&mut self.dirty[y]);
      while mask != 0 {
        let start = mask.trailing_zeros() as usize * 8;
        mask &= mask - 1;
        for x in start..start + 8 {
          let color = self.canvas.get(x, y);
          for dy in 0..3 {
            for dx in 0..3 { put(3 * x + dx, 3 * y + dy, color); }
          }
        }
      }
      self.scan += 1;
      if self.scan < 208 { return true; }
    }
    self.phase = IDLE;
    self.pending
  }
}

fn slot(v: &View, i: usize) -> (Option<Kind>, bool) {
  let kind = if i < v.len { v.entries[i].map(|e| e.kind) } else { None };
  (kind, i == v.selected)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::fs::Path;

  const FRAME: usize = 768 * 624;

  fn room() -> View {
    let mut v = View::new();
    v.mode = Mode::Room;
    v.busy = false;
    v.notice = None;
    v.path = Path::parse("/").unwrap();
    v.len = 30;
    v.selected = 0;
    for (i, entry) in v.entries.iter_mut().enumerate() {
      let kind = [Kind::Directory, Kind::File, Kind::ReadOnly][i % 3];
      *entry = Some(Info::fixture("Book_01.txt", kind, if i % 3 == 0 { 0 } else { 8192 }));
    }
    v
  }

  fn drain(r: &mut Renderer, mut put: impl FnMut(usize, usize, u32)) -> (usize, usize) {
    let mut total = 0;
    for turn in 1..=226 {
      let mut writes = 0;
      let more = r.step(|x, y, color| {
        assert!(x < 768 && y < 624 && color <= 0xffffff);
        writes += 1;
        put(x, y, color);
      });
      assert!(writes <= 2304);
      total += writes;
      if !more { return (turn, total); }
    }
    panic!("single snapshot exceeded composition + scan budget");
  }

  fn render(r: &mut Renderer, v: &View) -> (usize, usize) {
    assert!(r.submit(v));
    drain(r, |_, _, _| {})
  }

  fn check_text(c: &Canvas, x: usize, y: usize, s: &[u8], ink: u32) {
    for (i, ch) in s.iter().enumerate() {
      for dx in 0..6 {
        let bits = FONT[(ch - 32) as usize].get(dx).copied().unwrap_or(0);
        for dy in 0..8 {
          assert_eq!(c.get(x + 6 * i + dx, y + dy) == ink, bits & (1 << dy) != 0,
            "glyph {ch} at {i}, {dx}:{dy}");
        }
      }
    }
  }

  #[test]
  fn controller_focus_moves_transfer_only_changed_caps_or_rows() {
    use crate::explorer::{Panel, Village};
    let mut r = Renderer::new();
    let mut v = View::new();
    let mut frame = vec![0; FRAME];
    for mut p in [Panel::keyboard(false), Panel::menu(Village::START, &v)] {
      if p.keyboard { v.mode = Mode::Reader; v.prompt = Prompt::Edit; }
      else { v = View::new(); }
      for i in 0..p.len {
        p.cursor = i;
        v.panel = Some(p);
        assert!(r.submit(&v));
        let (_, writes) = drain(&mut r, |x, y, c| frame[y * 768 + x] = c);
        assert_eq!(writes, if i == 0 { FRAME } else if p.keyboard { 8640 } else { 51840 });
        if i % 5 == 0 || i == p.len - 1 {
          let mut fresh = Renderer::new();
          assert!(fresh.submit(&v));
          drain(&mut fresh, |x, y, c| assert_eq!(frame[y * 768 + x], c));
        }
      }
      p.cursor = p.len;
      v.panel = Some(p);
      assert!(!r.submit(&v));
      p.cursor = 0;
      for invalid in [0, 13, usize::MAX] {
        p.len = invalid;
        v.panel = Some(p);
        assert!(!r.submit(&v));
      }
      assert!(!r.step(|_, _, _| panic!("rejected panel woke renderer")));
    }
  }

  #[test]
  fn menu_replaces_village_and_restores_it_without_a_door_change() {
    use crate::explorer::{Panel, Village};
    let mut r = Renderer::new();
    let mut v = View::new();
    v.village = Some(Village::START);
    render(&mut r, &v);
    let mut menu = Panel::menu(Village::START, &v);
    v.panel = Some(menu);
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 8, 4, b"Village", GOLD);
    check_text(&r.canvas, 14, 34, b"Enter Library", NIGHT);
    assert_eq!(r.canvas.get(8, 32), GOLD);
    check_text(&r.canvas, 8, 189, b"8/2 Move", JADE);
    check_text(&r.canvas, 8, 199, b"1 OK  3 Back  0 Close", WHITE);
    menu.swapped = true;
    menu.cursor = menu.len - 1;
    v.panel = Some(menu);
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 8, 199, b"3 OK  1 Back  0 Close", WHITE);
    for i in 0..12 {
      let y = 32 + i * 12;
      let focus = i == menu.cursor;
      assert_eq!(r.canvas.get(8, y), if focus { GOLD } else { NIGHT });
      if i < menu.len {
        check_text(&r.canvas, 14, y + 2, menu.label(i).as_bytes(), if focus { NIGHT } else { WHITE });
      }
    }
    v.panel = None;
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 95, 6, b"HOS VILLAGE", GOLD);
  }

  #[test]
  fn keyboard_grid_name_errors_and_end_of_draft_are_bounded() {
    use crate::explorer::Panel;
    let mut r = Renderer::new();
    let mut v = room();
    v.prompt = Prompt::Name(crate::fs::Change::Create(Kind::File));
    v.name = *b"01234567890123456789";
    v.notice = Some("Invalid name");
    v.panel = Some(Panel::keyboard(false));
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 8, 4, b"Keyboard", GOLD);
    check_text(&r.canvas, 44, 20, &v.name, WHITE);
    assert_eq!(r.canvas.get(164, 29), JADE);
    check_text(&r.canvas, 17, 40, b"a", NIGHT);
    check_text(&r.canvas, 8, 179, b"Invalid name", ROSE);
    check_text(&r.canvas, 8, 189, b"8246 Move", JADE);
    check_text(&r.canvas, 8, 199, b"1 Pick  3 Erase  5 Done  0 Hide", WHITE);

    let mut keys = Panel::keyboard(true);
    keys.cursor = 59;
    keys.upper = true;
    v.panel = Some(keys);
    v.notice = None;
    v.mode = Mode::Reader;
    v.prompt = Prompt::Edit;
    v.page.lines[15][36..].copy_from_slice(b"tail");
    for cursor in [639, 640, usize::MAX] {
      v.cursor = cursor;
      assert_eq!(render(&mut r, &v), (226, FRAME));
      check_text(&r.canvas, 224, 20, b"tail", WHITE);
      assert_eq!(r.canvas.get(if cursor == 639 { 242 } else { 248 }, 29), JADE);
    }
    for i in 0..60 {
      let x = 9 + i % 10 * 24;
      let y = 32 + i / 10 * 24;
      let label = keys.label(i).as_bytes();
      assert!(label.len() <= 3);
      assert_eq!(r.canvas.get(x, y + 2), if i == 59 { GOLD } else { PANEL });
      check_text(&r.canvas, x + 11 - 3 * label.len(), y + 8, label, if i == 59 { NIGHT } else { WHITE });
    }
    for y in 178..188 {
      assert!((0..256).all(|x| r.canvas.get(x, y) == NIGHT));
    }
    check_text(&r.canvas, 8, 199, b"3 Pick  1 Erase  5 Done  0 Hide", WHITE);
    v.panel = None;
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 224, 175, b"tail", NIGHT);
  }

  #[test]
  fn stress_panels_and_game_repaint_the_shared_canvas_after_interruptions() {
    use crate::{adventure::State, explorer::{Panel, Village}};
    let mut r = Renderer::new();
    let mut v = room();
    let menu = Panel::menu(Village::START, &v);
    for turns in [1, 18, 120, 234] {
      v.panel = Some(menu);
      assert!(r.submit(&v));
      for _ in 0..turns.min(226) {
        let mut writes = 0;
        r.step(|_, _, _| writes += 1);
        assert!(writes <= 2304);
      }
      assert!(r.submit_game(State::INITIAL, false));
      let mut total = 0;
      for _ in 0..turns {
        let mut writes = 0;
        let more = r.step(|_, _, _| writes += 1);
        assert!(writes <= 2304);
        total += writes;
        if !more { break; }
      }
      if turns == 234 { assert_eq!(total, FRAME); }
      v.panel = Some(Panel::keyboard(false));
      assert_eq!(render(&mut r, &v), (226, FRAME));
      check_text(&r.canvas, 8, 4, b"Keyboard", GOLD);
      assert!(!r.submit(&v));
      assert!(!r.step(|_, _, _| panic!("idle panel write")));
      v.panel = None;
      assert_eq!(render(&mut r, &v).1, FRAME);
    }
  }

  #[test]
  fn village_walk_scanout_matches_full_repaint_on_every_route() {
    use crate::explorer::Village;
    let mut r = Renderer::new();
    let mut frame = vec![0; FRAME];
    for bright in [false, true] {
      let mut previous = None;
      for door in [0, 1, 3, 2, 0, 3, 1, 2, 3, 0, 4, 1, 4, 2, 4, 3, 4, 0] {
        let mut v = View::new();
        v.village = Some(Village { door, bright, ..Village::START });
        assert!(r.submit(&v));
        let (_, writes) = drain(&mut r, |x, y, color| frame[768 * y + x] = color);
        let full = previous.is_none() || previous == Some(4) || door == 4;
        assert_eq!(writes, if full { FRAME } else { 27_648 });
        previous = Some(door);
        let mut fresh = Renderer::new();
        assert!(fresh.submit(&v));
        drain(&mut fresh, |x, y, color| assert_eq!(frame[768 * y + x], color));
        assert!(!r.submit(&v));
        v.village = Some(Village { door: 5, ..Village::START });
        assert!(!r.submit(&v));
        assert!(!r.step(|_, _, _| panic!("invalid door scheduled a frame")));
      }
    }
  }

  #[test]
  fn launch_diagnostics_replace_and_restore_the_entire_home_footer() {
    use crate::explorer::Village;
    let mut r = Renderer::new();
    let mut v = View::new();
    v.village = Some(Village::START);
    let mut home = vec![0; FRAME];
    assert!(r.submit(&v));
    assert_eq!(drain(&mut r, |x, y, color| home[y * 768 + x] = color), (226, FRAME));
    for failure in ["LAUNCH FAILED: STORAGE UNAVAILABLE", "BUSY"] {
      v.village = Some(Village { failure: Some(failure), ..Village::START });
      assert_eq!(render(&mut r, &v), (226, FRAME));
      check_text(&r.canvas, 8, 194, failure.as_bytes(), ROSE);
      for y in 188..208 {
        for x in 0..256 {
          let pixel = r.canvas.get(x, y);
          if x >= 8 + failure.len() * 6 { assert_eq!(pixel, NIGHT); }
          assert!(matches!(pixel, NIGHT | ROSE));
        }
      }
      assert!(!r.submit(&v));
    }
    v.village = Some(Village::START);
    assert!(r.submit(&v));
    assert_eq!(drain(&mut r, |x, y, color| assert_eq!(color, home[y * 768 + x])), (226, FRAME));
  }

  #[test]
  fn observatory_pages_track_lifecycle_snapshots_within_one_frame() {
    use crate::explorer::{Place, Village, desktop::{Phase, REGISTRY}};
    let mut r = Renderer::new();
    let mut v = View::new();
    let mut obs = Village { place: Place::Observatory, door: 3, ..Village::START };
    let phases = [Phase::Ready, Phase::Starting, Phase::Active, Phase::Suspended,
      Phase::Stopping, Phase::Failed, Phase::Unavailable];
    for turn in 0..=phases.len() {
      obs.apps = false;
      v.village = Some(obs);
      assert_eq!(render(&mut r, &v), (226, FRAME));
      check_text(&r.canvas, 8, 194, b"A APPS", JADE);
      // Logical coordinates of the three 3x boot-test samples.
      for (x, y, ink) in [(80, 6, GOLD), (14, 160, PAPER), (56, 194, PAPER)] {
        assert_eq!(r.canvas.get(x, y), ink);
      }
      if turn == phases.len() { break; }
      obs.apps = true;
      obs.phases = core::array::from_fn(|i| phases[(turn + i) % phases.len()]);
      obs.launches = u32::MAX;
      obs.failures = u32::MAX;
      v.village = Some(obs);
      assert_eq!(render(&mut r, &v), (226, FRAME));
      for (i, spec) in REGISTRY.iter().enumerate() {
        let y = 42 + i * 16;
        let label = obs.phases[i].label();
        assert!(label.len() <= 11 && spec.resources.len() <= 10);
        check_text(&r.canvas, 8, y, spec.name.as_bytes(), PAPER);
        check_text(&r.canvas, 92, y, label.as_bytes(), JADE);
        check_text(&r.canvas, 176, y, spec.resources.as_bytes(), PAPER);
      }
      check_text(&r.canvas, 62, 126, b"4294967295", PAPER);
      check_text(&r.canvas, 188, 126, b"4294967295", ROSE);
      check_text(&r.canvas, 92, 148, b"OBSERVATORY", PAPER);
      check_text(&r.canvas, 8, 166, b"STORAGE FREE    GAME TIMER OFF", JADE);
      check_text(&r.canvas, 8, 194, b"A COUNTERS", JADE);
      obs.launches = 1;
      obs.failures = 0;
      obs.storage_locked = true;
      v.village = Some(obs);
      assert_eq!(render(&mut r, &v), (226, FRAME));
      check_text(&r.canvas, 62, 126, b"1         ", PAPER);
      check_text(&r.canvas, 188, 126, b"0         ", ROSE);
      check_text(&r.canvas, 8, 166, b"STORAGE LOCKED  GAME TIMER OFF", ROSE);
      obs.storage_locked = false;
      assert!(!r.submit(&v));
      assert!(!r.step(|_, _, _| panic!("idle Observatory write")));
    }
  }

  #[test]
  fn settings_hut_focus_player_and_village_palette() {
    use crate::explorer::Village;
    let mut r = Renderer::new();
    let mut v = View::new();
    v.village = Some(Village::START);
    render(&mut r, &v);
    check_text(&r.canvas, 8, 194, b"WASD WALK  C SETTINGS  E ENTER  Q RETURN", PAPER);
    check_text(&r.canvas, 104, 98, b"SETTINGS", PAPER);
    assert_eq!(r.canvas.get(120, 109), EDGE);
    assert_eq!(r.canvas.get(8, 32), 0x486737);
    assert_eq!(r.canvas.get(128, 32), BRASS);
    let mut player = Canvas::new();
    player.rect(0, 0, 8, 2, NIGHT);
    player.rect(0, 2, 8, 6, BRASS);
    player.sprite(0, 0, 5);
    v.village = Some(Village { door: 4, ..Village::START });
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 104, 98, b"SETTINGS", GOLD);
    assert_eq!(r.canvas.get(120, 109), GOLD);
    for y in 0..8 {
      for x in 0..8 {
        assert_eq!(r.canvas.get(124 + x, 123 + y), player.get(x, y));
      }
    }
    v.village = Some(Village { door: 4, bright: true, ..Village::START });
    assert_eq!(render(&mut r, &v).1, FRAME);
    assert_eq!(r.canvas.get(8, 32), 0x70b75c);
    assert_eq!(r.canvas.get(128, 32), 0x86c6ee);
  }

  #[test]
  fn settings_values_and_ram_only_status_follow_each_snapshot() {
    use crate::explorer::{Place, Village};
    let mut r = Renderer::new();
    let mut v = View::new();
    let start = Village { place: Place::Settings, door: 4, ..Village::START };
    assert!(!start.remember && !start.bright && !start.quick && start.available);
    for village in [
      start,
      Village { remember: true, quick: true, available: false, ..start },
      Village { bright: true, ..start },
      start,
    ] {
      v.village = Some(village);
      assert_eq!(render(&mut r, &v), (226, FRAME));
      check_text(&r.canvas, 104, 6, b"SETTINGS", GOLD);
      check_text(&r.canvas, 28, 40, b"P REMEMBER SESSION", PAPER);
      check_text(&r.canvas, 28, 68, b"T BRIGHT VILLAGE", PAPER);
      check_text(&r.canvas, 28, 96, b"I QUICK OPEN", PAPER);
      check_text(&r.canvas, 28, 124, b"X CLEAR BOOKMARKS", ROSE);
      check_text(&r.canvas, 104, 194, b"Q RETURN", PAPER);
      for (y, on) in [(40, village.remember), (68, village.bright), (96, village.quick)] {
        if on {
          check_text(&r.canvas, 204, y, b"ON", JADE);
          for dy in 0..8 {
            for x in 216..222 { assert_eq!(r.canvas.get(x, y + dy), PANEL); }
          }
        } else {
          check_text(&r.canvas, 204, y, b"OFF", GOLD);
        }
      }
      if village.available {
        for y in 160..168 {
          for x in 104..152 { assert_eq!(r.canvas.get(x, y), PANEL); }
        }
      } else {
        check_text(&r.canvas, 104, 160, b"RAM ONLY", GOLD);
      }
    }
  }

  #[test]
  fn desktop_shared_canvas_invalidates_abandoned_frames_and_sleeps() {
    use crate::{adventure::State, explorer::{Place, Village}};
    let mut r = Renderer::new();
    let mut v = View::new();
    v.village = Some(Village::START);
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 95, 6, b"HOS VILLAGE", GOLD);
    for turns in [0, 1, 25, 100, 232, 234] {
      assert!(r.submit_game(State::INITIAL, false));
      for _ in 0..turns {
        let mut writes = 0;
        r.step(|_, _, _| writes += 1);
        assert!(writes <= 2304);
      }
      assert_eq!(render(&mut r, &v), (226, FRAME));
      assert_eq!(r.canvas.get(255, 207), NIGHT);
      assert!(!r.step(|_, _, _| panic!("idle write")));
    }
    v.village = Some(Village {
      place: Place::Observatory, counters: [usize::MAX; 7], door: 3, ..Village::START
    });
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 14, 160, b"UART BYTES", PAPER);
    assert_eq!(render(&mut r, &room()).1, FRAME);
  }

  #[test]
  fn printable_ascii_is_unique_with_baseline_descenders_and_safe_fallback() {
    let mut c = Canvas::new();
    assert_eq!(FONT[0], [0; 5]);
    for (i, glyph) in FONT.iter().enumerate() {
      assert!(!FONT[..i].contains(glyph));
      let ch = [32 + i as u8];
      c.rect(0, 0, 6, 8, NIGHT);
      text(&mut c, 0, 0, &ch, WHITE);
      check_text(&c, 0, 0, &ch, WHITE);
    }
    text(&mut c, 8, 0, &[0, 31, 127, 255], GOLD);
    check_text(&c, 8, 0, b"????", GOLD);
    assert_eq!(FONT[(b'_' - 32) as usize], [128; 5]);
    assert_eq!(FONT[(b'|' - 32) as usize], [0, 0, 127, 0, 0]);
  }

  #[test]
  fn integration_full_room_scales_exactly_and_identifies_objects() {
    let mut r = Renderer::new();
    let v = room();
    assert!(r.submit(&v));
    let mut n = 0;
    let mut frame = vec![0; FRAME];
    let result = drain(&mut r, |x, y, color| {
      assert_eq!((x, y), ((n / 9 % 256) * 3 + n % 3, n / 2304 * 3 + n / 3 % 3));
      frame[y * 768 + x] = color;
      n += 1;
    });
    assert_eq!(result, (217, FRAME));
    for (p, color) in frame.iter().enumerate() {
      assert_eq!(*color, r.canvas.get(p % 768 / 3, p / 2304));
    }
    for (x, y, ink) in [(0, 0, BRASS), (16, 39, WHITE), (28, 49, GOLD),
      (27, 57, 0x70b5ff), (42, 54, JADE), (74, 55, GOLD), (110, 55, ROSE)] {
      assert_eq!(r.canvas.get(x, y), ink, "{x},{y}");
    }
    check_text(&r.canvas, 8, 161, b"Book_01.txt", WHITE);
    check_text(&r.canvas, 8, 172, b"Directory", JADE);
    check_text(&r.canvas, 206, 161, b"1", WHITE);
    check_text(&r.canvas, 218, 161, b"30", WHITE);
  }

  #[test]
  fn longest_path_metadata_empty_directory_and_context_actions() {
    let mut r = Renderer::new();
    let mut v = room();
    let s = "/abcdefghijklmnopqrst/ABCDEFGHIJKLMNOPQRST/12345678901234567890/12345678901234567890/Last-0.txt";
    assert_eq!(s.len(), 95);
    v.path = Path::parse(s).unwrap();
    v.mode = Mode::Menu;
    render(&mut r, &v);
    for (x, y, range) in [(44, 2, 0..34), (8, 12, 34..74), (8, 22, 74..95)] {
      check_text(&r.canvas, x, y, &s.as_bytes()[range], WHITE);
    }
    check_text(&r.canvas, 10, 197, b"> E Enter     B Close", WHITE);
    v.selected = 29;
    v.entries[29] = Some(Info::fixture("Abc-0123456789_X.txt", Kind::ReadOnly, 8192));
    render(&mut r, &v);
    check_text(&r.canvas, 8, 161, b"Abc-0123456789_X.txt", WHITE);
    check_text(&r.canvas, 8, 172, b"Sealed file", ROSE);
    check_text(&r.canvas, 86, 172, b"8192 bytes", PAPER);
    check_text(&r.canvas, 10, 197, b"> E Open      B Close", WHITE);
    v.mode = Mode::Room;
    v.len = 0;
    v.selected = 0;
    render(&mut r, &v);
    check_text(&r.canvas, 8, 161, b"Empty directory", PAPER);
    assert_eq!(r.canvas.get(27, 57), 0x70b5ff);
    assert_ne!(r.canvas.get(42, 54), JADE);
  }

  #[test]
  fn reader_all_rows_last_column_and_page_erasure() {
    let mut v = room();
    v.selected = 1;
    v.mode = Mode::Reader;
    v.page.number = 512;
    v.page.more = true;
    v.page.binary = false;
    for (i, ch) in v.page.lines.iter_mut().flatten().enumerate() { *ch = 32 + (i % 95) as u8; }
    let mut r = Renderer::new();
    assert_eq!(render(&mut r, &v), (226, FRAME));
    check_text(&r.canvas, 38, 13, b"512", PAPER);
    for (i, line) in v.page.lines.iter().enumerate() {
      check_text(&r.canvas, 8, 25 + 10 * i, line, NIGHT);
    }
    check_text(&r.canvas, 8, 187, b"More pages >", JADE);
    v.page.lines[15].fill(b' ');
    assert_eq!(render(&mut r, &v).1, 10 * 2304);
    check_text(&r.canvas, 8, 175, &[b' '; 40], NIGHT);
    v.page.more = false;
    render(&mut r, &v);
    check_text(&r.canvas, 8, 187, b"End of file", GOLD);
    v.page.binary = true;
    render(&mut r, &v);
    check_text(&r.canvas, 8, 187, b"Binary data", ROSE);
  }

  #[test]
  fn diagnostics_reject_invalid_indices_and_show_loading_and_errors() {
    let mut r = Renderer::new();
    let mut v = room();
    v.len = usize::MAX;
    assert!(!r.submit(&v));
    v.len = 0;
    v.selected = 1;
    assert!(!r.submit(&v));
    v.len = 1;
    assert!(!r.submit(&v));
    assert!(!r.step(|_, _, _| panic!()));
    v.selected = 0;
    v.busy = true;
    render(&mut r, &v);
    check_text(&r.canvas, 8, 187, b"Loading...", GOLD);
    let error = "I/O error: 0123456789abcd";
    v.busy = false;
    v.notice = Some(error);
    assert_eq!(render(&mut r, &v).1, 24 * 2304);
    check_text(&r.canvas, 8, 187, error.as_bytes(), ROSE);
    v.notice = None;
    render(&mut r, &v);
    check_text(&r.canvas, 8, 187, b"HOSFS  /  Read only", JADE);
  }

  #[test]
  fn performance_static_storage_move_and_idle_budgets() {
    static COLD: Renderer = Renderer::new();
    assert!(core::mem::size_of_val(&COLD) <= 216 * 1024);
    let mut r = Renderer::new();
    let mut v = room();
    render(&mut r, &v);
    v.selected = 29;
    let (turns, writes) = render(&mut r, &v);
    assert_eq!(writes, (40 * 22 * 2 + 256 * 26) * 9);
    assert!(turns <= 74);
    for _ in 0..1000 {
      assert!(!r.submit(&v));
      assert!(!r.step(|_, _, _| panic!()));
    }
  }

  #[test]
  fn workshop_name_capacity_and_cursor_updates_are_bounded() {
    let mut r = Renderer::new();
    let mut v = room();
    v.free = Some(63_488);
    render(&mut r, &v);
    check_text(&r.canvas, 86, 187, b"63488", GOLD);
    v.prompt = Prompt::Name(crate::fs::Change::Create(Kind::File));
    v.name = *b"01234567890123456789";
    assert_eq!(render(&mut r, &v).1, 24 * 2304);
    check_text(&r.canvas, 72, 187, &v.name, WHITE);
    v.mode = Mode::Reader;
    v.prompt = Prompt::Edit;
    render(&mut r, &v);
    assert_eq!(r.canvas.get(8, 33), NIGHT);
    v.cursor = 639;
    assert_eq!(render(&mut r, &v).1, 20 * 2304);
    assert_eq!(r.canvas.get(8, 33), PAPER);
    assert_eq!(r.canvas.get(242, 183), NIGHT);
    assert!(!r.step(|_, _, _| panic!()));
  }

  #[test]
  fn stress_mid_frame_submissions_never_tear_or_queue_obsolete_frames() {
    let mut r = Renderer::new();
    let first = room();
    let mut v = first;
    assert!(r.submit(&first));
    let mut total = 0;
    for turn in 0..217 {
      assert!(r.step(|_, _, _| total += 1));
      assert_eq!(r.current, first);
      for i in 0..10 {
        v.selected = (turn * 10 + i) % 30;
        v.mode = if i % 2 == 0 { Mode::Reader } else { Mode::Menu };
        assert!(r.submit(&v));
      }
    }
    assert_eq!(total, FRAME);
    assert!(drain(&mut r, |_, _, _| {}).1 < FRAME);
    assert_eq!(r.current, v);
    assert!(r.submit(&first));
    assert!(r.submit(&v));
    assert!(!r.step(|_, _, _| panic!()));
  }

  #[test]
  fn stress_incremental_display_matches_fresh_paint_across_all_slots_and_modes() {
    let mut v = room();
    let mut r = Renderer::new();
    let mut display = vec![0; 256 * 208];
    for n in 0..90 {
      v.selected = (n * 7) % 30;
      v.mode = match n % 15 { 3 | 4 => Mode::Menu, 5 | 6 => Mode::Reader, _ => Mode::Room };
      v.page.lines[n % 16][n % 40] = b'Z';
      v.notice = if n % 4 == 0 { Some("Disk offline") } else { None };
      v.path = Path::parse(if n % 7 == 0 { "/A/B" } else { "/" }).unwrap();
      v.entries[n % 30] = Some(Info::fixture("A", Kind::File, n));
      assert!(r.submit(&v));
      drain(&mut r, |x, y, color| display[y / 3 * 256 + x / 3] = color);
      let mut fresh = Renderer::new();
      assert!(fresh.submit(&v));
      fresh.begin();
      while fresh.phase < SCAN { fresh.compose(); }
      for (p, actual) in display.iter().enumerate() {
        assert_eq!(*actual, fresh.canvas.get(p % 256, p / 256), "frame {n} pixel {p}");
      }
    }
  }
}
