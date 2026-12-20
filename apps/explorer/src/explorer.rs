// SPDX-License-Identifier: MIT OR Apache-2.0

//! HOSFS client, read-only unless explicitly enabled by the workshop image.
//! Only the console owns the ECS and the page buffer.
//! The player occupies a shelf position; directory order determines placement.

use crate::{
  ecs::{self, Component, Entity, Store, World},
  fs::{self, Change, Info, Kind, Op, Path, Report, Value},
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
pub(crate) enum Prompt {
  None,
  Name(Change),
  Delete,
  Edit,
  Discard,
}

impl Prompt {
  pub fn editing(self) -> bool { matches!(self, Self::Edit | Self::Discard) }
}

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
  pub free: Option<usize>,
  pub prompt: Prompt,
  pub name: [u8; 20],
  pub carrying: bool,
  pub cursor: usize,
  #[cfg(any(feature = "desktop", test))]
  pub village: Option<Village>,
}

impl View {
  pub const fn new() -> Self {
    Self { path: Path::ROOT, entries: [None; SLOTS], len: 0, selected: 0,
      mode: Mode::Room, notice: None, busy: false, page: Page::EMPTY,
      free: None, prompt: Prompt::None, name: [0; 20], carrying: false, cursor: 0,
      #[cfg(any(feature = "desktop", test))]
      village: None }
  }
}

#[cfg(any(feature = "desktop", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place { Home, Library, Workshop, Arcade, Observatory }

#[cfg(any(feature = "desktop", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Village {
  pub door: usize,
  pub place: Place,
  pub counters: [usize; 7],
}

#[cfg(any(feature = "desktop", test))]
impl Village {
  pub const START: Self = Self { door: 0, place: Place::Home, counters: [0; 7] };

  pub fn walk(&mut self, key: char) {
    use Place::*;
    if self.place != Home { return; }
    match key {
      'a' => self.door &= !1, 'd' => self.door |= 1,
      'w' => self.door &= !2, 's' => self.door |= 2,
      'e' => self.place = [Library, Workshop, Arcade, Observatory][self.door],
      _ => {}
    }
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
  desktop: bool,
  leaving: bool,
  writable: bool,
  generation: Option<u64>,
  clipboard: Option<Change>,
  focus: Option<Path>,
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
      desktop: false, leaving: false, writable: false, generation: None, clipboard: None, focus: None,
      destination: Path::ROOT, listing: None })
  }

  pub fn view(&self) -> &View { &self.view }

  #[cfg(not(feature = "desktop"))]
  pub fn enable_writes(&mut self) { self.writable = true; }

  #[cfg(any(feature = "desktop", test))]
  pub fn enter(&mut self, writable: bool) {
    assert!(!self.mounted && !self.view.busy);
    self.view = View::new();
    self.reader = Reader::new();
    self.desktop = true;
    self.writable = writable;
    self.generation = None;
    self.clipboard = None;
    self.focus = None;
    self.destination = Path::ROOT;
    self.listing = None;
  }

  #[cfg(any(feature = "desktop", test))]
  pub fn leave(&mut self, village: &mut Village) -> Option<Op> {
    if self.view.busy || self.view.prompt != Prompt::None { return None; }
    if !self.mounted { village.place = Place::Home; return None; }
    self.leaving = true;
    self.view.busy = true;
    Some(Op::Unmount)
  }

  #[cfg(any(feature = "desktop", test))]
  pub fn reply(&mut self, village: &mut Village, report: Report) -> Option<Op> {
    if !self.leaving { return self.complete(report); }
    if !matches!(report.op, Op::Unmount)
      || !matches!(report.result, Ok(Value::Done) | Err(fs::Error::Unmounted)) {
      return self.fail("Unmount failed - Q retry");
    }
    self.leaving = false;
    self.view.busy = false;
    self.mounted = false;
    village.place = Place::Home;
    None
  }

  fn reserved(&self) -> Option<u8> {
    if !self.desktop || self.view.path != Path::ROOT { return None; }
    self.view.entries.iter().flatten().find(|entry| entry.name() == "quest").map(|entry| entry.slot)
  }

  pub fn allows(&self, op: &Op) -> bool {
    if self.leaving { return matches!(op, Op::Unmount); }
    permitted(op) || (self.writable && match op {
      Op::Change(generation, path, action) => self.generation == Some(*generation)
        && !(self.desktop && path.as_str() == "/quest")
        && !matches!(action, Change::Move(slot) if self.reserved() == Some(*slot)),
      Op::Write(..) => self.view.prompt == Prompt::Edit,
      _ => false,
    })
  }

  fn selected_path(&self) -> Option<Path> {
    self.view.path.child(self.view.entries[self.view.selected]?.name()).ok()
  }

  fn change(&mut self, path: Path, change: Change) -> Option<Op> {
    if self.desktop && path.as_str() == "/quest" { return self.fail("Reserved for Arcade"); }
    let generation = self.generation?;
    self.view.busy = true;
    Some(Op::Change(generation, path, change))
  }

  // Prompt input takes precedence over navigation: a filename or a draft
  // containing command letters must never dispatch room operations.
  pub fn key(&mut self, key: char) -> Option<Op> {
    if self.view.busy { return None; }
    if self.view.free.is_none() || (!self.mounted && !self.view.prompt.editing()) {
      return self.input(Command::key(key)?);
    }
    if self.view.prompt == Prompt::None && matches!(key, 'm' | 't' | 'x' | 'i')
      && self.view.entries[self.view.selected].is_some_and(|info| self.reserved() == Some(info.slot)) {
      self.view.notice = Some("Reserved for Arcade");
      return None;
    }
    let v = &mut self.view;
    // Never submit the valid prefix of a rejected paste. Latch the error
    // until the user explicitly corrects the field or cancels it.
    if matches!(v.prompt, Prompt::Name(_)) && v.notice.is_some()
      && !matches!(key, '\x08' | '\x7f' | '\x1b') { return None; }
    v.notice = None;
    let selected = v.entries[v.selected];
    match v.prompt {
      Prompt::Delete => {
        v.prompt = Prompt::None;
        if key == 'Y' { return self.change(self.selected_path()?, Change::Delete); }
      }
      Prompt::Discard => {
        if key == 'Y' {
          v.prompt = Prompt::None;
          v.mode = Mode::Room;
          v.page = Page::EMPTY;
        } else { v.prompt = Prompt::Edit; }
      }
      Prompt::Edit => match key {
        '\x1b' => v.prompt = Prompt::Discard,
        '\x13' => {
          if !self.mounted { v.busy = true; return Some(Op::mount_sd()); }
          return self.change(self.selected_path()?, Change::Edit);
        }
        _ => match self.reader.edit(key) {
          Ok((page, cursor)) => { v.page = page; v.cursor = cursor; }
          Err(msg) => v.notice = Some(msg),
        }
      },
      Prompt::Name(action) => {
        let n = v.name.iter().position(|&b| b == 0).unwrap_or(v.name.len());
        match key {
          '\x1b' => v.prompt = Prompt::None,
          '\x08' | '\x7f' => v.name[n.saturating_sub(1)] = 0,
          '\r' | '\n' => {
            let name = core::str::from_utf8(&v.name[..n]).unwrap();
            let Ok(dest) = v.path.child(name) else { v.notice = Some("Invalid name or path"); return None; };
            return self.change(dest, action);
          }
          _ if n == v.name.len() => v.notice = Some("20 character limit"),
          _ if key.is_ascii_alphanumeric() || "._-".contains(key) => v.name[n] = key as u8,
          _ => v.notice = Some("Use letters digits . _ -"),
        }
      }
      Prompt::None => match (v.mode, key) {
        (Mode::Reader, 'i') => {
          if v.page.binary || selected?.kind != Kind::File {
            v.notice = Some("Binary or sealed - read only");
          } else {
            v.prompt = Prompt::Edit;
            (v.page, v.cursor) = self.reader.edit('\x05').ok()?;
          }
        }
        (Mode::Room | Mode::Menu, 'n' | 'f' | 't' | 'v') => {
          let action = match key {
            'n' => Change::Create(Kind::Directory),
            'f' => Change::Create(Kind::File),
            't' => Change::Move(selected?.slot),
            _ => self.clipboard?,
          };
          v.name.fill(0);
          v.mode = Mode::Room;
          v.prompt = Prompt::Name(action);
        }
        (Mode::Room | Mode::Menu, 'x') if selected.is_some() => {
          v.mode = Mode::Room;
          v.prompt = Prompt::Delete;
        }
        (Mode::Room | Mode::Menu, 'm' | 'c') => {
          let info = selected?;
          if key == 'c' && info.kind == Kind::Directory { return self.fail("Copy files only"); }
          self.clipboard = Some(if key == 'm' { Change::Move(info.slot) } else { Change::Copy(info.slot) });
          v.carrying = true;
          v.mode = Mode::Room;
        }
        (_, '\x1b') => { self.clipboard = None; v.carrying = false; }
        _ => return self.input(Command::key(key)?),
      },
    }
    None
  }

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
    self.leaving = false;
    self.view.busy = false;
    if !self.view.prompt.editing() {
      self.view.mode = Mode::Room;
      self.view.prompt = Prompt::None;
    }
    self.focus = None;
    self.view.notice = Some(reason);
    self.listing = None;
    None
  }

  // Keep focus by exact basename across slot reuse, and on the door just
  // exited when walking up. Never expose a partial or mixed-generation list.
  fn publish(&mut self, len: usize) {
    let old = &self.view;
    let preferred = self.focus.take();
    let focus = if let Some(path) = &preferred {
      path.as_str().rsplit('/').next()
    } else if old.path == self.destination {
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
          Device(_) if self.view.prompt.editing() => "SD error - Ctrl-S retry",
          Device(_) => "SD error - R retry",
          Unmounted => {
            self.mounted = false;
            self.clipboard = None;
            self.view.carrying = false;
            if self.view.prompt.editing() { "Ctrl-S remount; draft kept" }
            else { "Unmounted - R retry" }
          }
          Busy => "In use - try again",
          NoFrame => "No free frame",
          Exists => "Name already exists",
          NotEmpty => "Directory not empty",
          Full => "Disk or directory full",
          Fragmented => "No contiguous space",
          Denied | Legacy => "Read only",
          Path => "Invalid move or path",
          Changed if self.view.prompt.editing() => "Stale draft - cannot overwrite",
          Missing | NotDirectory | IsDirectory | Changed => "Changed - R refresh",
          _ => "HOSFS error",
        };
        return self.fail(message);
      }
    };
    match (report.op, value) {
      (Op::Mount(_), Value::Done) => {
        self.mounted = true;
        if self.view.prompt == Prompt::Edit { return self.fail("Remounted - Ctrl-S retry"); }
        Some(Op::Space)
      }
      (Op::Change(_, _, Change::Edit), Value::Opened(mut file)) => {
        let bytes = self.reader.bytes();
        file.contents()[..bytes.len()].copy_from_slice(bytes);
        Some(Op::Write(file, bytes.len()))
      }
      (Op::Change(_, path, action), Value::Done) => {
        if action != Change::Delete { self.focus = Some(path); }
        self.view.prompt = Prompt::None;
        Some(self.list(self.view.path))
      }
      (Op::Write(_, n), Value::Bytes(written)) if written == n => {
        self.view.prompt = Prompt::None;
        self.view.mode = Mode::Room;
        self.view.page = Page::EMPTY;
        Some(self.list(self.view.path))
      }
      (Op::Space, Value::Space(space)) => {
        if let Some((generation, len)) = self.listing.take() {
          if generation != space.generation { return self.fail("Changed - R refresh"); }
          if self.generation != generation { self.clipboard = None; }
          self.generation = generation;
          self.publish(len);
          if self.writable && generation.is_some() {
            self.view.free = Some(space.free * 512);
            self.view.carrying = self.clipboard.is_some();
          }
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
  fn village_edges_and_repeated_storage_handoffs() {
    use Place::*;
    let mut v = Village::START;
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    for (keys, place) in [("waae", Library), ("dde", Workshop), ("sse", Observatory), ("ae", Arcade)] {
      for key in keys.chars() { v.walk(key); }
      v.walk('e');
      assert_eq!(v.place, place);
      v.place = Home;
    }
    for i in 0..1024 {
      let write = i % 2 == 0;
      v.place = if write { Workshop } else { Library };
      b.enter(write);
      assert_eq!(*b.view(), View::new());
      assert!(!b.allows(&Op::Unmount));
      listing(&mut b, Refresh, &["quest"], 7);
      assert_eq!(b.view.free.is_some(), write);
      if write {
        for key in "mtxi".chars() {
          assert!(b.key(key).is_none());
          assert_eq!(b.view.notice, Some("Reserved for Arcade"));
          assert!(b.clipboard.is_none());
        }
        for key in "fquest".chars() { b.key(key); }
        assert!(b.leave(&mut v).is_none());
        assert_eq!(&b.view.name[..5], b"quest");
        assert!(b.key('\n').is_none());
        assert!(!b.allows(&Op::Change(7, Path::parse("/quest").unwrap(), Change::Delete)));
        assert!(!b.allows(&Op::Change(7, Path::parse("/other").unwrap(), Change::Move(b.reserved().unwrap()))));
      }
      for result in [Err(fs::Error::Busy), Ok(Value::Done)] {
        let op = b.leave(&mut v).unwrap();
        assert!(b.allows(&op) && !b.allows(&Op::Space));
        assert!(b.leave(&mut v).is_none());
        b.reply(&mut v, Report { op, result, io: fs::IoStats::default() });
        assert_eq!(v.place == Home, !b.mounted);
      }
      assert_eq!(v.place, Home);
    }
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
  fn workshop_requires_opt_in_valid_names_and_explicit_confirmation() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    listing(&mut b, Refresh, &["Folder"], 7);
    for c in "nftcmvxY".chars() { assert!(b.key(c).is_none()); }
    assert_eq!(b.view.prompt, Prompt::None);
    assert!(!b.allows(&Op::Change(7, Path::ROOT, Change::Delete)));
    b.enable_writes();
    listing(&mut b, Refresh, &["Folder"], 7);
    assert_eq!(b.view.free, Some(123 * 512));
    assert!(!b.allows(&Op::Change(8, Path::ROOT, Change::Delete)));
    assert!(!b.allows(&Op::Remove(Path::ROOT)));
    b.key('c');
    assert_eq!(b.view.notice, Some("Copy files only"));
    for c in "xyf..\r".chars() { assert!(b.key(c).is_none()); }
    assert_eq!(b.view.notice, Some("Invalid name or path"));
    for c in "\x1bfbad/name\r".chars() { assert!(b.key(c).is_none()); }
    assert_eq!(b.view.notice, Some("Use letters digits . _ -"));
    for c in "\x1bf123456789012345678901\r".chars() { assert!(b.key(c).is_none()); }
    assert_eq!(b.view.notice, Some("20 character limit"));
    for c in "\x1bnAbc\x7fD".chars() { assert!(b.key(c).is_none()); }
    let op = b.key('\r').unwrap();
    assert!(b.allows(&op));
    assert!(matches!(op, Op::Change(7, p, Change::Create(Kind::Directory)) if p.as_str() == "/AbD"));
    b.fail("Storage queue full");
    b.key('x');
    assert!(matches!(b.key('Y'), Some(Op::Change(7, p, Change::Delete)) if p.as_str() == "/Folder"));
    b.fail("Directory not empty");
    b.key('m');
    assert!(b.view.carrying);
    listing(&mut b, Refresh, &["Folder"], 7);
    assert!(b.view.carrying);
    b.key('v');
    b.key('Z');
    assert!(matches!(b.key('\n'), Some(Op::Change(7, _, Change::Move(1)))));
  }

  #[test]
  fn failed_save_keeps_the_draft_until_confirmed_discard() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    b.enable_writes();
    listing(&mut b, Refresh, &["Book"], 7);
    b.view.entries[0] = Some(Info::fixture("Book", Kind::File, 3));
    b.view.mode = Mode::Reader;
    b.view.page = b.reader.open(b"old").unwrap();
    for c in "i text".chars() { b.key(c); }
    for error in [fs::Error::Busy, fs::Error::NoFrame, fs::Error::Full, fs::Error::Changed] {
      let op = b.key('\x13').unwrap();
      assert!(matches!(op, Op::Change(7, _, Change::Edit)));
      b.complete(Report { op, result: Err(error), io: fs::IoStats::default() });
      assert_eq!(b.view.prompt, Prompt::Edit);
      assert_eq!(b.reader.bytes(), b"old text");
      assert!(!b.view.busy);
    }
    let op = b.key('\x13').unwrap();
    assert!(b.complete(Report { op, result: Err(fs::Error::Unmounted), io: fs::IoStats::default() }).is_none());
    let op = b.key('\x13').unwrap();
    assert!(matches!(op, Op::Mount(_)));
    assert!(reply(&mut b, op, Ok(Value::Done)).is_none());
    assert_eq!(b.reader.bytes(), b"old text");
    assert_eq!(b.view.notice, Some("Remounted - Ctrl-S retry"));
    for c in "\x1bn\x1bY".chars() { assert!(b.key(c).is_none()); }
    assert_eq!((b.view.mode, b.view.prompt), (Mode::Room, Prompt::None));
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
      for (i, name) in names.iter().enumerate() {
        assert_eq!(b.view().selected, i);
        assert_eq!(b.view().entries[i].unwrap().name(), name);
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
