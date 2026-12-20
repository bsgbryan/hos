// SPDX-License-Identifier: MIT OR Apache-2.0

//! Read-only HOSFS client. Only the console owns the ECS and the page buffer.
//! The player occupies a shelf position; directory order determines placement.

use crate::{
  ecs::{self, Component, Entity, Store, World},
  fs::{self, Info, Kind, Op, Path, Report, Value},
  reader::{Page, Reader},
};

const SLOTS: usize = 30;
const COLS: usize = 6;

// Fail closed even if future menu actions start producing new operations.
pub(crate) fn permitted(op: &Op) -> bool {
  matches!(op, Op::Mount(_) | Op::Space | Op::List(..) | Op::Open(_, false) | Op::Read(_))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command { Up, Down, Left, Right, Select, Back, Refresh }

impl Command {
  pub fn key(key: char) -> Option<Self> {
    Some(match key {
      'w' => Self::Up, 's' => Self::Down, 'a' => Self::Left, 'd' => Self::Right,
      'e' => Self::Select, 'b' => Self::Back, 'r' => Self::Refresh, _ => return None,
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode { Room, Menu, Reader }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct View {
  pub path: Path,
  pub entries: [Option<Info>; SLOTS],
  pub len: usize,
  pub selected: usize,
  pub mode: Mode,
  pub notice: Option<&'static str>,
  pub busy: bool,
  pub page: Page,
}

impl View {
  pub const fn new() -> Self {
    Self { path: Path::ROOT, entries: [None; SLOTS], len: 0, selected: 0,
      mode: Mode::Room, notice: None, busy: false, page: Page::EMPTY }
  }
}

// Stable shelf entities, not persistent file IDs. While a listing is in
// flight their bindings are provisional; only a complete room is published.
#[derive(Default, Clone, Copy)]
pub(crate) struct Object(Option<Info>);
impl Component for Object { const ID: usize = 0; }

pub(crate) struct Browser<'a> {
  world: World<'a>,
  shelves: [Entity; SLOTS],
  view: View,
  reader: Reader,
  mounted: bool,
  destination: Path,
  listing: Option<(Option<u64>, usize)>,
}

impl<'a> Browser<'a> {
  pub fn new(store: &'a mut Store<Object>) -> Result<Self, ecs::Error> {
    let mut world = World::new()?;
    world.register(store)?;
    let mut shelves = [world.spawn()?; SLOTS];
    for shelf in &mut shelves[1..] { *shelf = world.spawn()?; }
    for shelf in shelves { world.insert(shelf, Object::default())?; }
    Ok(Self { world, shelves, view: View::new(), reader: Reader::new(), mounted: false,
      destination: Path::ROOT, listing: None })
  }

  pub fn view(&self) -> &View { &self.view }

  fn list(&mut self, path: Path) -> Op {
    self.destination = path;
    self.listing = None;
    self.view.busy = true;
    if self.mounted { Op::Space } else { Op::mount_sd() }
  }

  pub fn input(&mut self, command: Command) -> Option<Op> {
    use Command::*;
    if self.view.busy { return None; }
    if !self.mounted && command != Refresh { return None; }
    let v = &mut self.view;
    v.notice = None;
    let i = v.selected;
    match (v.mode, command) {
      (Mode::Reader, Left | Up) => v.page = self.reader.previous(),
      (Mode::Reader, Right | Down) => v.page = self.reader.next(),
      (Mode::Menu | Mode::Reader, Back) => { v.mode = Mode::Room; v.page = Page::EMPTY; }
      (Mode::Room, Left) if !i.is_multiple_of(COLS) => v.selected -= 1,
      (Mode::Room, Right) if i % COLS != COLS - 1 && i + 1 < v.len => v.selected += 1,
      (Mode::Room, Up) if i >= COLS => v.selected -= COLS,
      (Mode::Room, Down) if i + COLS < v.len => v.selected += COLS,
      (Mode::Room, Select) if v.len > 0 => v.mode = Mode::Menu,
      (Mode::Room, Refresh) => return Some(self.list(self.view.path)),
      (Mode::Room, Back) if v.path != Path::ROOT => return Some(self.list(self.view.path.parent())),
      (Mode::Menu, Select) => {
        let info = v.entries[i]?;
        let Ok(path) = v.path.child(info.name()) else { return self.fail("Invalid path"); };
        if info.kind == Kind::Directory { return Some(self.list(path)); }
        v.busy = true;
        return Some(Op::Open(path, false));
      }
      _ => {}
    }
    None
  }

  pub fn fail(&mut self, reason: &'static str) -> Option<Op> {
    self.view.busy = false;
    self.view.mode = Mode::Room;
    self.view.notice = Some(reason);
    self.listing = None;
    None
  }

  // Keep focus by exact basename across slot reuse, and on the door just
  // exited when walking up. Never expose a partial or mixed-generation list.
  fn publish(&mut self, len: usize) {
    let old = &self.view;
    let focus = if old.path == self.destination {
      old.entries[old.selected].as_ref().map(Info::name)
    } else if old.path.parent() == self.destination {
      old.path.as_str().rsplit('/').next()
    } else { None };
    let mut next = View::new();
    next.path = self.destination;
    next.len = len;
    for i in 0..len {
      let entry = self.world.get::<Object>(self.shelves[i]).unwrap().0;
      next.entries[i] = entry;
      if entry.as_ref().map(Info::name) == focus { next.selected = i; }
    }
    self.view = next;
  }

  /// Exactly one operation outstanding. A rejected submission has no callback;
  /// the caller drops its returned operation and calls fail instead.
  pub fn complete(&mut self, report: Report) -> Option<Op> {
    let value = match report.result {
      Ok(value) => value,
      Err(error) => {
        use fs::Error::*;
        let message = match error {
          Corrupt if !self.mounted => "Invalid HOSFS - R retry",
          Corrupt => "Corrupt file",
          Device(crate::block::Error::NoMedia) => "No media - R retry",
          Device(_) => "SD error - R retry",
          Unmounted => { self.mounted = false; "Unmounted - R retry" }
          Busy => "In use - try again",
          NoFrame => "No free frame",
          Missing | NotDirectory | IsDirectory => "Changed - R refresh",
          _ => "HOSFS error",
        };
        return self.fail(message);
      }
    };
    match (report.op, value) {
      (Op::Mount(_), Value::Done) => { self.mounted = true; Some(Op::Space) }
      (Op::Space, Value::Space(space)) => {
        if let Some((generation, len)) = self.listing.take() {
          if generation != space.generation { return self.fail("Changed - R refresh"); }
          self.publish(len);
          None
        } else {
          self.listing = Some((space.generation, 0));
          Some(Op::List(self.destination, 0))
        }
      }
      (Op::List(path, i), Value::Entry(entry)) => {
        let Some((_, len)) = &mut self.listing else { return self.fail("Unexpected reply"); };
        if path != self.destination || i != *len { return self.fail("Unexpected reply"); }
        let Some(info) = entry else { return Some(Op::Space); };
        if i >= SLOTS { return self.fail("Room too large"); }
        self.world.get_mut::<Object>(self.shelves[i]).unwrap().0 = Some(info);
        *len += 1;
        Some(Op::List(path, i + 1))
      }
      (Op::Open(_, false), Value::Opened(file)) => Some(Op::Read(file)),
      (Op::Read(mut file), Value::Bytes(n)) => {
        if self.view.entries[self.view.selected].is_none_or(|info| info.size != n) {
          return self.fail("Changed - R refresh");
        }
        let Some(bytes) = file.contents().get(..n) else { return self.fail("Bad read length"); };
        match self.reader.open(bytes) {
          Ok(page) => {
            self.view.page = page;
            self.view.mode = Mode::Reader;
            self.view.busy = false;
            None
          }
          Err(message) => self.fail(message),
        }
      }
      _ => self.fail("Unexpected reply"),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use Command::*;

  fn reply(browser: &mut Browser<'_>, op: Op, result: Result<Value, fs::Error>) -> Option<Op> {
    assert!(permitted(&op));
    browser.complete(Report { op, result, io: fs::IoStats::default() })
  }

  fn space(generation: u64) -> Result<Value, fs::Error> {
    Ok(Value::Space(fs::Space { generation: Some(generation), free: 123, largest: 123,
      runs: 1, degraded: false, allocation_probes: 0 }))
  }

  fn listing(b: &mut Browser<'_>, command: Command, names: &[&str], end_generation: u64) {
    let mut op = b.input(command).unwrap();
    if matches!(op, Op::Mount(_)) { op = reply(b, op, Ok(Value::Done)).unwrap(); }
    assert!(matches!(op, Op::Space));
    op = reply(b, op, space(7)).unwrap();
    let old = *b.view();
    for (i, name) in names.iter().enumerate() {
      assert_eq!(old, *b.view());
      assert!(b.input(Back).is_none());
      assert!(matches!(op, Op::List(_, n) if n == i));
      let info = Info::fixture(name, Kind::Directory, 0);
      op = reply(b, op, Ok(Value::Entry(Some(info)))).unwrap();
    }
    let finish = reply(b, op, Ok(Value::Entry(None))).unwrap();
    assert!(matches!(finish, Op::Space));
    assert!(reply(b, finish, space(end_generation)).is_none());
    assert!(!b.view().busy);
  }

  #[test]
  fn navigation_preserves_selection_and_commits_only_consistent_snapshots() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    for (key, command) in "wsadebr".chars().zip([Up, Down, Left, Right, Select, Back, Refresh]) {
      assert_eq!(Command::key(key), Some(command));
    }
    for key in ['k', 'l', '?', '\0', 'λ'] { assert_eq!(Command::key(key), None); }
    listing(&mut b, Refresh, &["A", "a"], 7);
    for input in [Left, Up, Down, Right, Right, Select, Left] { assert!(b.input(input).is_none()); }
    assert_eq!((b.view().selected, b.view().mode), (1, Mode::Menu));
    listing(&mut b, Select, &[], 7);
    assert_eq!(b.view().path.as_str(), "/a");
    for input in [Right, Down, Select] { assert!(b.input(input).is_none()); }
    assert_eq!(*b.view(), View { path: Path::parse("/a").unwrap(), ..View::new() });
    listing(&mut b, Back, &["A", "a"], 7);
    assert_eq!(b.view().selected, 1);
    let before = *b.view();
    listing(&mut b, Refresh, &["Different"], 8);
    assert_eq!(*b.view(), View { notice: Some("Changed - R refresh"), ..before });
    listing(&mut b, Refresh, &["a", "A"], 7);
    assert_eq!(b.view().selected, 0);
    assert_eq!(b.view().entries[0].unwrap().name(), "a");
    assert!(b.input(Back).is_none());
    assert_eq!(b.view().path, Path::ROOT);
  }

  #[test]
  fn pressure_all_slots_and_repeated_rebinding_are_bounded() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    let names: Vec<_> = (0..30).map(|i| format!("Room{i}")).collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let start = std::time::Instant::now();
    for _ in 0..1000 {
      listing(&mut b, Refresh, &refs, 7);
      for i in 0..30 {
        assert_eq!(b.view().selected, i);
        assert_eq!(b.view().entries[i].unwrap().name(), names[i]);
        if i % 6 < 5 { b.input(Right); }
        else { for _ in 0..5 { b.input(Left); } b.input(Down); }
      }
      for _ in 0..4 { b.input(Up); }
    }
    let elapsed = start.elapsed();
    let bytes = size_of::<Browser>() + size_of::<Store<Object>>();
    eprintln!("1000 full listings + 30000 visits: {elapsed:?}; browser and store {bytes} bytes");
    assert!(elapsed.as_secs() < 3 && bytes <= 24 * 1024);
    listing(&mut b, Refresh, &[], 7);
    assert_eq!(*b.view(), View::new());
  }

  #[test]
  fn malformed_replies_exhaustion_and_media_failures_leave_navigation_recoverable() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    for (error, msg) in [(fs::Error::Corrupt, "Invalid HOSFS - R retry"),
      (fs::Error::NoFrame, "No free frame"), (fs::Error::Busy, "In use - try again"),
      (fs::Error::Device(crate::block::Error::NoMedia), "No media - R retry")] {
      let op = b.input(Refresh).unwrap();
      assert!(reply(&mut b, op, Err(error)).is_none());
      assert!(b.input(Select).is_none());
      assert_eq!(b.view().notice, Some(msg));
    }
    listing(&mut b, Refresh, &["safe"], 7);
    let op = b.input(Refresh).unwrap();
    reply(&mut b, op, space(7));
    reply(&mut b, Op::List(Path::ROOT, 1), Ok(Value::Entry(None)));
    assert_eq!(b.view().notice, Some("Unexpected reply"));
    b.input(Refresh);
    b.fail("Storage queue full");
    assert!(!b.view().busy);
    assert_eq!(b.view().entries[0].unwrap().name(), "safe");
    listing(&mut b, Refresh, &["ok"], 7);
    assert_eq!(b.view().notice, None);
    for op in [Op::Open(Path::ROOT, true), Op::Create(Path::ROOT, Kind::Directory),
      Op::Remove(Path::ROOT), Op::Seal(Path::ROOT), Op::Unmount] { assert!(!permitted(&op)); }
  }
}
