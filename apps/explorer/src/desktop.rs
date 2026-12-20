// SPDX-License-Identifier: MIT OR Apache-2.0

//! Core-zero desktop policy. One foreground application owns input and display.
//! Services are cooperative checks on linked code, not process isolation.

use super::{Bookmark, Browser, Object, Place, Prompt, Session, View, Village, pad::Pad};
use crate::{adventure::{Controls, Game, State, Stores}, ecs::Store, fs::{Op, Report},
  library::Renderer, sim::Clock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access { None, Read, Write, Checkpoint }

pub(crate) struct Spec {
  pub place: Place,
  pub name: &'static str,
  pub entry: &'static str,
  pub resources: &'static str,
  pub access: Access,
  timer: bool,
  counters: bool,
}

// Door numbers are persisted. Never reorder these entries without migrating sessions.
pub(crate) const REGISTRY: [Spec; 5] = [
  Spec { place: Place::Library, name: "LIBRARY", entry: "Enter Library", resources: "HOSFS RO",
    access: Access::Read, timer: false, counters: false },
  Spec { place: Place::Workshop, name: "WORKSHOP", entry: "Enter Workshop", resources: "HOSFS RW",
    access: Access::Write, timer: false, counters: false },
  Spec { place: Place::Arcade, name: "ARCADE", entry: "Enter Arcade", resources: "SAVE TIMER",
    access: Access::Checkpoint, timer: true, counters: false },
  Spec { place: Place::Observatory, name: "OBSERVATORY", entry: "Enter Observatory", resources: "COUNTERS",
    access: Access::None, timer: false, counters: true },
  Spec { place: Place::Settings, name: "SETTINGS", entry: "Enter Settings", resources: "PREFS",
    access: Access::None, timer: false, counters: false },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase { Ready, Starting, Active, Stopping, Suspended, Failed, Unavailable }

impl Phase {
  pub fn label(self) -> &'static str {
    match self {
      Self::Ready => "READY", Self::Starting => "STARTING", Self::Active => "ACTIVE",
      Self::Stopping => "STOPPING", Self::Suspended => "SUSPENDED", Self::Failed => "FAILED",
      Self::Unavailable => "UNAVAILABLE",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Storage { Free, Browser(Place), Checkpoint, Session, Locked }

pub(crate) trait Services {
  fn submit(&mut self, op: Op) -> bool;
  fn checkpoint(&mut self, save: Option<State>) -> Result<(), &'static str>;
  fn counters(&mut self) -> [usize; 7];
}

pub(crate) enum Event<'r> {
  Input(char), Repeat, Timer, AlarmFailed,
  Filesystem(&'r mut Option<Report>), Checkpoint(Result<Option<State>, &'static str>), CheckpointLocked,
}

struct Arcade<'a> { game: Game<'a>, clock: Clock, controls: Controls }

pub(crate) struct Desktop<'a> {
  pub village: Village,
  pub marks: [Bookmark; 2],
  browser: Option<Browser<'a>>,
  arcade: Option<Arcade<'a>>,
  pad: Pad,
  hz: u32,
  storage: Storage,
  // Publish a suspended bookmark only after the unmount callback succeeds.
  pending_mark: Option<Bookmark>,
  surface: View,
}

impl<'a> Desktop<'a> {
  pub fn new(store: &'a mut Store<Object>, stores: &'a mut Stores, hz: u32) -> Self {
    let browser = Browser::new(store).ok();
    let arcade = Clock::new(hz).ok().and_then(|clock| Game::new(stores).ok().map(|game|
      Arcade { game, clock, controls: Controls::default() }));
    let mut village = Village::START;
    for (spec, phase) in REGISTRY.iter().zip(&mut village.phases) {
      if (spec.timer && arcade.is_none()) || (matches!(spec.access, Access::Read | Access::Write) && browser.is_none()) {
        *phase = Phase::Unavailable;
      }
    }
    Self { browser, arcade, village, marks: [Bookmark::ROOT; 2], pad: Pad::default(), hz,
      storage: Storage::Free, pending_mark: None, surface: View::new() }
  }

  fn spec(&self) -> Option<&'static Spec> {
    REGISTRY.get(self.village.door).filter(|spec| spec.place == self.village.place)
  }

  pub fn busy(&self) -> bool {
    matches!(self.storage, Storage::Session | Storage::Checkpoint)
      || self.browser.as_ref().is_some_and(|b| b.view().busy)
  }

  pub fn begin_session(&mut self) -> bool {
    if self.storage != Storage::Free { return false; }
    self.storage = Storage::Session;
    true
  }

  pub fn end_session(&mut self, available: bool) {
    if self.storage != Storage::Session { return; }
    self.storage = Storage::Free;
    self.village.available = available;
  }

  pub fn deadline(&self) -> Option<u64> {
    let game = self.spec().filter(|s| s.timer).and_then(|_| self.arcade.as_ref()?.clock.deadline());
    if self.busy() { game } else { game.into_iter().chain(self.pad.deadline()).min() }
  }

  fn active(&mut self) {
    self.village.phases[self.village.door] = Phase::Active;
    self.village.launches = self.village.launches.saturating_add(1);
  }

  fn home(&mut self, phase: Phase) {
    self.village.phases[self.village.door] = phase;
    self.village.place = Place::Home;
    self.village.apps = false;
    self.pad = Pad::default();
  }

  fn failed(&mut self, message: &'static str) {
    let v = &mut self.village;
    v.failures = v.failures.saturating_add(1);
    v.failure = Some(message);
    let unavailable = v.phases[v.door] == Phase::Unavailable;
    self.home(if unavailable { Phase::Unavailable } else { Phase::Failed });
  }

  fn launch(&mut self, services: &mut impl Services) {
    let Some(spec) = self.spec() else { return; };
    if self.village.phases[self.village.door] == Phase::Unavailable {
      self.failed(if spec.timer { "Arcade unavailable - clock or ECS" } else { "Browser unavailable - ECS" });
      return;
    }
    self.village.phases[self.village.door] = Phase::Starting;
    if matches!(spec.access, Access::Read | Access::Write) {
      if self.storage == Storage::Locked { return self.failed("Storage locked - reboot"); }
      if self.storage != Storage::Free { return self.failed("Storage busy - E retry"); }
      self.storage = Storage::Browser(spec.place);
      let op = self.browser.as_mut().unwrap().activate(self.village, &self.marks);
      self.browser_progress(Some(op), services);
    } else {
      if spec.counters { self.village.counters = services.counters(); }
      self.active();
    }
  }

  fn permits(&self, op: &Op) -> bool {
    let Some(spec) = self.spec() else { return false; };
    self.storage == Storage::Browser(spec.place) && self.browser.as_ref().is_some_and(|b| b.allows(op))
      && match spec.access {
        Access::Read => super::permitted(op) || matches!(op, Op::Unmount),
        Access::Write => true,
        _ => false,
      }
  }

  fn browser_progress(&mut self, next: Option<Op>, services: &mut impl Services) {
    if let Some(op) = next {
      let error = if !self.permits(&op) { "Access denied" }
        else if services.submit(op) { return; } else { "Storage queue full" };
      self.browser.as_mut().unwrap().fail(error);
    }
    let b = self.browser.as_mut().unwrap();
    let door = self.village.door;
    match self.village.phases[door] {
      Phase::Starting if !b.mounted => {
        self.storage = Storage::Free;
        let message = match b.view().notice {
          Some("No media - R retry") => "No media - E retry",
          Some("Invalid HOSFS - R retry") => "Invalid HOSFS - E retry",
          Some(reason) => reason,
          None => "Mount failed - E retry",
        };
        self.failed(message);
      }
      Phase::Starting if b.generation.is_none() && b.view().notice.is_some() => {
        // Mount succeeded but the initial listing failed. Roll it back before
        // releasing the exclusive volume, even for synchronous queue failure.
        self.village.failure = b.view().notice;
        self.village.phases[door] = Phase::Stopping;
        let op = b.leave(&mut self.village);
        self.browser_progress(op, services);
      }
      Phase::Starting => self.active(),
      Phase::Stopping if b.mounted => {
        self.pending_mark = None;
        self.village.phases[door] = Phase::Active;
      }
      Phase::Stopping => {
        self.storage = Storage::Free;
        let mark = self.pending_mark.take();
        if let Some(reason) = self.village.failure { return self.failed(reason); }
        self.marks[b.writable as usize] = mark.unwrap_or(Bookmark::ROOT);
        self.home(if mark.is_some() { Phase::Suspended } else { Phase::Ready });
      }
      _ => {}
    }
    if self.pad.panel.is_some_and(|p| p.keyboard) {
      self.pad.follow(self.village, self.browser.as_ref().unwrap().view());
    }
  }

  fn action(&mut self, key: char, now: u64, services: &mut impl Services) {
    use Place::*;
    if self.village.place == Home {
      self.village.failure = None;
      self.village.walk(key);
      if self.village.place != Home { self.launch(services); }
      return;
    }
    let Some(spec) = self.spec() else { return; };
    let exit = matches!(key, 'q' | 'Q');
    match spec.place {
      Library | Workshop => {
        let b = self.browser.as_mut().unwrap();
        // A failed launch with a rejected rollback owns only the unmount retry.
        if self.village.failure.is_some() && !exit { return; }
        let next = if exit && b.view().prompt == Prompt::None {
          self.village.phases[self.village.door] = Phase::Stopping;
          let mut marks = self.marks;
          let op = b.suspend(&mut self.village, &mut marks);
          if key == 'q' && self.village.remember && op.is_some() {
            self.pending_mark = Some(marks[b.writable as usize]);
          }
          op
        } else { b.desktop_key(key) };
        self.browser_progress(next, services);
      }
      Arcade => {
        let arcade = self.arcade.as_mut().unwrap();
        if exit {
          arcade.clock.pause();
          if key == 'Q' {
            arcade.game.restore(State::INITIAL);
            arcade.controls = Controls::default();
          }
          self.home(if key == 'q' { Phase::Suspended } else { Phase::Ready });
        } else {
          let storage = &mut self.storage;
          arcade.controls.key(&mut arcade.game, &mut arcade.clock, now, key, |save| {
            if spec.access != Access::Checkpoint || *storage != Storage::Free { return Err("VOLUME BUSY"); }
            services.checkpoint(save)?;
            *storage = Storage::Checkpoint;
            Ok(())
          });
        }
      }
      _ if exit => self.home(Phase::Ready),
      Observatory if spec.counters => match key {
        'a' => self.village.apps = !self.village.apps,
        'r' => { self.village.apps = false; self.village.counters = services.counters(); }
        _ => {}
      },
      Settings => {
        Session::settings(&mut self.village, &mut self.marks, key);
        if key == 'x' || !self.village.remember {
          for (phase, app) in self.village.phases.iter_mut().zip(REGISTRY.iter()) {
            if *phase == Phase::Suspended && matches!(app.access, Access::Read | Access::Write) {
              *phase = Phase::Ready;
            }
          }
        }
      }
      _ => {}
    }
  }

  pub fn event(&mut self, event: Event<'_>, now: u64, services: &mut impl Services) {
    match event {
      Event::AlarmFailed => {
        self.pad.release();
        if let Some(arcade) = &mut self.arcade { arcade.clock.pause(); }
      }
      Event::Timer => {
        if self.spec().is_some_and(|s| s.timer) && let Some(a) = &mut self.arcade
          && a.clock.advance(now, |action| a.game.step(action)).is_err() { a.clock.pause(); }
      }
      Event::Filesystem(report) => {
        if self.storage != Storage::Browser(self.village.place) { return; }
        let b = self.browser.as_mut().unwrap();
        if !b.view().busy { return; }
        let Some(report) = report.take() else { return; };
        let next = b.reply(&mut self.village, report);
        self.browser_progress(next, services);
      }
      Event::Checkpoint(_) | Event::CheckpointLocked => {
        if self.storage != Storage::Checkpoint || self.village.place != Place::Arcade { return; }
        let a = self.arcade.as_mut().unwrap();
        if !a.controls.busy() { return; }
        if let Event::Checkpoint(result) = event {
          a.controls.finish(&mut a.game, result);
          self.storage = Storage::Free;
        } else {
          // A failed release leaves ownership uncertain until reboot.
          a.controls.finish(&mut a.game, Err("UNMOUNT FAILED"));
          self.storage = Storage::Locked;
          self.village.storage_locked = true;
          self.village.available = false;
        }
      }
      Event::Input(_) | Event::Repeat if self.busy() => {}
      Event::Input(_) | Event::Repeat => {
        let v = self.village;
        let view = self.browser.as_ref().map_or(&self.surface, Browser::view);
        let from_panel = self.pad.panel.is_some();
        let key = if let Event::Input(key) = event {
          self.pad.uart(key, v, view, now, self.hz)
        } else if let Some(button) = self.pad.due(now, self.hz) {
          self.pad.button(button, v, view)
        } else { return; };
        if v.place == Place::Arcade && self.pad.panel.is_some() { self.arcade.as_mut().unwrap().clock.pause(); }
        if let Some(key) = key {
          self.action(key, now, services);
          if from_panel && let Some(b) = &self.browser { self.pad.follow(self.village, b.view()); }
        }
      }
    }
  }

  pub fn resume_page(&mut self) -> bool {
    matches!(self.storage, Storage::Browser(_)) && self.browser.as_mut().is_some_and(Browser::resume_page)
  }

  pub fn present(&mut self, screen: &mut Renderer) -> bool {
    if self.busy() { return false; }
    if let Some(panel) = self.pad.panel {
      self.surface = if matches!(self.storage, Storage::Browser(_)) { *self.browser.as_ref().unwrap().view() }
        else { View::new() };
      self.surface.panel = Some(panel);
    } else if self.village.place == Place::Arcade {
      let a = self.arcade.as_ref().unwrap();
      return screen.submit_game(a.controls.view(&a.game), a.clock.deadline().is_some());
    } else if let Storage::Browser(_) = self.storage {
      return screen.submit(self.browser.as_ref().unwrap().view());
    } else {
      self.surface = View::new();
      self.surface.village = Some(self.village);
    }
    screen.submit(&self.surface)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{explorer::Mode, fs::{self, Change, Info, Kind, Path, Value}};
  use std::time::{Duration, Instant};

  #[derive(Default)]
  struct Fake {
    pending: Option<Op>,
    submissions: usize,
    reject_next: bool,
    checkpoints: Vec<Option<State>>,
    checkpoint_error: Option<&'static str>,
    samples: usize,
  }

  impl Services for Fake {
    fn submit(&mut self, op: Op) -> bool {
      assert!(self.pending.is_none(), "two filesystem requests in flight");
      self.submissions += 1;
      if core::mem::take(&mut self.reject_next) { return false; }
      self.pending = Some(op);
      true
    }

    fn checkpoint(&mut self, save: Option<State>) -> Result<(), &'static str> {
      assert!(self.pending.is_none());
      self.checkpoints.push(save);
      self.checkpoint_error.take().map_or(Ok(()), Err)
    }

    fn counters(&mut self) -> [usize; 7] {
      self.samples += 1;
      core::array::from_fn(|i| self.samples * 10 + i)
    }
  }

  fn run(hz: u32, test: impl FnOnce(&mut Desktop<'_>, &mut Fake)) {
    let mut objects = Store::default();
    let mut stores = Stores::default();
    test(&mut Desktop::new(&mut objects, &mut stores, hz), &mut Fake::default());
  }

  fn keys(d: &mut Desktop<'_>, f: &mut Fake, input: &str) {
    for key in input.chars() { d.event(Event::Input(key), 0, f); }
  }

  fn report(op: Op, result: Result<Value, fs::Error>) -> Report {
    Report { op, result, io: fs::IoStats::default() }
  }

  fn reply(d: &mut Desktop<'_>, f: &mut Fake, result: Result<Value, fs::Error>) {
    assert!(d.busy());
    let mut slot = Some(report(f.pending.take().expect("missing request"), result));
    d.event(Event::Filesystem(&mut slot), 0, f);
    assert!(slot.is_none(), "owner did not consume report");
  }

  fn space(d: &mut Desktop<'_>, f: &mut Fake) {
    assert!(matches!(f.pending, Some(Op::Space)));
    reply(d, f, Ok(Value::Space(fs::Space { generation: Some(7), free: 30, largest: 30,
      runs: 1, degraded: false, allocation_probes: 0 })));
  }

  fn mount(d: &mut Desktop<'_>, f: &mut Fake, door: usize) {
    assert_eq!(d.village.door, door);
    assert_eq!(d.village.phases[door], Phase::Starting);
    assert!(matches!(f.pending, Some(Op::Mount(_))));
    reply(d, f, Ok(Value::Done));
    space(d, f);
    for (i, name) in [Some("book"), Some("quest"), None].into_iter().enumerate() {
      assert!(matches!(f.pending, Some(Op::List(Path::ROOT, n)) if n == i));
      let entry = name.map(|s| {
        let mut info = Info::fixture(s, Kind::File, 3);
        info.slot = (i + 1) as u8;
        info
      });
      reply(d, f, Ok(Value::Entry(entry)));
    }
    space(d, f);
    assert_eq!(d.village.phases[door], Phase::Active);
    assert!(!d.busy() && f.pending.is_none());
    assert!(!d.begin_session());
  }

  fn unmount(d: &mut Desktop<'_>, f: &mut Fake, result: Result<Value, fs::Error>) {
    assert_eq!(d.village.phases[d.village.door], Phase::Stopping);
    assert!(matches!(f.pending, Some(Op::Unmount)));
    assert!(!d.begin_session());
    reply(d, f, result);
  }

  fn state(d: &Desktop<'_>) -> State { d.arcade.as_ref().unwrap().game.state() }

  fn message(d: &Desktop<'_>) -> &'static str {
    let a = d.arcade.as_ref().unwrap();
    a.controls.view(&a.game).message
  }

  #[test]
  fn persisted_doors_and_capabilities_are_stable() {
    use Place::*;
    assert_eq!(REGISTRY.each_ref().map(|s| (s.place, s.name, s.entry, s.resources, s.access, s.timer, s.counters)), [
      (Library, "LIBRARY", "Enter Library", "HOSFS RO", Access::Read, false, false),
      (Workshop, "WORKSHOP", "Enter Workshop", "HOSFS RW", Access::Write, false, false),
      (Arcade, "ARCADE", "Enter Arcade", "SAVE TIMER", Access::Checkpoint, true, false),
      (Observatory, "OBSERVATORY", "Enter Observatory", "COUNTERS", Access::None, false, true),
      (Settings, "SETTINGS", "Enter Settings", "PREFS", Access::None, false, false),
    ]);
    use Phase::*;
    assert_eq!([Ready, Starting, Active, Stopping, Suspended, Failed, Unavailable].map(Phase::label),
      ["READY", "STARTING", "ACTIVE", "STOPPING", "SUSPENDED", "FAILED", "UNAVAILABLE"]);
  }

  #[test]
  fn session_browser_and_callback_ownership_are_exclusive() {
    run(1000, |d, f| {
      assert!(d.begin_session() && d.busy() && !d.begin_session());
      keys(d, f, "de");
      let mut stray = Some(report(Op::Unmount, Ok(Value::Done)));
      d.event(Event::Filesystem(&mut stray), 0, f);
      d.event(Event::Checkpoint(Err("late")), 0, f);
      assert!(stray.is_some() && d.busy());
      assert_eq!(d.village, Village::START);
      d.end_session(false);
      assert!(!d.busy() && !d.village.available);
      keys(d, f, "eqde");
      assert_eq!(f.submissions, 1);
      assert!(!d.begin_session());
      d.end_session(true);
      d.event(Event::Filesystem(&mut None), 0, f);
      assert!(d.busy() && !d.village.available);
      mount(d, f, 0);
      d.event(Event::Filesystem(&mut stray), 0, f);
      assert!(stray.is_some());
      keys(d, f, "Q");
      unmount(d, f, Ok(Value::Done));
      assert!(d.begin_session());
      d.end_session(true);
      assert!(d.village.available);
    });
  }

  #[test]
  fn mount_diagnostics_and_queue_rejection_release_for_retry() {
    run(1000, |d, f| {
      f.reject_next = true;
      keys(d, f, "e");
      assert_eq!(d.village.failure, Some("Storage queue full"));
      for (error, reason) in [(fs::Error::Corrupt, "Invalid HOSFS - E retry"),
        (fs::Error::Device(crate::block::Error::NoMedia), "No media - E retry")] {
        keys(d, f, "e");
        assert_eq!(d.village.failure, None);
        reply(d, f, Err(error));
        assert_eq!((d.village.place, d.village.phases[0], d.village.failure),
          (Place::Home, Phase::Failed, Some(reason)));
        assert!(d.begin_session());
        d.end_session(true);
      }
      assert_eq!((d.village.failures, d.village.launches), (3, 0));
      keys(d, f, "e");
      mount(d, f, 0);
      assert_eq!(d.village.launches, 1);
    });
  }

  #[test]
  fn failed_initial_listing_rolls_back_before_releasing_volume() {
    for reject in [false, true] {
      run(1000, |d, f| {
        keys(d, f, "de");
        reply(d, f, Ok(Value::Done));
        f.reject_next = reject;
        space(d, f);
        if !reject { reply(d, f, Err(fs::Error::Busy)); }
        let reason = if reject { "Storage queue full" } else { "In use - try again" };
        assert_eq!(d.village.failure, Some(reason));
        unmount(d, f, Err(fs::Error::Busy));
        assert!(!d.begin_session() && !d.busy());
        assert_eq!(d.village.place, Place::Workshop);
        keys(d, f, "rf");
        assert!(!d.busy() && f.pending.is_none());
        keys(d, f, "Q");
        unmount(d, f, Ok(Value::Done));
        assert_eq!((d.village.place, d.village.phases[1]), (Place::Home, Phase::Failed));
        assert_eq!((d.village.failure, d.village.failures, d.village.launches), (Some(reason), 1, 0));
        assert!(d.begin_session());
      });
    }
  }

  #[test]
  fn bookmarks_commit_only_on_success_and_settings_forget_only_browsers() {
    run(1000, |d, f| {
      keys(d, f, "cepqae");
      mount(d, f, 0);
      let root = [Bookmark::ROOT; 2];
      f.reject_next = true;
      keys(d, f, "q");
      assert_eq!(d.marks, root);
      assert!(!d.busy() && !d.begin_session());
      keys(d, f, "q");
      assert_eq!(d.marks, root);
      unmount(d, f, Err(fs::Error::Busy));
      assert_eq!(d.browser.as_ref().unwrap().view().notice, Some("Unmount failed - Q retry"));
      assert_eq!(d.marks, root);
      assert_eq!(d.village.phases[0], Phase::Active);
      keys(d, f, "dq");
      assert_eq!(d.marks, root);
      unmount(d, f, Ok(Value::Done));
      assert_eq!(d.marks[0].selected, Some(Path::parse("/quest").unwrap()));
      keys(d, f, "de");
      mount(d, f, 1);
      keys(d, f, "q");
      unmount(d, f, Err(fs::Error::Unmounted));
      assert_eq!(d.marks[1].selected, Some(Path::parse("/book").unwrap()));
      keys(d, f, "cseqce");
      assert_eq!(d.village.phases[..3], [Phase::Suspended; 3]);
      keys(d, f, "x");
      assert_eq!(d.marks, root);
      assert_eq!(d.village.phases[..3], [Phase::Ready, Phase::Ready, Phase::Suspended]);
      assert!(d.village.remember);
      keys(d, f, "p");
      assert!(!d.village.remember);
    });
  }

  #[test]
  fn permissions_follow_foreground_and_draft_commands_are_literal() {
    run(1000, |d, f| {
      let book = Path::parse("/book").unwrap();
      let edit = Op::Change(7, book, Change::Edit);
      assert!(!d.permits(&Op::Space));
      keys(d, f, "e");
      mount(d, f, 0);
      assert!(d.permits(&Op::Open(book, false)));
      assert!(!d.permits(&edit) && !d.permits(&Op::Open(book, true)));
      keys(d, f, "fxiQ");
      assert!(d.permits(&Op::Unmount) && !d.permits(&Op::Space));
      unmount(d, f, Ok(Value::Done));
      keys(d, f, "de");
      mount(d, f, 1);
      assert!(d.permits(&edit));
      assert!(!d.permits(&Op::Change(8, book, Change::Edit)));
      assert!(!d.permits(&Op::Remove(book)) && !d.permits(&Op::Unmount));
      assert!(!d.permits(&Op::Change(7, Path::parse("/quest").unwrap(), Change::Delete)));
      keys(d, f, "dx");
      assert_eq!(d.browser.as_ref().unwrap().view().notice, Some("Reserved for Arcade"));
      keys(d, f, "afqQ123");
      assert_eq!(&d.browser.as_ref().unwrap().view().name[..5], b"qQ123");
      keys(d, f, "\x1b");
      // Seed the file payload without fabricating a live HOSFS lease.
      let b = d.browser.as_mut().unwrap();
      b.view.mode = Mode::Reader;
      b.view.page = b.reader.open(b"old").unwrap();
      keys(d, f, "iqQ0de\x13");
      assert!(matches!(f.pending, Some(Op::Change(7, p, Change::Edit)) if p == book));
      reply(d, f, Err(fs::Error::Changed));
      assert_eq!(d.browser.as_ref().unwrap().view().notice, Some("Stale draft - cannot overwrite"));
      f.reject_next = true;
      keys(d, f, "\x13\x1bn");
      let b = d.browser.as_ref().unwrap();
      assert_eq!(b.reader.bytes(), b"oldqQ0de");
      assert_eq!(b.view().prompt, Prompt::Edit);
      assert_eq!(d.village.phases[1], Phase::Active);
      assert!(!d.begin_session());
      keys(d, f, "\x1bYQ");
      unmount(d, f, Ok(Value::Done));
      assert_eq!(d.village.phases[1], Phase::Ready);
    });
  }

  #[test]
  fn arcade_ticks_only_in_foreground_suspend_retains_and_end_resets() {
    run(1000, |d, f| {
      keys(d, f, "segd");
      assert_eq!(d.deadline(), Some(20));
      d.event(Event::Timer, 19, f);
      assert_eq!(state(d), State::INITIAL);
      d.event(Event::Timer, 20, f);
      let saved = state(d);
      assert_eq!(saved.ticks, 1);
      assert_eq!(d.deadline(), Some(40));
      keys(d, f, "q");
      assert_eq!(d.village.phases[2], Phase::Suspended);
      assert_eq!(d.deadline(), None);
      d.event(Event::Timer, 500, f);
      keys(d, f, "e");
      assert_eq!(state(d), saved);
      assert_eq!(d.deadline(), None);
      d.event(Event::Input('g'), 500, f);
      d.event(Event::Timer, 1000, f);
      assert_eq!(state(d).ticks, 2, "one overdue step per event");
      keys(d, f, "Qe");
      assert_eq!(state(d), State::INITIAL);
      assert_eq!(d.deadline(), None);
      keys(d, f, "Q");
      assert_eq!(d.village.phases[2], Phase::Ready);
    });
  }

  #[test]
  fn save_load_rejection_and_late_callbacks_do_not_cross_sessions() {
    run(1000, |d, f| {
      keys(d, f, "seg");
      d.event(Event::Timer, 20, f);
      let saved = state(d);
      keys(d, f, "kqlQ");
      assert_eq!(f.checkpoints, [Some(saved)]);
      assert!(d.busy() && !d.begin_session());
      assert_eq!(d.deadline(), None);
      assert_eq!(message(d), "SAVING");
      assert!(d.arcade.as_ref().unwrap().controls.busy());
      d.event(Event::Checkpoint(Ok(None)), 30, f);
      assert_eq!(message(d), "SAVED");
      assert!(!d.arcade.as_ref().unwrap().controls.busy());
      assert!(!d.busy());
      keys(d, f, "Qel");
      assert_eq!(message(d), "LOADING");
      assert_eq!(state(d), State::INITIAL);
      d.event(Event::Checkpoint(Ok(Some(saved))), 40, f);
      assert_eq!((state(d), message(d)), (saved, "LOADED"));
      d.event(Event::Checkpoint(Ok(Some(State::INITIAL))), 41, f);
      assert_eq!(state(d), saved);
      f.checkpoint_error = Some("QUEUE FULL");
      keys(d, f, "l");
      assert_eq!(message(d), "QUEUE FULL");
      assert!(!d.busy());
      keys(d, f, "l");
      d.event(Event::Checkpoint(Err("BAD SAVE")), 50, f);
      assert_eq!((state(d), message(d)), (saved, "BAD SAVE"));
      assert_eq!(f.checkpoints, [Some(saved), None, None, None]);
      keys(d, f, "q");
      assert!(d.begin_session());
    });
  }

  #[test]
  fn failed_checkpoint_unmount_quarantines_storage_not_the_desktop() {
    run(1000, |d, f| {
      keys(d, f, "sek");
      d.event(Event::CheckpointLocked, 0, f);
      assert_eq!(message(d), "UNMOUNT FAILED");
      assert!(d.village.storage_locked && !d.village.available);
      assert!(!d.busy() && !d.begin_session());
      d.end_session(true);
      d.event(Event::Checkpoint(Ok(None)), 0, f);
      keys(d, f, "lk");
      assert_eq!(f.checkpoints.len(), 1);
      assert!(!d.busy());
      keys(d, f, "g");
      assert_eq!(d.deadline(), Some(20));
      keys(d, f, "qwe");
      assert_eq!(d.village.place, Place::Home);
      assert!(d.village.failure.is_some());
      keys(d, f, "de");
      assert_eq!(d.village.place, Place::Home);
      assert_eq!(f.submissions, 0);
      keys(d, f, "seqcet");
      assert_eq!(f.samples, 1);
      assert!(d.village.bright && !d.begin_session());
    });
  }

  #[test]
  fn slow_clock_disables_only_arcade_and_failure_count_saturates() {
    run(49, |d, f| {
      assert_eq!(d.village.phases, [Phase::Ready, Phase::Ready, Phase::Unavailable,
        Phase::Ready, Phase::Ready]);
      d.village.failures = u32::MAX - 1;
      keys(d, f, "see");
      assert_eq!(d.village.failure, Some("Arcade unavailable - clock or ECS"));
      assert_eq!(d.village.failures, u32::MAX);
      assert_eq!(d.village.phases[2], Phase::Unavailable);
      assert_eq!(d.deadline(), None);
      keys(d, f, "de");
      assert_eq!(d.village.place, Place::Observatory);
      assert_eq!(d.village.failure, None);
    });
    run(50, |d, f| {
      keys(d, f, "seg");
      assert_eq!(d.deadline(), Some(1));
    });
  }

  #[test]
  fn observatory_toggles_without_sampling_and_refresh_returns_to_counters() {
    run(1000, |d, f| {
      keys(d, f, "sdea");
      assert!(d.village.apps);
      assert_eq!(d.village.counters, [10, 11, 12, 13, 14, 15, 16]);
      keys(d, f, "a");
      assert!(!d.village.apps);
      assert_eq!(f.samples, 1);
      keys(d, f, "ar");
      assert!(!d.village.apps);
      assert_eq!(d.village.counters, [20, 21, 22, 23, 24, 25, 26]);
      keys(d, f, "aq");
      assert!(!d.village.apps);
      assert_eq!((d.village.place, d.village.phases[3]), (Place::Home, Phase::Ready));
      assert_eq!((f.samples, f.submissions), (2, 0));
    });
  }

  #[test]
  fn repeat_game_and_alarm_exhaustion_leave_no_orphan_deadlines() {
    run(1000, |d, f| {
      keys(d, f, "D");
      assert_eq!(d.deadline(), Some(334));
      d.event(Event::Repeat, 333, f);
      assert_eq!(d.deadline(), Some(334));
      d.event(Event::Repeat, 500, f);
      assert_eq!(d.deadline(), Some(600));
      d.event(Event::AlarmFailed, 501, f);
      assert_eq!(d.deadline(), None);
      keys(d, f, "asegD");
      assert_eq!(d.deadline(), Some(20));
      d.event(Event::AlarmFailed, 10, f);
      assert_eq!(d.deadline(), None);
      d.event(Event::Timer, 500, f);
      assert_eq!(state(d), State::INITIAL);
      keys(d, f, "g0");
      assert_eq!(d.deadline(), None);
      keys(d, f, "0");
      d.event(Event::Input('g'), (1 << 56) - 1, f);
      assert_eq!(message(d), "CLOCK ERROR");
      assert_eq!(d.deadline(), None);
    });
  }

  #[test]
  fn real_renderer_routes_foreground_panels_and_incremental_reader_resume() {
    run(1000, |d, f| {
      let mut screen = Renderer::new();
      assert!(d.present(&mut screen));
      assert!(!d.present(&mut screen) && !d.resume_page());
      keys(d, f, "e");
      assert!(!d.present(&mut screen));
      mount(d, f, 0);
      assert!(d.present(&mut screen));
      let b = d.browser.as_mut().unwrap();
      b.view.mode = Mode::Reader;
      b.view.page = b.reader.open(&[b'\n'; 128]).unwrap();
      b.restoring = Some(Bookmark { page: 4, ..Bookmark::ROOT });
      for page in 2..=4 {
        assert!(d.resume_page());
        assert_eq!(d.browser.as_ref().unwrap().view().page.number, page);
        assert!(d.present(&mut screen));
      }
      assert!(!d.resume_page());
      keys(d, f, "0");
      assert!(d.present(&mut screen));
      assert_eq!(d.surface.page.number, 4);
      keys(d, f, "0Q");
      unmount(d, f, Ok(Value::Done));
      assert!(!d.resume_page());
      keys(d, f, "se");
      assert!(d.present(&mut screen));
      keys(d, f, "0");
      assert!(d.present(&mut screen));
      assert!(d.surface.panel.is_some() && d.surface.village.is_none());
      keys(d, f, "0q");
      assert!(d.present(&mut screen));
      assert_eq!(d.surface.village, Some(d.village));
    });
  }

  #[test]
  fn stress_all_doors_with_bounded_service_work_and_native_memory() {
    run(1000, |d, f| {
      let bytes = size_of::<Desktop<'_>>() + size_of::<Store<Object>>() + size_of::<Stores>();
      let start = Instant::now();
      for round in 1..=1000 {
        for (door, route) in ["cae", "de"].into_iter().enumerate() {
          keys(d, f, route);
          mount(d, f, door);
          keys(d, f, "Q");
          unmount(d, f, Ok(Value::Done));
        }
        keys(d, f, "asegQdeaqcetq");
        assert_eq!(d.village.place, Place::Home);
        assert_eq!(d.village.phases, [Phase::Ready; 5]);
        assert_eq!(d.village.launches, round * 5);
        assert_eq!(d.deadline(), None);
        assert!(d.begin_session());
        d.end_session(true);
      }
      let elapsed = start.elapsed();
      eprintln!("5000 desktop switches: {elapsed:?}; desktop + ECS stores: {bytes} bytes");
      assert_eq!((f.submissions, f.samples, d.village.failures), (14000, 1000, 0));
      assert!(f.checkpoints.is_empty());
      // Native debug regression ceilings, not a board timing guarantee.
      assert!(elapsed < Duration::from_secs(3));
      assert!(bytes <= 32 * 1024);
      d.village.launches = u32::MAX;
      keys(d, f, "e");
      assert_eq!(d.village.launches, u32::MAX);
    });
  }
}
