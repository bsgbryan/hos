// SPDX-License-Identifier: MIT OR Apache-2.0

//! HOSFS client, read-only unless explicitly enabled by the workshop image.
//! Only the console owns the ECS and the page buffer.
//! The player occupies a shelf position; directory order determines placement.

use crate::{
  ecs::{self, Component, Entity, Store, World},
  fs::{self, Change, Info, Kind, Op, Path, Report, Value},
  reader::{Page, Reader},
};

#[cfg(any(feature = "desktop", test))]
#[path = "desktop.rs"]
pub(crate) mod desktop;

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
  pub quick: bool,
  #[cfg(any(feature = "desktop", test))]
  pub village: Option<Village>,
  #[cfg(any(feature = "desktop", test))]
  pub panel: Option<Panel>,
}

impl View {
  pub const fn new() -> Self {
    Self { path: Path::ROOT, entries: [None; SLOTS], len: 0, selected: 0,
      mode: Mode::Room, notice: None, busy: false, page: Page::EMPTY,
      free: None, prompt: Prompt::None, name: [0; 20], carrying: false, cursor: 0, quick: false,
      #[cfg(any(feature = "desktop", test))]
      village: None,
      #[cfg(any(feature = "desktop", test))]
      panel: None }
  }
}

#[cfg(any(feature = "desktop", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place { Home, Library, Workshop, Arcade, Observatory, Settings }

#[cfg(any(feature = "desktop", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Village {
  pub door: usize,
  pub place: Place,
  pub counters: [usize; 7],
  pub phases: [desktop::Phase; desktop::REGISTRY.len()],
  pub launches: u32,
  pub failures: u32,
  pub failure: Option<&'static str>,
  pub apps: bool,
  pub storage_locked: bool,
  pub remember: bool,
  pub quick: bool,
  pub bright: bool,
  pub available: bool,
  pub swapped: bool,
}

#[cfg(any(feature = "desktop", test))]
impl Village {
  pub const START: Self = Self { door: 0, place: Place::Home, counters: [0; 7],
    phases: [desktop::Phase::Ready; desktop::REGISTRY.len()], launches: 0, failures: 0,
    failure: None, apps: false, storage_locked: false,
    remember: false, quick: false, bright: false, swapped: false, available: true };

  pub fn walk(&mut self, key: char) {
    use Place::*;
    if self.place != Home { return; }
    match key {
      'c' => self.door = 4,
      'a' | 'w' if self.door == 4 => self.door = 0,
      'd' if self.door == 4 => self.door = 1,
      's' if self.door == 4 => self.door = 2,
      'a' => self.door &= !1, 'd' => self.door |= 1,
      'w' => self.door &= !2, 's' => self.door |= 2,
      'e' => self.place = desktop::REGISTRY[self.door].place,
      _ => {}
    }
  }
}

#[cfg(any(feature = "desktop", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bookmark {
  directory: Path,
  selected: Option<Path>,
  page: usize,
}

#[cfg(any(feature = "desktop", test))]
impl Bookmark {
  pub const ROOT: Self = Self { directory: Path::ROOT, selected: None, page: 0 };
}

// One alternating sector per commit, independent of the user's HOSFS banks.
// A disabled record contains no paths. Never interpret a future schema as v1.
#[cfg(any(feature = "desktop", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Session {
  door: usize,
  quick: bool,
  bright: bool,
  swapped: bool,
  pub marks: [Bookmark; 2],
}

#[cfg(any(feature = "desktop", test))]
impl Session {
  pub fn capture(v: Village, marks: [Bookmark; 2]) -> Option<Self> {
    v.remember.then_some(Self { door: v.door, quick: v.quick, bright: v.bright, swapped: v.swapped, marks })
  }

  pub fn restore(self, v: &mut Village) {
    v.door = self.door;
    v.quick = self.quick;
    v.bright = self.bright;
    v.swapped = self.swapped;
    v.remember = true;
  }

  pub fn settings(v: &mut Village, marks: &mut [Bookmark; 2], key: char) {
    match key {
      'p' => {
        v.remember = !v.remember;
        if !v.remember { *marks = [Bookmark::ROOT; 2]; }
      }
      't' => v.bright = !v.bright,
      'i' => v.quick = !v.quick,
      'z' => v.swapped = !v.swapped,
      'x' => *marks = [Bookmark::ROOT; 2],
      'q' => v.place = Place::Home,
      _ => {}
    }
  }

  // FNV-1a as in HOSFS: detects accidental damage, not malicious edits.
  fn checksum(data: &[u8]) -> u32 {
    data.iter().fold(0x811c9dc5, |sum, &b| (sum ^ u32::from(b)).wrapping_mul(0x01000193))
  }

  pub fn encode(session: Option<Self>, generation: u64) -> [u8; 512] {
    let mut bytes = [0; 512];
    bytes[..6].copy_from_slice(b"HOSV1\0");
    bytes[8..16].copy_from_slice(&generation.to_le_bytes());
    if let Some(s) = session {
      bytes[6] = 1 | (s.quick as u8) << 1 | (s.bright as u8) << 2 | (s.swapped as u8) << 3;
      bytes[7] = s.door as u8;
      for (slot, mark) in bytes[16..404].as_chunks_mut::<194>().0.iter_mut().zip(s.marks) {
        let path = mark.directory.as_str().as_bytes();
        slot[..path.len()].copy_from_slice(path);
        if let Some(selected) = mark.selected {
          let name = selected.as_str().as_bytes();
          slot[96..96 + name.len()].copy_from_slice(name);
        }
        slot[192..].copy_from_slice(&(mark.page as u16).to_le_bytes());
      }
    }
    let sum = Self::checksum(&bytes[..508]);
    bytes[508..].copy_from_slice(&sum.to_le_bytes());
    bytes
  }

  fn decode(bytes: &[u8; 512]) -> Option<(u64, Option<Self>)> {
    let generation = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    if generation == 0 || bytes[7] > 4 || bytes[508..] != Self::checksum(&bytes[..508]).to_le_bytes() {
      return None;
    }
    let flags = bytes[6];
    let mut session = None;
    if flags & 1 != 0 {
      let mut marks = [Bookmark::ROOT; 2];
      for (slot, mark) in bytes[16..404].as_chunks::<194>().0.iter().zip(&mut marks) {
        let path = |b: &[u8]| Path::parse(core::str::from_utf8(b).ok()?.trim_end_matches('\0')).ok();
        mark.directory = path(&slot[..96])?;
        if slot[96] != 0 {
          let selected = path(&slot[96..192])?;
          if selected == Path::ROOT || selected.parent() != mark.directory { return None; }
          mark.selected = Some(selected);
        }
        mark.page = u16::from_le_bytes([slot[192], slot[193]]) as usize;
        if mark.page > fs::MAX_FILE / 16 || (mark.page != 0 && mark.selected.is_none()) { return None; }
      }
      session = Some(Self { door: bytes[7] as usize, quick: flags & 2 != 0, bright: flags & 4 != 0,
        swapped: flags & 8 != 0, marks });
    }
    // Round-trip enforces the magic, flag mask, canonical paths and zero padding.
    (Self::encode(session, generation) == *bytes).then_some((generation, session))
  }

  pub fn load(sectors: &[[u8; 512]]) -> (u64, Option<Self>, bool) {
    let mut marker = [0; 512];
    let label = b"HOS village disk v1";
    marker[..label.len()].copy_from_slice(label);
    if sectors.len() != 3 || sectors[0] != marker { return (0, None, false); }
    let mut newest = (0, None);
    let mut writable = true;
    for (index, sector) in sectors[1..].iter().enumerate() {
      if sector == &[0; 512] { continue; }
      if !sector.starts_with(b"HOSV1\0") { writable = false; continue; }
      if let Some((generation, value)) = Self::decode(sector)
        && generation as usize % 2 == index && generation > newest.0 {
        newest = (generation, value);
      }
    }
    (newest.0, newest.1, writable && newest.0 != u64::MAX)
  }
}

#[cfg(any(feature = "desktop", test))]
pub(crate) use pad::Panel;

#[cfg(any(feature = "desktop", test))]
pub(crate) mod pad {
  use super::{Kind, Mode, Path, Place, Prompt, View, Village};

  // The input source supplies buttons; only this adapter knows the UART layout.
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Button { Up, Down, Left, Right, Confirm, Back, Secondary, Menu }
  use Button::*;

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct Panel {
    pub title: &'static str,
    pub cursor: usize,
    pub len: usize,
    pub keyboard: bool,
    pub upper: bool,
    pub swapped: bool,
    choices: [Choice; 12],
  }

  // Each menu entry binds a visible label to an existing application command.
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  enum Choice {
    Enter(u8), SettingsDoor, Applications, Counters, EndGame,
    Home, Inspect, Open, Parent, Refresh, NewFile, NewDirectory, Rename, CopyFile, Move,
    Paste, Delete, Edit, Close, Next, Previous, Play, Save, Load, Reset, Remember, Bright,
    Quick, Clear, Swap, Cancel, DeleteYes, DiscardYes, DropTransfer,
  }

  impl Choice {
    fn action(self, swapped: bool) -> (&'static str, char) {
      use Choice::*;
      match self {
        Enter(door) => (super::desktop::REGISTRY[door as usize].entry, 'e'),
        Applications => ("Applications", 'a'), Counters => ("Counters", 'a'),
        EndGame => ("End game", 'Q'), SettingsDoor => ("Select Settings", 'c'),
        Home => ("Return to village", 'q'), Inspect => ("Inspect", 'e'), Open => ("Open", 'e'),
        Parent => ("Parent directory", 'b'), Refresh => ("Refresh", 'r'), NewFile => ("New file", 'f'),
        NewDirectory => ("New directory", 'n'), Rename => ("Rename", 't'), CopyFile => ("Copy file", 'c'),
        Move => ("Move", 'm'), Paste => ("Paste as", 'v'), Delete => ("Delete...", 'x'),
        Edit => ("Edit text", 'i'), Close => ("Close", 'b'), Next => ("Next page", 'd'),
        Previous => ("Previous page", 'a'), Play => ("Play", 'g'), Save => ("Save game", 'k'),
        Load => ("Load game", 'l'), Reset => ("Reset game", 'r'), Remember => ("Remember session", 'p'),
        Bright => ("Bright village", 't'), Quick => ("Quick open", 'i'), Clear => ("Clear bookmarks", 'x'),
        Swap if swapped => ("Swap: 3 OK / 1 Back", 'z'), Swap => ("Swap: 1 OK / 3 Back", 'z'),
        Cancel => ("Cancel", 'n'), DeleteYes => ("Yes, delete", 'Y'), DiscardYes => ("Yes, discard", 'Y'),
        DropTransfer => ("Cancel transfer", '\x1b'),
      }
    }
  }

  impl Panel {
    pub fn valid(&self) -> bool {
      self.cursor < self.len && if self.keyboard { self.len == 60 } else { self.len <= self.choices.len() }
    }

    fn add(&mut self, choice: Choice) {
      self.choices[self.len] = choice;
      self.len += 1;
    }

    pub fn menu(v: Village, view: &View) -> Self {
      use Place::*;
      use Choice as C;
      let mut p = Self { title: "Village", cursor: 0, len: 0, keyboard: false, upper: false,
        swapped: v.swapped, choices: [Choice::Cancel; 12] };
      match v.place {
        Home => {
          p.add(C::Enter(v.door as u8));
          if v.door != 4 { p.add(C::SettingsDoor); }
        }
        Settings => {
          p.title = "Settings";
          for item in [C::Remember, C::Bright, C::Quick, C::Swap, C::Clear] { p.add(item); }
        }
        Observatory => {
          p.title = "Observatory";
          p.add(if v.apps { C::Counters } else { C::Applications });
          p.add(C::Refresh);
        }
        Arcade => { p.title = "Arcade - paused"; for item in [C::Play, C::Save, C::Load, C::Reset, C::EndGame] { p.add(item); } }
        Library | Workshop => {
          let item = view.entries[view.selected];
          let writable = v.place == Workshop && view.free.is_some();
          let reserved = view.path == Path::ROOT && item.is_some_and(|i| i.name() == "quest");
          if matches!(view.prompt, Prompt::Delete | Prompt::Discard) {
            p.title = "Confirm action";
            p.add(C::Cancel);
            p.add(if view.prompt == Prompt::Delete { C::DeleteYes } else { C::DiscardYes });
            return p;
          }
          p.title = if v.place == Workshop { "Workshop" } else { "Library" };
          if view.mode == Mode::Reader {
            if writable && !reserved && !view.page.binary && item.is_some_and(|i| i.kind == Kind::File) { p.add(C::Edit); }
            if view.page.more { p.add(C::Next); }
            if view.page.number > 1 { p.add(C::Previous); }
            p.add(C::Close);
          } else {
            if item.is_some() { p.add(if view.quick || view.mode == Mode::Menu { C::Open } else { C::Inspect }); }
            if writable {
              p.add(C::NewFile); p.add(C::NewDirectory);
              if let Some(i) = item && !reserved {
                p.add(C::Rename);
                if i.kind != Kind::Directory { p.add(C::CopyFile); }
                p.add(C::Move); p.add(C::Delete);
              }
              if view.carrying { p.add(C::Paste); p.add(C::DropTransfer); }
            }
            if view.mode == Mode::Menu { p.add(C::Close); }
            else {
              if view.path != Path::ROOT { p.add(C::Parent); }
              p.add(C::Refresh);
            }
          }
        }
      }
      if v.place != Home { p.add(C::Home); }
      p
    }

    pub fn keyboard(swapped: bool) -> Self {
      Self { title: "Keyboard", cursor: 0, len: 60, keyboard: true, upper: false,
        swapped, choices: [Choice::Cancel; 12] }
    }

    pub fn same_layout(mut self, other: Self) -> bool {
      self.cursor = other.cursor;
      self == other
    }

    pub fn label(&self, index: usize) -> &'static str {
      if !self.keyboard { return self.choices[index].action(self.swapped).0; }
      let chars = if self.upper { "ABCDEFGHIJKLMNOPQRSTUVWXYZ\"$%&'()*<>[\\] ^\x60{|}~._-!" }
        else { "abcdefghijklmnopqrstuvwxyz0123456789._- !?,:;@/+=#" };
      match index {
        39 => "SPC",
        0..50 => &chars[index..index + 1],
        _ => ["Aa", "Del", "Lft", "Rgt", "Ret", "Tab", "Beg", "End", "OK", "Esc"][index - 50],
      }
    }

    fn pick(&mut self) -> Option<char> {
      match self.cursor {
        39 => Some(' '),
        0..50 => self.label(self.cursor).chars().next(),
        50 => { self.upper = !self.upper; None }
        _ => Some(['\x08', '\x02', '\x06', '\n', '\t', '\x01', '\x05', '\x13', '\x1b'][self.cursor - 51]),
      }
    }
  }

  #[derive(Default)]
  pub struct Pad {
    pub panel: Option<Panel>,
    repeat: Option<(Button, u64, u8)>,
  }

  impl Pad {
    pub fn deadline(&self) -> Option<u64> { self.repeat.map(|(_, at, _)| at) }
    pub fn release(&mut self) { self.repeat = None; }

    fn arm(&mut self, button: Button, now: u64, delay: u64, count: u8) {
      self.repeat = now.checked_add(delay).filter(|at| at >> 56 == now >> 56)
        .map(|at| (button, at, count));
    }

    // A UART hold has no reliable key-up. Limit it to five additional steps,
    // and rebase late repeats instead of replaying a burst into a new screen.
    pub fn due(&mut self, now: u64, hz: u32) -> Option<Button> {
      let (button, at, left) = self.repeat?;
      if now < at { return None; }
      self.release();
      if left > 1 { self.arm(button, now, u64::from(hz).div_ceil(10), left - 1); }
      Some(button)
    }

    pub fn uart(&mut self, key: char, v: Village, view: &View, now: u64, hz: u32) -> Option<char> {
      self.release();
      if self.panel.is_none() && v.place == Place::Workshop && view.prompt != Prompt::None && key != '\x07' {
        return Some(key);
      }
      let button = match key {
        '8' | 'W' => Up, '2' | 'S' => Down, '4' | 'A' => Left, '6' | 'D' => Right,
        '1' => if v.swapped { Back } else { Confirm },
        '3' => if v.swapped { Confirm } else { Back },
        '5' => Secondary, '0' | '\x07' => Menu,
        '!' => return None,
        _ if self.panel.is_some() => return None,
        _ => return Some(key),
      };
      if matches!(key, 'W' | 'A' | 'S' | 'D') { self.arm(button, now, u64::from(hz).div_ceil(3), 5); }
      self.button(button, v, view)
    }

    pub fn button(&mut self, button: Button, v: Village, view: &View) -> Option<char> {
      use Place::*;
      if button == Menu {
        if self.panel.take().is_none() {
          self.panel = Some(if v.place == Workshop && matches!(view.prompt, Prompt::Name(_) | Prompt::Edit) {
            Panel::keyboard(v.swapped)
          } else { Panel::menu(v, view) });
        }
        return None;
      }
      if let Some(p) = &mut self.panel {
        let cols = if p.keyboard { 10 } else { 1 };
        match button {
          Up => p.cursor = (p.cursor + p.len - cols) % p.len,
          Down => p.cursor = (p.cursor + cols) % p.len,
          Left => p.cursor = p.cursor / cols * cols + (p.cursor + cols - 1) % cols,
          Right => p.cursor = p.cursor / cols * cols + (p.cursor + 1) % cols,
          Back if p.keyboard => return Some('\x08'),
          Confirm | Secondary if p.keyboard => {
            let key = if button == Secondary { '\x13' } else { p.pick()? };
            return Some(if key == '\x13' && matches!(view.prompt, Prompt::Name(_)) { '\n' } else { key });
          }
          Back => {
            self.panel = None;
            if matches!(view.prompt, Prompt::Delete | Prompt::Discard) { return Some('n'); }
          }
          Confirm => {
            let key = p.choices[p.cursor].action(p.swapped).1;
            self.panel = None;
            return Some(key);
          }
          _ => {}
        }
        return None;
      }
      match button {
        Up => Some('w'), Down => Some('s'), Left => Some('a'), Right => Some('d'),
        Confirm => Some(match v.place { Observatory => 'r', Settings => return self.button(Menu, v, view), _ => 'e' }),
        Back => Some(match v.place {
          Home => 'c',
          Library | Workshop if view.mode != Mode::Room || view.path != Path::ROOT => 'b',
          _ => 'q',
        }),
        Secondary => Some(match v.place {
          Home => 'c', Arcade => 'g', Observatory => 'r', _ => return self.button(Menu, v, view),
        }),
        Menu => None,
      }
    }

    // Only controller-originated prompts capture digits. Raw text entry keeps
    // all command letters and numbers literal until the user requests the pad.
    pub fn follow(&mut self, v: Village, view: &View) {
      if v.place != Place::Workshop { return; }
      match view.prompt {
        Prompt::Name(_) | Prompt::Edit => {
          if self.panel.is_none() { self.panel = Some(Panel::keyboard(v.swapped)); }
        }
        Prompt::Delete | Prompt::Discard => self.panel = Some(Panel::menu(v, view)),
        Prompt::None => self.panel = None,
      }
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
  #[cfg(any(feature = "desktop", test))]
  restoring: Option<Bookmark>,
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
      #[cfg(any(feature = "desktop", test))]
      restoring: None,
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
  pub fn activate(&mut self, v: Village, marks: &[Bookmark; 2]) -> Op {
    self.enter(desktop::REGISTRY[v.door].access == desktop::Access::Write);
    self.view.quick = v.quick;
    let mark = if v.remember { marks[self.writable as usize] } else { Bookmark::ROOT };
    self.restoring = Some(mark);
    self.focus = mark.selected;
    self.list(mark.directory)
  }

  #[cfg(any(feature = "desktop", test))]
  pub fn suspend(&mut self, v: &mut Village, marks: &mut [Bookmark; 2]) -> Option<Op> {
    let op = self.leave(v)?;
    if v.remember {
      let selected = self.selected_path();
      let page = if self.view.mode == Mode::Reader && selected.is_some() { self.view.page.number } else { 0 };
      marks[self.writable as usize] = Bookmark { directory: self.view.path, selected, page };
    }
    Some(op)
  }

  #[cfg(any(feature = "desktop", test))]
  pub fn desktop_key(&mut self, key: char) -> Option<Op> {
    let open = self.view.quick && key == 'e' && self.view.mode == Mode::Room && self.view.prompt == Prompt::None;
    let op = self.key(key);
    if open && self.view.mode == Mode::Menu { self.input(Command::Select) } else { op }
  }

  // Rebuild the reader's lazy page offsets without monopolizing core zero.
  #[cfg(any(feature = "desktop", test))]
  pub fn resume_page(&mut self) -> bool {
    if self.view.mode != Mode::Reader { return false; }
    let Some(mark) = self.restoring else { return false; };
    if self.view.page.more && self.view.page.number < mark.page {
      self.view.page = self.reader.next();
      return true;
    }
    self.restoring = None;
    false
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
    if !self.leaving {
      if self.restoring.is_some() && matches!(report.op, Op::List(..))
        && matches!(report.result, Err(fs::Error::Missing | fs::Error::NotDirectory)) {
        self.restoring = None;
        self.focus = None;
        return Some(self.list(Path::ROOT));
      }
      let next = self.complete(report);
      if next.is_none() && self.view.mode == Mode::Room && let Some(mark) = self.restoring.take()
        && mark.page != 0 && let Some(path) = mark.selected && Some(path) == self.selected_path()
        && self.view.entries[self.view.selected].is_some_and(|item| item.kind != Kind::Directory) {
        self.restoring = Some(mark);
        self.view.busy = true;
        return Some(Op::Open(path, false));
      }
      return next;
    }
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
    #[cfg(any(feature = "desktop", test))]
    { self.restoring = None; }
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
    next.quick = old.quick;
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

  fn marked() -> [[u8; 512]; 3] {
    let mut sectors = [[0; 512]; 3];
    sectors[0][..19].copy_from_slice(b"HOS village disk v1");
    sectors
  }

  #[test]
  fn controller_context_filters_actions_and_defaults_to_cancel() {
    use pad::{Button::*, Pad};
    let mut v = Village { place: Place::Workshop, ..Village::START };
    let mut view = View::new();
    view.free = Some(512);
    view.carrying = true;
    view.path = Path::parse("/Guides").unwrap();
    view.len = 1;
    let labels = |v, view: &View| {
      let menu = Panel::menu(v, view);
      assert!((1..=12).contains(&menu.len));
      (0..menu.len).map(|i| menu.label(i)).collect::<Vec<_>>()
    };
    view.entries[0] = Some(Info::fixture("Book", Kind::File, 1));
    let options = labels(v, &view);
    assert_eq!(options.len(), 12);
    for option in ["Copy file", "Delete...", "Move", "Paste as", "Parent directory"] {
      assert!(options.contains(&option));
    }
    assert_eq!(labels(Village { place: Place::Library, ..v }, &view),
      ["Inspect", "Parent directory", "Refresh", "Return to village"]);
    view.path = Path::ROOT;
    view.entries[0] = Some(Info::fixture("quest", Kind::File, 1));
    assert!(!labels(v, &view).contains(&"Move"));
    view.mode = Mode::Reader;
    for (name, kind, binary, editable) in [("quest", Kind::File, false, false), ("text", Kind::File, false, true),
      ("sealed", Kind::ReadOnly, false, false), ("raw", Kind::File, true, false)] {
      view.entries[0] = Some(Info::fixture(name, kind, 1));
      view.page.binary = binary;
      assert_eq!(labels(v, &view).contains(&"Edit text"), editable);
    }
    let mut pad = Pad::default();
    for prompt in [Prompt::Delete, Prompt::Discard] {
      view.prompt = prompt;
      pad.follow(v, &view);
      assert_eq!(pad.button(Confirm, v, &view), Some('n'));
      pad.follow(v, &view);
      assert_eq!(pad.button(Down, v, &view), None);
      assert_eq!(pad.button(Confirm, v, &view), Some('Y'));
    }
    view.prompt = Prompt::None;
    for place in [Place::Home, Place::Settings, Place::Arcade, Place::Observatory] {
      v.place = place;
      assert!(labels(v, &view).iter().all(|s| s.len() <= 22));
    }
  }

  #[test]
  fn controller_keyboard_preserves_literal_input_and_mapping_across_sessions() {
    use pad::{Button::*, Pad};
    let mut v = Village { place: Place::Workshop, remember: true, ..Village::START };
    let mut marks = [Bookmark::ROOT; 2];
    let mut pad = Pad::default();
    let mut view = View::new();
    view.prompt = Prompt::Name(Change::Create(Kind::File));
    for key in "0123456789WASD!q".chars() { assert_eq!(pad.uart(key, v, &view, 0, 300), Some(key)); }
    assert_eq!(pad.uart('\x07', v, &view, 0, 300), None);
    assert_eq!(pad.button(Confirm, v, &view), Some('a'));
    pad.button(Up, v, &view);
    assert_eq!(pad.button(Confirm, v, &view), None);
    pad.button(Down, v, &view);
    assert_eq!(pad.button(Confirm, v, &view), Some('A'));
    assert_eq!(pad.button(Secondary, v, &view), Some('\n'));
    view.prompt = Prompt::Edit;
    assert_eq!(pad.button(Secondary, v, &view), Some('\x13'));
    assert_eq!(pad.button(Back, v, &view), Some('\x08'));
    for (i, expected) in ['\x08','\x02','\x06','\n','\t','\x01','\x05','\x13','\x1b'].into_iter().enumerate() {
      pad.panel.as_mut().unwrap().cursor = i + 51;
      assert_eq!(pad.button(Confirm, v, &view), Some(expected));
    }
    let mut printable = [false; 95];
    for upper in [false, true] {
      for cursor in 0..50 {
        let keys = pad.panel.as_mut().unwrap();
        keys.upper = upper;
        keys.cursor = cursor;
        let ch = pad.button(Confirm, v, &view).unwrap();
        printable[ch as usize - 32] = true;
      }
    }
    assert!(printable.into_iter().all(|present| present));
    pad.button(Menu, v, &view);
    assert!(pad.panel.is_none());
    Session::settings(&mut v, &mut marks, 'z');
    let bytes = Session::encode(Session::capture(v, marks), 1);
    let mut restored = Village::START;
    Session::decode(&bytes).unwrap().1.unwrap().restore(&mut restored);
    assert!(restored.swapped);
    assert_eq!(pad.uart('3', restored, &view, 0, 300), Some('e'));
    assert_eq!(pad.uart('1', restored, &view, 0, 300), Some('c'));
  }

  #[test]
  fn controller_repeat_rebases_cancels_and_expires_under_pressure() {
    use pad::{Button::*, Pad};
    let v = Village::START;
    let view = View::new();
    let mut pad = Pad::default();
    assert!(size_of::<Pad>() <= 128);
    assert_eq!(pad.uart('W', v, &view, 0, 300), Some('w'));
    assert_eq!(pad.deadline(), Some(100));
    assert_eq!(pad.due(99, 300), None);
    for at in [1000, 1030, 1060, 1090, 1120] {
      assert_eq!(pad.due(at, 300), Some(Up));
      assert_eq!(pad.due(at, 300), None);
    }
    assert_eq!(pad.deadline(), None);
    pad.uart('A', v, &view, u64::MAX, 300);
    assert_eq!(pad.deadline(), None);
    pad.uart('D', v, &view, (1 << 56) - 1, 300);
    assert_eq!(pad.deadline(), None);
    pad.panel = Some(Panel::keyboard(false));
    for i in 0..10000 {
      pad.uart('S', v, &view, i, 300);
      pad.uart('!', v, &view, i + 100, 300);
      assert_eq!(pad.deadline(), None);
      pad.button(if i % 3 == 0 { Left } else { Right }, v, &view);
      assert!(pad.panel.unwrap().cursor < 60);
    }
    pad.uart('W', v, &view, 0, 300);
    pad.uart('0', v, &view, 100, 300);
    assert!(pad.panel.is_none() && pad.due(100, 300).is_none());
  }

  #[test]
  fn session_canonical_format_rejects_damage_and_invalid_fields() {
    let mut disk = marked();
    assert_eq!(Session::load(&disk), (0, None, true));
    assert_eq!(Session::load(&disk[..2]), (0, None, false));
    let directory = Path::parse("/Guides").unwrap();
    let selected = Some(directory.child("Book.txt").unwrap());
    let marks = [Bookmark { directory, selected, page: 512 }, Bookmark::ROOT];
    let v = Village { door: 4, remember: true, quick: true, bright: true, ..Village::START };
    let snapshot = Session::capture(v, marks);
    let good = Session::encode(snapshot, 1);
    disk[2] = good;
    assert_eq!(Session::load(&disk), (1, snapshot, true));
    let mut restored = Village::START;
    snapshot.unwrap().restore(&mut restored);
    assert_eq!(restored, v);
    disk[1] = Session::encode(None, 2);
    assert_eq!(Session::load(&disk), (2, None, true));
    for i in 0..512 {
      disk[1][i] ^= 1;
      assert_eq!(Session::load(&disk), (1, snapshot, i >= 6));
      disk[1][i] ^= 1;
      disk[0][i] ^= 1;
      assert_eq!(Session::load(&disk), (0, None, false));
      disk[0][i] ^= 1;
    }
    for (i, byte) in [(4, b'2'), (6, 17), (7, 5), (8, 0), (16, b'.'), (113, b'Z'),
                      (208, 1), (209, 3), (403, 1), (504, 1)] {
      let mut invalid = good;
      invalid[i] = byte;
      let sum = Session::checksum(&invalid[..508]);
      invalid[508..].copy_from_slice(&sum.to_le_bytes());
      assert_eq!(Session::decode(&invalid), None, "byte {i}");
    }
    disk[2] = Session::encode(snapshot, u64::MAX);
    assert_eq!(Session::load(&disk), (u64::MAX, snapshot, false));
    disk[2] = Session::encode(snapshot, 4);
    assert_eq!(Session::load(&disk), (2, None, true));
  }

  #[test]
  fn repeated_session_commits_are_bounded_and_survive_torn_updates() {
    assert!(size_of::<Session>() <= 448);
    let mut disk = marked();
    let mut v = Village::START;
    let mut marks = [Bookmark::ROOT; 2];
    v.walk('c'); v.walk('e');
    assert_eq!(v.place, Place::Settings);
    assert_eq!(Session::capture(v, marks), None);
    for k in "pti?q".chars() { Session::settings(&mut v, &mut marks, k); }
    assert!(v.quick && v.bright && v.remember && v.place == Place::Home);
    for (key, door) in [('d', 1), ('s', 2), ('w', 0), ('a', 0)] {
      v.walk('c'); v.walk(key); assert_eq!(v.door, door);
    }
    for n in 1..=4096 {
      v.door = n % 5;
      let current = Session::capture(v, marks);
      let slot = 1 + n % 2;
      let next = Session::encode(current, n as u64);
      disk[slot][..256].copy_from_slice(&next[..256]);
      assert_eq!(Session::load(&disk).0, n as u64 - 1);
      disk[slot] = next;
      assert_eq!(Session::load(&disk), (n as u64, current, true));
    }
    marks[0].directory = Path::parse("/Guides").unwrap();
    Session::settings(&mut v, &mut marks, 'x');
    assert_eq!(marks, [Bookmark::ROOT; 2]);
    Session::settings(&mut v, &mut marks, 'p');
    assert_eq!(Session::capture(v, marks), None);
  }

  #[test]
  fn restore_never_opens_a_replacement_slot_or_a_directory() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    let book = Path::parse("/Book").unwrap();
    let mark = Bookmark { directory: Path::ROOT, selected: Some(book), page: 2 };
    for (name, kind, reopen) in [("Other", Kind::File, false), ("Book", Kind::Directory, false),
                                ("Book", Kind::File, true)] {
      let mut v = Village { remember: true, place: Place::Library, ..Village::START };
      let op = b.activate(v, &[mark, Bookmark::ROOT]);
      let respond = |b: &mut Browser<'_>, v: &mut Village, op, result| {
        b.reply(v, Report { op, result, io: fs::IoStats::default() })
      };
      let op = respond(&mut b, &mut v, op, Ok(Value::Done)).unwrap();
      let mut op = respond(&mut b, &mut v, op, space(8)).unwrap();
      for entry in [Some(Info::fixture("First", Kind::File, 0)), Some(Info::fixture(name, kind, 0)), None] {
        op = respond(&mut b, &mut v, op, Ok(Value::Entry(entry))).unwrap();
      }
      let next = respond(&mut b, &mut v, op, space(8));
      assert_eq!(b.view.selected, usize::from(name == "Book"));
      assert_eq!(b.view.busy, reopen);
      if reopen {
        assert!(matches!(next, Some(Op::Open(path, false)) if path == book));
        b.fail("Read failed");
      } else { assert!(next.is_none()); }
      let op = b.leave(&mut v).unwrap();
      assert!(respond(&mut b, &mut v, op, Ok(Value::Done)).is_none());
    }
  }

  #[test]
  fn browser_activation_rebinds_names_and_missing_rooms_fall_back_once() {
    let mut store = Store::default();
    let mut b = Browser::new(&mut store).unwrap();
    let mut marks = [Bookmark::ROOT; 2];
    let mut v = Village { remember: true, place: Place::Library, ..Village::START };
    listing(&mut b, Refresh, &["One", "Two"], 7);
    b.view.quick = true;
    b.desktop_key('d');
    assert!(matches!(b.desktop_key('e'), Some(Op::Space)));
    b.fail("Cancelled");
    let op = b.suspend(&mut v, &mut marks).unwrap();
    assert_eq!(marks[0].selected.unwrap().as_str(), "/Two");
    assert_eq!(marks[1], Bookmark::ROOT);
    b.reply(&mut v, Report { op, result: Ok(Value::Done), io: fs::IoStats::default() });
    v.place = Place::Library;
    marks[0].directory = Path::parse("/Missing").unwrap();
    let op = b.activate(v, &marks);
    let op = reply(&mut b, op, Ok(Value::Done)).unwrap();
    let op = reply(&mut b, op, space(7)).unwrap();
    let report = |op| Report { op, result: Err(fs::Error::Missing), io: fs::IoStats::default() };
    assert!(matches!(b.reply(&mut v, report(op)), Some(Op::Space)));
    assert_eq!(b.destination, Path::ROOT);
    assert!(b.reply(&mut v, report(Op::List(Path::ROOT, 0))).is_none());
    assert!(!b.resume_page());
    b.view.mode = Mode::Reader;
    b.view.page = b.reader.open(&[b'\n'; 8192]).unwrap();
    b.restoring = Some(Bookmark { page: 512, ..Bookmark::ROOT });
    for i in 2..=512 { assert!(b.resume_page()); assert_eq!(b.view.page.number, i); }
    assert!(!b.resume_page());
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
