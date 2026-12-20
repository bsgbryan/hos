// SPDX-License-Identifier: MIT OR Apache-2.0

//! Heap-free HOSFS v2 viewer. Prefer static storage for the foreground reader.

const LIMIT: usize = crate::fs::MAX_FILE;
const WIDTH: usize = 40;
const ROWS: usize = 16;
const HEX_BYTES: usize = 8;

/// A printable, space-padded snapshot independent of the reader.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Page {
  pub lines: [[u8; WIDTH]; ROWS],
  /// One-based, including for an empty file.
  pub number: usize,
  pub more: bool,
  pub binary: bool,
}

impl Page {
  pub const EMPTY: Self = Self {
    lines: [[b' '; WIDTH]; ROWS],
    number: 1,
    more: false,
    binary: false,
  };
}

pub struct Reader {
  data: [u8; LIMIT],
  // Every non-final page consumes at least one byte per row. Record starts
  // lazily so even stepping back from page 512 only renders one page.
  starts: [u16; LIMIT / ROWS],
  index: usize,
  end: usize,
  len: usize,
  binary: bool,
}

impl Reader {
  pub const fn new() -> Self {
    Self {
      data: [0; LIMIT],
      starts: [0; LIMIT / ROWS],
      index: 0,
      end: 0,
      len: 0,
      binary: false,
    }
  }

  /// Copy and classify the whole file. Oversize input leaves navigation intact.
  pub fn open(&mut self, data: &[u8]) -> Result<Page, &'static str> {
    if data.len() > LIMIT {
      return Err("file exceeds 8192 bytes");
    }
    self.data[..data.len()].copy_from_slice(data);
    self.len = data.len();
    self.binary = data.iter().enumerate().any(|(i, byte)| match byte {
      b' '..=b'~' | b'\t' | b'\n' => false,
      b'\r' => data.get(i + 1) != Some(&b'\n'),
      _ => true,
    });
    self.index = 0;
    Ok(self.render())
  }

  pub fn bytes(&self) -> &[u8] { &self.data[..self.len] }

  // While editing, end is the insertion point rather than a page boundary.
  // The browser closes the reader on save/discard, so old page offsets are
  // never consulted after an edit. Treat existing CRLF pairs as one key.
  pub fn edit(&mut self, key: char) -> Result<(Page, usize), &'static str> {
    if self.binary { return Err("Binary preview only"); }
    let previous = self.end.saturating_sub(if self.data[..self.end].ends_with(b"\r\n") { 2 } else { 1 });
    match key {
      '\x01' => self.end = 0,
      '\x05' => self.end = self.len,
      '\x02' => self.end = previous,
      '\x06' if self.end < self.len => self.end += if self.data[self.end] == b'\r' { 2 } else { 1 },
      '\x08' | '\x7f' => {
        self.data.copy_within(self.end..self.len, previous);
        self.len -= self.end - previous;
        self.end = previous;
      }
      ' '..='~' | '\t' | '\r' | '\n' => {
        if self.len == LIMIT { return Err("File full (8192 bytes)"); }
        self.data.copy_within(self.end..self.len, self.end + 1);
        self.data[self.end] = if key == '\r' { b'\n' } else { key as u8 };
        self.end += 1;
        self.len += 1;
      }
      _ => {}
    }
    // Find the page containing the cursor in one bounded pass (<= 8 KiB).
    let mut page = Page { number: 1, ..Page::EMPTY };
    let mut row = 0;
    let mut col = 0;
    let mut cursor = None;
    for (i, &byte) in self.bytes().iter().enumerate() {
      if i == self.end { cursor = Some(row * WIDTH + col); }
      match byte {
        b'\r' => continue,
        b'\n' => col = WIDTH,
        b'\t' => col += 4 - col % 4,
        _ => { page.lines[row][col] = byte; col += 1; }
      }
      if col == WIDTH {
        col = 0;
        row += 1;
        if row == ROWS {
          if let Some(at) = cursor { return Ok((page, at)); }
          page = Page { number: page.number + 1, ..Page::EMPTY };
          row = 0;
        }
      }
    }
    Ok((page, cursor.unwrap_or(row * WIDTH + col)))
  }

  /// Stay on the last page at EOF.
  pub fn next(&mut self) -> Page {
    if self.end < self.len {
      self.index += 1;
      self.starts[self.index] = self.end as u16;
    }
    self.render()
  }

  /// Stay on page one at the beginning.
  pub fn previous(&mut self) -> Page {
    self.index = self.index.saturating_sub(1);
    self.render()
  }

  fn render(&mut self) -> Page {
    let mut page = Page {
      number: self.index + 1,
      binary: self.binary,
      ..Page::EMPTY
    };
    let mut pos = self.starts[self.index] as usize;
    for line in &mut page.lines {
      if pos == self.len {
        break;
      }
      let rest = &self.data[pos..self.len];
      pos += if self.binary {
        hex_line(line, pos, rest)
      } else {
        text_line(line, rest)
      };
    }
    self.end = pos;
    page.more = pos < self.len;
    page
  }
}

// Input has already been classified. Four-column tab stops divide WIDTH,
// so a tab never needs continuation state across rows or pages.
fn text_line(line: &mut [u8; WIDTH], data: &[u8]) -> usize {
  let mut col = 0;
  let mut used = 0;
  while col < WIDTH && used < data.len() {
    match data[used] {
      b'\r' | b'\n' => break,
      b'\t' => col += 4 - col % 4,
      byte => {
        line[col] = byte;
        col += 1;
      }
    }
    used += 1;
  }
  // A terminator immediately after column 40 belongs to this row too.
  used
    + match data.get(used) {
      Some(b'\r') => 2,
      Some(b'\n') => 1,
      _ => 0,
    }
}

fn hex_line(line: &mut [u8; WIDTH], offset: usize, data: &[u8]) -> usize {
  const HEX: &[u8; 16] = b"0123456789ABCDEF";
  for (i, digit) in line[..4].iter_mut().enumerate() {
    *digit = HEX[(offset >> (12 - i * 4)) & 15];
  }
  line[4] = b':';
  let count = data.len().min(HEX_BYTES);
  for (i, &byte) in data[..count].iter().enumerate() {
    line[6 + i * 3] = HEX[(byte >> 4) as usize];
    line[7 + i * 3] = HEX[(byte & 15) as usize];
    line[31 + i] = if byte.is_ascii_graphic() || byte == b' ' {
      byte
    } else {
      b'.'
    };
  }
  count
}

#[cfg(test)]
mod tests {
  extern crate std;

  use super::*;
  use core::{hint::black_box, mem::size_of};
  use std::time::Instant;

  fn row(page: &Page, index: usize, expected: &[u8]) {
    let (content, padding) = page.lines[index].split_at(expected.len());
    assert_eq!(content, expected);
    assert!(padding.iter().all(|&ch| ch == b' '));
  }

  #[test]
  fn unit_empty_is_always_page_one() {
    const INITIAL: Reader = Reader::new();
    let mut r = INITIAL;
    assert_eq!(r.next(), Page::EMPTY);
    assert_eq!(r.previous(), Page::EMPTY);
    r.open(&[0; LIMIT]).unwrap();
    r.next();
    assert_eq!(r.open(b""), Ok(Page::EMPTY));
    assert_eq!(r.next(), Page::EMPTY);
    assert_eq!(r.previous(), Page::EMPTY);
  }

  #[test]
  fn unit_case_punctuation_tabs_blank_lines_and_wrap() {
    let mut r = Reader::new();
    let p = r
      .open(b"aZ!?\t~\r\n\n\t\tX\tY\n1234567890123456789012345678901234567890!\n")
      .unwrap();
    assert!(!p.binary && !p.more);
    row(&p, 0, b"aZ!?    ~");
    row(&p, 1, b"");
    row(&p, 2, b"        X   Y");
    row(&p, 3, b"1234567890123456789012345678901234567890");
    row(&p, 4, b"!");
    assert_eq!(p.lines[5..], Page::EMPTY.lines[5..]);
    let mut data = [b'x'; 42];
    data[39..].copy_from_slice(b"\t\nZ");
    let p = r.open(&data).unwrap();
    row(&p, 0, &[b'x'; 39]);
    row(&p, 1, b"Z");
  }

  #[test]
  fn unit_hex_layout_and_partial_row() {
    let p = Reader::new().open(b"\x00A\x1b~\x7f\x80\xff B").unwrap();
    assert!(p.binary && !p.more);
    row(&p, 0, b"0000: 00 41 1B 7E 7F 80 FF 20  .A.~... ");
    row(&p, 1, b"0008: 42                       B");
    assert_eq!(p.lines[2..], Page::EMPTY.lines[2..]);
  }

  #[test]
  fn integration_snapshot_exact_boundaries_and_reopen() {
    let mut r = Reader::new();
    let mut data = [b'a'; 16 * 42 + 1];
    for chunk in data.as_chunks_mut::<42>().0 {
      chunk[40..].copy_from_slice(b"\r\n");
    }
    data[672] = b'Z';
    let exact = r.open(&data[..672]).unwrap();
    assert_eq!(exact.lines, [[b'a'; 40]; 16]);
    assert!(!exact.more);
    assert_eq!(r.next(), exact);
    let first = r.open(&data).unwrap();
    data.fill(0);
    assert_eq!(first, Page { more: true, ..exact });
    let last = r.next();
    row(&last, 0, b"Z");
    assert_eq!((last.number, last.more, last.binary), (2, false, false));
    assert_eq!(r.next(), last);
    assert_eq!(r.previous(), first);
    assert_eq!(r.previous(), first);
    assert_eq!(r.next(), last);
    let tiny = r.open(b"ok").unwrap();
    row(&tiny, 0, b"ok");
    assert_eq!(r.next(), tiny);
    assert_eq!(tiny.number, 1);
  }

  #[test]
  fn diagnostics_oversize_is_atomic_and_recoverable() {
    let mut r = Reader::new();
    let first = r.open(&[b'x'; LIMIT]).unwrap();
    let second = r.next();
    assert_eq!(r.open(&[0; LIMIT + 1]), Err("file exceeds 8192 bytes"));
    assert_eq!(r.next().number, 3);
    assert_eq!(r.previous(), second);
    assert_eq!(r.previous(), first);
    assert!(r.open(&[0; LIMIT]).unwrap().binary);
  }

  #[test]
  fn diagnostics_classifies_every_byte_and_late_nontext() {
    let mut r = Reader::new();
    for byte in 0..=255 {
      let p = r.open(&[byte]).unwrap();
      let text = (32..=126).contains(&byte) || byte == 9 || byte == 10;
      assert_eq!(p.binary, !text, "byte {byte}");
      assert!(p.lines.iter().flatten().all(|b| (32..=126).contains(b)));
    }
    for data in [b"x\ry".as_slice(), b"\x1b[2J", "café".as_bytes()] {
      assert!(r.open(data).unwrap().binary);
    }
    let mut data = [b'A'; LIMIT];
    data[LIMIT - 1] = 0;
    let p = r.open(&data).unwrap();
    assert!(p.binary && p.more);
    assert_eq!(&p.lines[0][..8], b"0000: 41");
  }

  #[test]
  fn stress_maximum_page_count_and_mixed_navigation() {
    let mut r = Reader::new();
    let mut data = [b'\n'; LIMIT];
    for round in 0..8 {
      let mut p = r.open(&data).unwrap();
      for n in 1..=512 {
        assert_eq!(
          p,
          Page {
            number: n,
            more: n < 512,
            ..Page::EMPTY
          }
        );
        p = r.next();
      }
      assert_eq!(p.number, 512);
      for n in (1..512).rev() {
        assert_eq!(r.previous().number, n);
      }
      data.fill(b'A' + round);
      let mut p = r.open(&data).unwrap();
      for n in 1..=13 {
        assert_eq!((p.number, p.more), (n, n < 13));
        let count = (LIMIT - (n - 1) * 640).min(640);
        for (i, &byte) in p.lines.iter().flatten().enumerate() {
          assert_eq!(byte, if i < count { b'A' + round } else { b' ' });
        }
        p = r.next();
      }
      data.fill(b'\n');
    }
  }

  #[test]
  fn stress_binary_round_trip_every_offset_both_directions() {
    let data: [u8; LIMIT] = core::array::from_fn(|i| (i ^ (i >> 8)) as u8);
    let mut r = Reader::new();
    let mut p = r.open(&data).unwrap();
    let parse = |s: &[u8]| usize::from_str_radix(core::str::from_utf8(s).unwrap(), 16).unwrap();
    for step in 0..128 {
      let n = if step < 64 { step + 1 } else { 128 - step };
      assert_eq!((p.number, p.more, p.binary), (n, n < 64, true));
      for (i, line) in p.lines.iter().enumerate() {
        assert!(line.iter().all(|b| (32..=126).contains(b)));
        let offset = (n - 1) * 128 + i * 8;
        assert_eq!(parse(&line[..4]), offset);
        for j in 0..8 {
          assert_eq!(parse(&line[6 + 3 * j..8 + 3 * j]), data[offset + j] as usize);
        }
      }
      p = if step < 64 { r.next() } else { r.previous() };
    }
    assert_eq!(p.number, 1);
  }

  #[test]
  fn edit_insertion_navigation_and_crlf_are_byte_preserving() {
    let mut r = Reader::new();
    r.open(b"a\r\nb").unwrap();
    assert_eq!(r.edit('\x01').unwrap().1, 0);
    assert_eq!(r.edit('\x06').unwrap().1, 1);
    assert_eq!(r.edit('\x06').unwrap().1, 40);
    r.edit('\x7f').unwrap();
    assert_eq!(r.bytes(), b"ab");
    r.edit('\r').unwrap();
    r.edit('\t').unwrap();
    let (p, cursor) = r.edit('Z').unwrap();
    assert_eq!(&p.lines[1][..6], b"    Zb");
    assert_eq!(cursor, 45);
    r.edit('\x02').unwrap();
    r.edit('X').unwrap();
    assert_eq!(r.bytes(), b"a\n\tXZb");
    r.open(&[255]).unwrap();
    assert!(r.edit('X').is_err());
    assert_eq!(r.bytes(), &[255]);
  }

  #[test]
  fn stress_full_editor_recovers_without_allocation_or_truncation() {
    let mut r = Reader::new();
    r.open(&[b'X'; LIMIT]).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..1000 {
      assert_eq!(r.edit('\x05').unwrap().0.number, 13);
      assert_eq!(r.edit('!'), Err("File full (8192 bytes)"));
      r.edit('\x08').unwrap();
      assert_eq!(r.edit('X').unwrap().1, LIMIT % 640);
    }
    assert_eq!(r.bytes(), &[b'X'; LIMIT]);
    assert!(start.elapsed().as_secs() < 3);
  }

  #[test]
  fn performance_storage_and_late_page_turn_budget() {
    assert!(size_of::<Reader>() <= 9280);
    assert!(size_of::<Page>() <= 656);
    let mut r = Reader::new();
    let mut data = [b'\n'; LIMIT];
    for line in data[LIMIT - 1344..].as_chunks_mut::<42>().0 {
      line[..40].fill(b'x');
      line[40] = b'\r';
    }
    r.open(&data).unwrap();
    while r.next().more {}
    assert_eq!(r.end, LIMIT);
    let start = Instant::now();
    for _ in 0..5000 {
      black_box(r.previous());
      assert_eq!(r.end, LIMIT - 672);
      black_box(r.next());
      assert_eq!(r.end, LIMIT);
    }
    let elapsed = start.elapsed();
    std::println!("Reader {} B, Page {} B; 10000 late turns: {elapsed:?}", size_of::<Reader>(), size_of::<Page>());
    assert!(elapsed.as_secs() < 2, "host page-turn regression");
  }
}
