// SPDX-License-Identifier: MIT OR Apache-2.0

//! Statically composed, boot-core cooperative runtime.

pub(crate) mod scheduler;
pub(crate) mod completion;
#[cfg(feature = "channel_test")]
mod channel_test;
mod echo;
#[cfg(feature = "uart_trial")]
pub(crate) mod trial;
#[cfg(feature = "explorer")]
mod explorer;
#[cfg(all(feature = "simulation", not(feature = "desktop")))]
mod simulation;
#[cfg(feature = "adventure")]
mod checkpoint;
#[cfg(feature = "sim_test")]
mod sim_test;
#[cfg(feature = "ecs_test")]
mod ecs_test;
#[cfg(feature = "block_test")]
mod block_test;
#[cfg(feature = "fs_test")]
pub(crate) mod fs_test;
#[cfg(feature = "io_test")]
mod io_test;
#[cfg(feature = "scheduler_test")]
mod self_test;

use crate::{
  console::interface::All,
  exception::asynchronous::Local,
  time::{Alarm, TimeManager, TimerError, time_manager},
};
use scheduler::{Clock, ReadySet, Scheduler, Task};

static READY: ReadySet = ReadySet::new();
const CONSOLE: u64 = 1 << 0;
const IO_TASK: usize = 2;
const BLOCK_TASK: usize = 3;
const FS_TASK: usize = 4;
const ECS_TASK: usize = 5;

#[cfg(feature = "explorer")]
use crate::library::Renderer;
#[cfg(any(feature = "graphics", feature = "explorer"))]
use crate::synchronization::{BootLock, interface::Mutex};
#[cfg(all(feature = "graphics", not(feature = "adventure")))]
use crate::{graphics::Renderer, sim::State};
#[cfg(all(feature = "adventure", not(feature = "desktop")))]
use crate::{scene::Renderer, adventure::State};

// Only foreground tasks on core 0 access the canvas, never IRQs or workers.
#[cfg(any(feature = "graphics", feature = "explorer"))]
static SCREEN: BootLock<Renderer> = BootLock::new(Renderer::new());

#[cfg(all(feature = "graphics", not(feature = "desktop")))]
fn show(state: State, playing: bool) {
  if SCREEN.lock(|screen| screen.submit(state, playing)) {
    // The scheduler diagnostic image also owns slots 6 and 7.
    let slot = if cfg!(feature = "scheduler_test") { 8 } else { ECS_TASK + 1 };
    READY.publish(1 << slot);
  }
}

#[cfg(any(feature = "graphics", feature = "explorer"))]
fn render() -> scheduler::Step {
  if SCREEN.lock(|screen| screen.step(crate::display::write)) {
    scheduler::Step::Yield
  } else {
    scheduler::Step::Wait
  }
}

pub fn wake_io() { READY.publish(1 << IO_TASK); }

pub fn tx_ready() {
  #[cfg(feature = "io_test")]
  io_test::TX_IRQS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
  wake_io();
}

pub fn notify_io() { notify(IO_TASK); }
pub fn notify_ecs() { notify(ECS_TASK); }
pub fn notify_fs() { notify(FS_TASK); }
pub fn notify_block() { notify(BLOCK_TASK); }

fn notify(task: usize) {
  READY.publish_and_notify(1 << task, || {
    if crate::smp::current_core() != 0 { crate::bsp::notify_boot(); }
  });
}

pub fn wake_console() { READY.publish(CONSOLE); }
pub fn wake_tasks(bits: u64) { READY.publish(bits); }

impl Clock for TimeManager {
  type Alarm = Alarm;
  type Error = TimerError;

  fn now(&self) -> u64 { TimeManager::now(self) }
  fn arm(&self, bit: u64, at: u64) -> Result<Alarm, TimerError> {
    self.schedule_wake(at, bit)
  }
}

fn dispatch<const N: usize>(scheduler: &mut Scheduler<'_, TimeManager, N>) {
  #[cfg(feature = "uart_trial")]
  let irq = trial::Measured(Local, &trial::COUNTERS);
  #[cfg(not(feature = "uart_trial"))]
  let irq = Local;
  if let Err((id, error)) = scheduler.round(&irq) {
    #[cfg(feature = "simulation")]
    if id == 0 {
      #[cfg(not(feature = "desktop"))]
      simulation::alarm_failed();
      #[cfg(feature = "desktop")]
      explorer::alarm_failed();
      return;
    }
    if id == IO_TASK {
      crate::io::alarm_failed();
      return;
    }
    panic!("Task {id} could not arm its wakeup: {error:?}");
  }
}

pub fn run(uart: &'static dyn All) -> ! {
  let clock = time_manager();
  #[cfg(feature = "explorer")]
  let mut shelves = crate::ecs::Store::default();
  #[cfg(all(feature = "explorer", not(feature = "desktop")))]
  let mut echo = explorer::task(uart, &mut shelves);
  #[cfg(feature = "desktop")]
  let mut arcade = crate::adventure::Stores::default();
  #[cfg(feature = "desktop")]
  let mut echo = explorer::desktop(uart, &mut shelves, &mut arcade);
  #[cfg(not(any(feature = "simulation", feature = "explorer")))]
  let mut state = echo::Echo::default();
  #[cfg(not(any(feature = "simulation", feature = "explorer", feature = "uart_trial")))]
  let mut echo = || state.step(|| uart.try_read_char(), crate::io::echo);
  #[cfg(feature = "uart_trial")]
  let mut remaining = trial::LENGTH;
  #[cfg(feature = "uart_trial")]
  let mut echo = || state.step(|| {
    if remaining == 0 { return None; }
    let byte = uart.try_read_char()?;
    remaining -= 1;
    Some(byte)
  }, crate::io::echo);
  #[cfg(all(feature = "simulation", not(feature = "desktop")))]
  let mut simulation_stores = simulation::Stores::default();
  #[cfg(all(feature = "simulation", not(feature = "desktop")))]
  let mut echo = simulation::task(uart, &mut simulation_stores);
  let mut io = crate::io::task();
  let mut block = crate::block::task();
  let mut fs = crate::fs::task();
  #[cfg(feature = "ecs_test")]
  let mut stores = ecs_test::Stores::default();
  #[cfg(feature = "ecs_test")]
  let world = ecs_test::start(&mut stores);
  #[cfg(not(feature = "ecs_test"))]
  let world = crate::ecs::World::new().expect("boot world");
  let mut ecs = crate::ecs::task(world);
  let budget = u64::from(clock.frequency().get()).div_ceil(1000); // 1 ms

  let mut completions = completion::task();
  #[cfg(feature = "fs_test")]
  fs_test::start();
  #[cfg(feature = "block_test")]
  block_test::start(&mut block);
  #[cfg(feature = "channel_test")]
  channel_test::start();
  #[cfg(feature = "io_test")]
  io_test::start(&mut echo, &mut completions, budget);

  #[cfg(feature = "scheduler_test")]
  self_test::run(&mut echo, &mut completions, &mut io, &mut block, &mut fs, &mut ecs, budget);

  #[cfg(not(feature = "scheduler_test"))]
  {
    #[cfg(any(feature = "graphics", feature = "explorer"))]
    let mut draw = render;
    let mut scheduler = Scheduler::new(&READY, clock, [
      Task::new(budget, &mut echo),
      Task::new(budget, &mut completions),
      Task::new(budget, &mut io),
      Task::new(budget, &mut block),
      Task::new(budget, &mut fs),
      Task::new(budget, &mut ecs),
      #[cfg(any(feature = "graphics", feature = "explorer"))]
      Task::new(budget, &mut draw),
    ]);
    #[cfg(all(feature = "adventure", not(feature = "desktop")))]
    crate::info!("Adventure: g play, p pause, r reset, wasd move, e interact, k save, l load, ? status");
    #[cfg(all(feature = "simulation", not(feature = "adventure")))]
    crate::info!("Simulation: g play, p pause, r reset, wasd move, ? status");
    #[cfg(feature = "desktop")]
    {
      crate::info!("Pad: 8246 move, 1 confirm, 3 back, 5 secondary, 0 actions, Ctrl-G keyboard");
      crate::info!("Village: wasd walk, c settings door, e enter, q home, r refresh counters");
      crate::info!("Desktop: q suspend/back, Q end, a applications in Observatory");
      crate::info!("Arcade: g play, p pause, r reset, wasd move, e interact, k save, l load");
    }
    #[cfg(all(feature = "explorer", not(feature = "desktop")))]
    if cfg!(feature = "writable") {
      crate::info!("Workshop: persistent HOSFS v2, n door, f file, e menu, i edit, Ctrl-S save");
    } else {
      crate::info!("Explorer: read only, wasd move, e inspect/open, b back, r refresh");
    }
    #[cfg(any(feature = "graphics", feature = "explorer"))]
    wake_console();
    #[cfg(not(feature = "uart_trial"))]
    {
      crate::info!("HOS ready: UART echo");
      loop { dispatch(&mut scheduler); }
    }
    #[cfg(feature = "uart_trial")]
    {
      use crate::{bsp::driver::uart_drops, interrupt::LocalIrq, io};
      let drops = Local.with_masked(|| {
        uart.clear_rx();
        trial::COUNTERS.reset();
        uart_drops()
      });
      crate::info!("HOS trial: U1 ready 128");
      // Only echo owns async TX in this image. Wait for actual acceptance,
      // not just 128 input bytes or a successful submission to the queue.
      let values = loop {
        dispatch(&mut scheduler);
        let sample = Local.with_masked(|| {
          let tx = io::stats();
          if tx.bytes != trial::LENGTH as u64 { return None; }
          let turns = [scheduler.tasks[0].stats.runs, scheduler.tasks[IO_TASK].stats.runs];
          Some(trial::COUNTERS.snapshot(uart_drops().saturating_sub(drops), turns, tx))
        });
        if let Some(sample) = sample { break sample; }
      };
      let mut summary = trial::Summary::new(values);
      loop {
        summary.step(io::echo);
        dispatch(&mut scheduler);
      }
    }
  }
}
