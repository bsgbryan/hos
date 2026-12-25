// SPDX-License-Identifier: MIT OR Apache-2.0

//! Streaming physical memory discovery for 64-bit Raspberry Pi kernels.
//! Only direct root children describe RAM; no bus address translation is done.


pub(crate) const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const BEGIN_NODE: usize = 1;
const END_NODE: usize = 2;
const PROP: usize = 3;
const NOP: usize = 4;
const END: usize = 9;

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
  let (value, rest) = bytes.split_at_checked(n)?;
  *bytes = rest;
  Some(value)
}

fn word(bytes: &mut &[u8]) -> Option<usize> {
  number(take(bytes, 4)?)
}

fn number(bytes: &[u8]) -> Option<usize> {
  match bytes.len() {
    4 => Some(u32::from_be_bytes(*bytes.first_chunk()?) as usize),
    8 => Some(usize::from_be_bytes(*bytes.first_chunk()?)),
    _ => None,
  }
}

fn name<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
  // A strings offset can be reused arbitrarily often. Bound each lookup.
  let len = bytes.iter().take(256).position(|&b| b == 0)?;
  let value = take(bytes, len)?;
  take(bytes, 1)?;
  if value.iter().any(|b| !b.is_ascii_graphic() || *b == b'/') {
    return None;
  }
  Some(value)
}

fn padding(bytes: &mut &[u8], len: usize) -> Option<()> {
  // libfdt edits can leave stale bytes outside the declared value.
  take(bytes, (4 - len % 4) % 4)?;
  Some(())
}

// The trace cannot influence parsing. Outside the lab image it is a zero-sized sink.
#[derive(Default)]
pub(crate) struct Trace {
  #[cfg(any(test, feature = "handoff"))]
  pub record: Record,
  #[cfg(feature = "frame_trial")]
  pub stage: &'static str,
}

#[cfg(any(test, feature = "handoff"))]
#[derive(Default)]
pub(crate) struct Record {
  pub format: &'static str,
  pub declared: usize,
  pub reason: &'static str,
  pub offset: usize,
  pub ranges: [(usize, usize, bool); 8],
  pub count: usize,
  pub pool: Pool,
  pub survey: &'static str,
  pub stopped: usize,
  pub unplaced: usize,
  pub references: usize,
  pub owners: usize,
  pub bad_refs: bool,
}

const _: () = assert!(core::mem::size_of::<Trace>() <= 512);

#[cfg(any(test, feature = "handoff", feature = "frame_trial"))]
#[derive(Default)]
pub(crate) struct Pool {
  pub linux_cma: bool,
  pub shared: bool,
  pub request: Option<usize>,
  pub alignment: Option<usize>,
  pub first: Option<(usize, usize)>,
  pub windows: usize,
  pub handle: Option<usize>,
  pub no_map: bool,
  pub reusable: bool,
  pub default_cma: bool,
  pub malformed: bool,
  seen: u16,
  #[cfg(any(test, feature = "frame_trial"))]
  unsupported: bool,
}

#[cfg(any(test, feature = "handoff", feature = "frame_trial"))]
impl Pool {
  fn inspect(&mut self, tree: &Tree, key: &[u8], value: &[u8]) {
    let scalar = || number(value).filter(|&n| value.len() == tree.size && n != 0);
    let bit = match key {
      b"compatible" => { self.shared = value == b"shared-dma-pool\0"; 0 }
      b"size" => { self.request = scalar(); 1 }
      b"alignment" => { self.alignment = scalar(); self.malformed |= self.alignment.is_none(); 2 }
      b"alloc-ranges" => {
        let stride = tree.address + tree.size;
        self.windows = value.len() / stride;
        self.malformed |= value.is_empty() || value.len() % stride != 0;
        for (i, tuple) in value.chunks_exact(stride).enumerate() {
          let (a, n) = tuple.split_at(tree.address);
          if let (Some(a), Some(n)) = (number(a), number(n)) {
            self.malformed |= n == 0 || a.checked_add(n).is_none();
            if i == 0 { self.first = Some((a, n)); }
          }
        }
        3
      }
      b"phandle" | b"linux,phandle" => {
        let handle = phandle(value);
        self.malformed |= handle.is_none() || (self.handle.is_some() && self.handle != handle);
        self.handle = handle;
        if key == b"phandle" { 4 } else { 5 }
      }
      b"no-map" => { self.no_map = true; 6 }
      b"reusable" => { self.reusable = true; 7 }
      b"linux,cma-default" => { self.default_cma = true; 8 }
      _ => {
        #[cfg(any(test, feature = "frame_trial"))]
        { self.unsupported |= key != b"status"; }
        return;
      }
    };
    self.malformed |= self.seen & (1 << bit) != 0 || (bit >= 6 && !value.is_empty());
    self.seen |= 1 << bit;
  }
}

#[cfg(any(test, feature = "handoff", feature = "frame_trial"))]
fn phandle(value: &[u8]) -> Option<usize> {
  number(value).filter(|&v| value.len() == 4 && v > 0 && v < u32::MAX as usize)
}

impl Trace {
  // Set the rejection site before each fallible operation. Early returns preserve it.
  pub fn check(&mut self, reason: &'static str) {
    #[cfg(any(test, feature = "handoff"))]
    { self.record.reason = reason; }
    #[cfg(feature = "frame_trial")]
    { self.stage = reason; }
    let _ = reason;
  }

  pub fn range(&mut self, start: usize, size: usize, reserved: bool) {
    self.check("range");
    #[cfg(any(test, feature = "handoff"))]
    {
      let r = &mut self.record;
      if let Some(slot) = r.ranges.get_mut(r.count) { *slot = (start, size, reserved); }
      r.count = r.count.saturating_add(1);
    }
    let _ = (start, size, reserved);
  }
}

fn emit(
  trace: &mut Trace,
  region: &mut impl FnMut(usize, usize, bool) -> Option<()>,
  start: usize,
  size: usize,
  reserved: bool,
) -> Option<()> {
  trace.range(start, size, reserved);
  start.checked_add(size)?;
  if size == 0 {
    return None;
  }
  region(start, size, reserved)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
  Root,
  Memory,
  Reservations,
  Carveout,
  Chosen,
  Other,
}

#[derive(Default)]
struct Properties<'a> {
  address: Option<&'a [u8]>,
  size: Option<&'a [u8]>,
  ranges: Option<&'a [u8]>,
  reg: Option<&'a [u8]>,
  device: Option<&'a [u8]>,
  #[cfg(any(test, feature = "handoff", feature = "frame_trial"))]
  pool: Pool,
  status: Option<&'a [u8]>,
  initrd_start: Option<&'a [u8]>,
  initrd_end: Option<&'a [u8]>,
}

impl<'a> Properties<'a> {
  fn add(&mut self, kind: Kind, key: &[u8], value: &'a [u8]) -> Option<()> {
    use Kind::*;
    let slot = match (kind, key) {
      (Root | Reservations, b"#address-cells") => &mut self.address,
      (Root | Reservations, b"#size-cells") => &mut self.size,
      (Reservations, b"ranges") => &mut self.ranges,

      (Memory | Carveout, b"reg") => &mut self.reg,
      (Memory | Other, b"device_type") => &mut self.device,
      (Memory | Carveout | Reservations, b"status") => &mut self.status,
      (Chosen, b"linux,initrd-start") => &mut self.initrd_start,
      (Chosen, b"linux,initrd-end") => &mut self.initrd_end,
      (Chosen, b"linux,usable-memory-range" | b"linux,elfcorehdr")
      | (Memory, b"linux,usable-memory" | b"hotpluggable") => return None,
      _ => return Some(()),
    };
    slot.replace(value).is_none().then_some(())
  }

  fn enabled(&self) -> Option<bool> {
    match self.status {
      None | Some(b"ok\0" | b"okay\0") => Some(true),
      Some(b"disabled\0" | b"reserved\0" | b"fail\0") => Some(false),
      _ => None,
    }
  }
}

fn width(value: &[u8]) -> Option<usize> {
  match value {
    [0, 0, 0, 1] => Some(4),
    [0, 0, 0, 2] => Some(8),
    _ => None,
  }
}

#[derive(Default)]
struct Tree {
  address: usize,
  size: usize,
  has_ram: bool,
  seen_chosen: bool,
  seen_reservations: bool,
  in_reservations: bool,
  #[cfg(any(test, feature = "frame_trial"))]
  seen_pool_name: bool,
}

impl Tree {
  fn begin(&mut self, depth: usize, node: &[u8]) -> Option<Kind> {
    use Kind::*;
    if depth == 1 {
      return node.is_empty().then_some(Root);
    }
    if node.is_empty() || depth > MAX_DEPTH {
      return None;
    }
    if self.in_reservations {
      return (depth == 3).then_some(Carveout);
    }
    if depth != 2 {
      return Some(Other);
    }
    match node {
      b"memory" => Some(Memory),
      b"chosen" | b"chosen@0" if !self.seen_chosen => {
        self.seen_chosen = true;
        Some(Chosen)
      }
      b"reserved-memory" if !self.seen_reservations => {
        self.seen_reservations = true;
        self.in_reservations = true;
        Some(Reservations)
      }
      b"chosen" | b"reserved-memory" => None,
      _ if node.starts_with(b"chosen@") || node.starts_with(b"reserved-memory@") => None,
      _ if node.starts_with(b"memory@") => {
        let unit = node.strip_prefix(b"memory@")?;
        (!unit.is_empty() && unit.iter().all(u8::is_ascii_hexdigit)).then_some(Memory)
      }
      _ => Some(Other),
    }
  }

  fn finish_properties(
    &mut self,
    mode: &mut Mode,
    kind: Kind,
    p: Properties<'_>,
    trace: &mut Trace,
    region: &mut impl FnMut(usize, usize, bool) -> Option<()>,
  ) -> Option<()> {
    use Kind::*;
    match kind {
      Root => {
        // DTSpec defaults, not inherited from any intervening bus.
        self.address = width(p.address.unwrap_or(&2u32.to_be_bytes()))?;
        self.size = width(p.size.unwrap_or(&1u32.to_be_bytes()))?;
      }
      Reservations => {
        if !p.enabled()? || !p.ranges?.is_empty()
          || width(p.address?)? != self.address || width(p.size?)? != self.size
        {
          return None;
        }
      }
      Memory | Carveout => {
        let reserved = kind == Carveout;
        let enabled = p.enabled()?;
        if !reserved && p.device.is_some_and(|v| v != b"memory\0") {
          return None;
        }
        // Even disabled, reusable and no-map static carveouts are excluded.
        // Only the frame trial may collect an active request for placement.
        if !enabled && (!reserved || p.reg.is_none()) {
          return Some(());
        }
        if reserved && p.reg.is_none() {
          return match mode {
            Mode::Strict => {
              #[cfg(any(test, feature = "handoff"))]
              {
                trace.check("unplaced-reservation");
                trace.record.pool = p.pool;
                let pool = &mut trace.record.pool;
                pool.malformed |= pool.request.is_none() || (pool.no_map && pool.reusable);
              }
              None
            }
            #[cfg(any(test, feature = "handoff"))]
            Mode::Survey => { trace.record.unplaced += 1; Some(()) }
            #[cfg(any(test, feature = "frame_trial"))]
            Mode::Trial { handle, .. } => {
              trace.check("pool-contract");
              let pool = p.pool;
              if handle.is_some() || !pool.linux_cma || !pool.shared || !pool.default_cma
                || !pool.reusable || pool.no_map || pool.malformed || pool.unsupported
                || pool.alignment.is_some() || pool.windows != 0 || pool.request != Some(POOL_BYTES)
                || pool.seen & (1 << 5) != 0
              { return None; }
              *handle = Some(pool.handle?);
              Some(())
            }
          };
        }
        let reg = p.reg?;
        let stride = self.address + self.size;
        if reg.is_empty() || reg.len() % stride != 0 {
          return None;
        }
        for tuple in reg.chunks_exact(stride) {
          let (address, size) = tuple.split_at_checked(self.address)?;
          emit(trace, region, number(address)?, number(size)?, reserved)?;
        }
        self.has_ram |= !reserved;
      }
      Chosen => match (p.initrd_start, p.initrd_end) {
        (None, None) => (),
        (Some(a), Some(b)) if a.len() == b.len() => {
          let start = number(a)?;
          emit(trace, region, start, number(b)?.checked_sub(start)?, true)?;
        }
        _ => return None,
      },
      Other if p.device == Some(b"memory\0") => return None,
      Other => (),
    }
    Some(())
  }
}

/// Reports `(physical_start, byte_size, reserved)` in wire order. Ranges can
/// overlap; reservations take priority. The caller reserves the blob itself
/// and must discard *all* output on failure, including callback failure.
#[cfg(test)]
fn parse(blob: &[u8], region: impl FnMut(usize, usize, bool) -> Option<()>) -> Option<()> {
  observe(blob, &mut Trace::default(), region)
}

pub(crate) fn observe(
  blob: &[u8],
  trace: &mut Trace,
  region: impl FnMut(usize, usize, bool) -> Option<()>,
) -> Option<()> {
  let result = walk(blob, trace, &mut Mode::Strict, region);
  #[cfg(any(test, feature = "handoff"))]
  if result.is_none() && trace.record.reason == "unplaced-reservation" {
    // Replay from the start: consumers may precede the pool. Never pass the
    // inventory callback into this walk or return its result to the caller.
    let first = trace.record.offset;
    trace.record.count = 0;
    let complete = walk(blob, trace, &mut Mode::Survey, |_, _, _| Some(())).is_some();
    let r = &mut trace.record;
    r.survey = if complete { "complete" } else { r.reason };
    r.stopped = r.offset;
    r.reason = "unplaced-reservation";
    r.offset = first;
  }
  result
}

enum Mode {
  Strict,
  #[cfg(any(test, feature = "handoff"))]
  Survey,
  #[cfg(any(test, feature = "frame_trial"))]
  Trial { handle: Option<usize>, target: Option<usize>, owners: usize },
}

#[cfg(any(test, feature = "frame_trial"))]
pub(crate) const POOL_BYTES: usize = 64 * 1024 * 1024;

#[cfg(any(test, feature = "frame_trial"))]
pub(crate) fn trial(
  blob: &[u8], trace: &mut Trace, region: impl FnMut(usize, usize, bool) -> Option<()>,
) -> Option<()> {
  let mut collect = Mode::Trial { handle: None, target: None, owners: 0 };
  walk(blob, trace, &mut collect, region)?;
  trace.check("pool-missing");
  let Mode::Trial { handle: Some(id), .. } = collect else { return None };
  // The handle can be declared after a consumer. Replay without lending the
  // frame builder to the second pass or treating diagnostic samples as proof.
  let mut verify = Mode::Trial { handle: None, target: Some(id), owners: 0 };
  walk(blob, trace, &mut verify, |_, _, _| Some(()))?;
  trace.check("pool-owner");
  matches!(verify, Mode::Trial { handle: Some(h), owners: 1, .. } if h == id).then_some(())
}

fn walk(
  blob: &[u8],
  trace: &mut Trace,
  mode: &mut Mode,
  mut region: impl FnMut(usize, usize, bool) -> Option<()>,
) -> Option<()> {
  trace.check("fdt-header");
  let mut header = blob.get(..40)?;
  if word(&mut header)? != 0xd00d_feed {
    return None;
  }
  let total = word(&mut header)?;
  let structure = word(&mut header)?;
  let strings = word(&mut header)?;
  let reserve = word(&mut header)?;
  if total > MAX_BYTES || reserve < 40 || reserve % 8 != 0 || structure % 4 != 0
    || word(&mut header)? != 17 || word(&mut header)? != 16
  {
    return None;
  }
  word(&mut header)?; // boot_cpuid_phys
  let strings_len = word(&mut header)?;
  let structure_len = word(&mut header)?;
  let blob = blob.get(..total)?;
  let mut map = blob.get(reserve..structure)?;
  let mut tokens = blob.get(structure..strings)?.get(..structure_len)?;
  let names = blob.get(strings..)?.get(..strings_len)?;
  loop {
    trace.check("reservation-map");
    #[cfg(any(test, feature = "handoff"))]
    { trace.record.offset = structure - map.len(); }
    let start = number(take(&mut map, 8)?)?;
    let size = number(take(&mut map, 8)?)?;
    if start == 0 && size == 0 {
      break;
    }
    emit(trace, &mut region, start, size, true)?;
  }

  // Properties precede all children. Finalize them at the first child or
  // closing token; no ancestor stack or recursion is needed.
  let mut tree = Tree::default();
  let mut depth = 0usize;
  let mut started = false;
  let mut pending = None;
  loop {
    trace.check("token");
    #[cfg(any(test, feature = "handoff"))]
    { trace.record.offset = structure + structure_len - tokens.len(); }
    let token = word(&mut tokens)?;
    if matches!(token, BEGIN_NODE | END_NODE)
      && let Some((kind, properties)) = pending.take()
    {
      trace.check("node-properties");
      tree.finish_properties(mode, kind, properties, trace, &mut region)?;
      trace.check("token");
    }
    match token {
      BEGIN_NODE => {
        if started && depth == 0 {
          return None;
        }
        started = true;
        depth += 1;
        let node = name(&mut tokens)?;
        padding(&mut tokens, node.len() + 1)?;
        pending = Some((tree.begin(depth, node)?, Properties::default()));
        #[cfg(any(test, feature = "handoff", feature = "frame_trial"))]
        if let Some((Kind::Carveout, p)) = &mut pending {
          p.pool.linux_cma = node == b"linux,cma";
          #[cfg(any(test, feature = "frame_trial"))]
          if p.pool.linux_cma && matches!(mode, Mode::Trial { .. }) {
            trace.check("pool-contract");
            if tree.seen_pool_name { return None; }
            tree.seen_pool_name = true;
          }
        }
      }
      PROP => {
        trace.check("property");
        let (kind, properties) = pending.as_mut()?;
        let len = word(&mut tokens)?;
        let offset = word(&mut tokens)?;
        let key = name(&mut names.get(offset..)?)?;
        if key.is_empty() {
          return None;
        }
        let value = take(&mut tokens, len)?;
        #[cfg(any(test, feature = "frame_trial"))]
        if let Mode::Trial { target: Some(id), owners, .. } = mode {
          trace.check("pool-binding");
          match key {
            b"memory-region" => {
              if len == 0 || len % 4 != 0 { return None; }
              for cell in value.chunks_exact(4) {
                if phandle(cell)? == *id { return None; }
              }
            }
            b"phandle" | b"linux,phandle" if phandle(value)? == *id => *owners += 1,
            _ => (),
          }
          trace.check("property");
        }
        #[cfg(any(test, feature = "handoff", feature = "frame_trial"))]
        if *kind == Kind::Carveout { properties.pool.inspect(&tree, key, value); }
        #[cfg(any(test, feature = "handoff"))]
        if matches!(mode, Mode::Survey) {
          let r = &mut trace.record;
          if key == b"memory-region" {
            r.bad_refs |= len == 0 || len % 4 != 0;
            for cell in value.chunks_exact(4) {
              let id = phandle(cell);
              r.bad_refs |= id.is_none();
              if id.is_some() && id == r.pool.handle { r.references += 1; }
            }
          } else if key == b"phandle" && r.pool.handle.is_some() && phandle(value) == r.pool.handle {
            r.owners += 1;
          }
        }
        properties.add(*kind, key, value)?;
        padding(&mut tokens, len)?;
      }
      END_NODE => {
        if depth == 2 {
          tree.in_reservations = false;
        }
        depth = depth.checked_sub(1)?;
      }
      NOP => (),
      END if depth == 0 && tokens.is_empty() => {
        trace.check("missing-ram");
        return tree.has_ram.then_some(());
      }
      _ => return None,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  type Region = (usize, usize, bool);

  fn collect(blob: &[u8]) -> Option<Vec<Region>> {
    let mut out = Vec::new();
    parse(blob, |a, n, r| {
      out.push((a, n, r));
      Some(())
    })?;
    Some(out)
  }

  fn put(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 4].copy_from_slice(&(value as u32).to_be_bytes());
  }

  #[derive(Clone, Default)]
  struct Dtb {
    map: Vec<u8>,
    tokens: Vec<u8>,
    names: Vec<u8>,
  }

  impl Dtb {
    fn token(&mut self, value: usize) {
      self.tokens.extend((value as u32).to_be_bytes());
    }

    fn pad(&mut self) {
      self.tokens.resize(self.tokens.len().next_multiple_of(4), 0);
    }

    fn begin(&mut self, name: &str) {
      self.token(BEGIN_NODE);
      self.tokens.extend(name.as_bytes());
      self.tokens.push(0);
      self.pad();
    }

    fn end(&mut self) {
      self.token(END_NODE);
    }

    fn prop(&mut self, key: &str, value: &[u8]) {
      self.token(PROP);
      self.token(value.len());
      self.token(self.names.len());
      self.names.extend(key.as_bytes());
      self.names.push(0);
      self.tokens.extend(value);
      self.pad();
    }

    fn cells(&mut self, key: &str, values: &[u32]) {
      let bytes: Vec<_> = values.iter().flat_map(|v| v.to_be_bytes()).collect();
      self.prop(key, &bytes);
    }

    fn widths(&mut self, a: u32, s: u32) {
      self.cells("#address-cells", &[a]);
      self.cells("#size-cells", &[s]);
    }

    fn reserve(&mut self, start: u64, size: u64) {
      self.map.extend(start.to_be_bytes());
      self.map.extend(size.to_be_bytes());
    }

    fn blob(mut self) -> Vec<u8> {
      self.reserve(0, 0);
      let structure = 40 + self.map.len();
      let strings = structure + self.tokens.len();
      let mut blob = vec![0; 40];
      for (i, v) in [0xd00d_feed, strings + self.names.len(), structure, strings, 40,
        17, 16, 0, self.names.len(), self.tokens.len()].iter().copied().enumerate()
      {
        put(&mut blob, i * 4, v);
      }
      blob.extend(self.map);
      blob.extend(self.tokens);
      blob.extend(self.names);
      blob
    }

    fn finish(mut self) -> Vec<u8> {
      self.end();
      self.token(END);
      self.blob()
    }

    fn ram() -> Self {
      let mut d = Self::default();
      d.begin("");
      d.widths(1, 1);
      d.begin("memory@0");
      d.cells("reg", &[0, 0x4000]);
      d.end();
      d
    }

    fn reservations(&mut self) {
      self.begin("reserved-memory");
      self.widths(1, 1);
      self.prop("ranges", &[]);
    }
  }

  #[test]
  fn handoff_preserves_first_failure_without_publishing_partial_ranges() {
    use crate::physical::inventory;
    assert!(core::mem::size_of::<Trace>() <= 512);
    for disabled in [false, true] {
      let mut d = Dtb::ram();
      d.reservations();
      d.begin("linux,cma");
      d.cells("size", &[0x4000000]);
      if disabled { d.prop("status", b"disabled\0"); }
      d.end();
      d.end();
      let mut trace = Trace::default();
      let frames = inventory(&d.finish(), 0x200000, 0x100000, 1 << 32, &mut trace);
      assert_eq!(frames.is_some(), disabled);
      assert_eq!(trace.record.ranges[0], (0, 0x4000, false));
      assert_eq!(trace.record.pool.request, (!disabled).then_some(0x4000000));
      assert_eq!(trace.record.reason, if disabled { "accepted" } else { "unplaced-reservation" });
    }
  }

  fn trial_tree(ram: u32, early: bool, extra: impl FnOnce(&mut Dtb)) -> Dtb {
    let mut d = Dtb::default();
    d.begin("");
    d.widths(1, 1);
    let bank = |d: &mut Dtb| {
      d.begin("memory@0");
      d.cells("reg", &[0, ram]);
      d.end();
    };
    if early { bank(&mut d); }
    d.reservations();
    d.begin("linux,cma");
    d.prop("compatible", b"shared-dma-pool\0");
    d.prop("reusable", &[]);
    d.prop("linux,cma-default", &[]);
    d.cells("phandle", &[64]);
    d.cells("size", &[0x4000000]);
    extra(&mut d);
    d.end();
    d.end();
    if !early { bank(&mut d); }
    d
  }

  fn frame_trial(d: Dtb, reason: &str) -> Option<crate::physical::Frames> {
    let mut trace = Trace::default();
    let result = crate::physical::build::<true>(&d.finish(), 0x2eff7200, 0x1c0000, 1 << 32, &mut trace);
    assert_eq!(trace.record.reason, reason);
    assert_eq!(result.is_some(), reason == "accepted");
    result
  }

  #[test]
  fn frame_trial_replays_pi_geometry_and_reclaims_without_lending_the_pool() {
    const P: usize = 65536;
    for early in [true, false] {
      let mut d = trial_tree(0x3b400000, early, |_| ());
      d.reserve(0, 4096);
      assert!(collect(&d.clone().finish()).is_none());
      let mut frames = frame_trial(d, "accepted").unwrap();
      assert_eq!(frames.pool_base, Some(0x37400000));
      assert_eq!((frames.stats.free, frames.stats.reserved), (14115, 1053));
      for addr in (0x37400000..0x3b400000).step_by(P) {
        assert!(!frames.maps_ram(addr, 0x1c0000));
      }
      for addr in (0x1c0000..0x37400000).step_by(P).filter(|&a| a != 0x2eff0000) {
        assert_eq!(frames.take(), Some(addr));
      }
      assert_eq!(frames.take(), None);
      assert_eq!(frames.stats.free, 0);
      frames.release(0x1c0000);
      assert_eq!(frames.take(), Some(0x1c0000));
    }
  }

  #[test]
  fn frame_trial_moves_below_late_holes_and_never_stitches_fragments() {
    let d = trial_tree(0x3b400000, false, |d| {
      d.end();
      d.begin("later");
      d.cells("reg", &[0x39000001, 1]);
    });
    assert_eq!(frame_trial(d, "accepted").unwrap().pool_base, Some(0x35000000));
    let exact = trial_tree(0x41c0000, true, |_| ());
    let mut frames = frame_trial(exact, "accepted").unwrap();
    assert_eq!(frames.pool_base, Some(0x1c0000));
    assert_eq!(frames.take(), None);
    frame_trial(trial_tree(0x41bffff, true, |_| ()), "pool-no-fit");
    let mut d = trial_tree(0x8000000, false, |_| ());
    d.reserve(0x4000000, 1);
    frame_trial(d, "pool-no-fit");
    let mut d = trial_tree(0x8000000, true, |_| ());
    d.reserve(0x80000, 1);
    frame_trial(d, "image-overlap");
  }

  #[test]
  fn frame_trial_never_overlaps_a_straddling_blob_or_late_initrd() {
    let mut d = trial_tree(0x10000000, true, |_| ());
    d.begin("chosen");
    d.cells("linux,initrd-start", &[0xe000000]);
    d.cells("linux,initrd-end", &[0xe000001]);
    d.end();
    let bytes = d.finish();
    let mut trace = Trace::default();
    let frames = crate::physical::build::<true>(&bytes, 0xc00fff8, 0x1c0000, 1 << 32, &mut trace).unwrap();
    assert_eq!(frames.pool_base, Some(0x8000000));
    assert_eq!(frames.stats.reserved, 28 + 2 + 1 + 1024);
    for page in [0xc000000, 0xc010000, 0xe000000] { assert!(!frames.maps_ram(page, 0x1c0000)); }
  }

  #[test]
  fn frame_trial_rejects_unsupported_contracts_before_publication() {
    for key in ["no-map", "alignment", "alloc-ranges", "size", "phandle", "linux,phandle",
                "compatible", "reusable", "linux,cma-default", "vendor,extra"] {
      frame_trial(trial_tree(0x8000000, false, |d| d.cells(key, &[64])), "pool-contract");
    }
    for key in ["size", "compatible", "reusable", "linux,cma-default", "phandle"] {
      let mut d = trial_tree(0x8000000, false, |_| ());
      let pos = d.names.windows(key.len()+1).position(|s| s == format!("{key}\0").as_bytes()).unwrap();
      d.names[pos] = b'x';
      frame_trial(d, "pool-contract");
    }
    for (key, value) in [("alignment", 65536), ("size", 0x4000000), ("linux,phandle", 64)] {
      frame_trial(trial_tree(0x8000000, false, |d| d.cells(key, &[value])), "pool-contract");
    }
    frame_trial(trial_tree(0x8000000, false, |d| d.cells("alloc-ranges", &[0, 0x8000000])), "pool-contract");
    frame_trial(trial_tree(0x8000000, false, |d| d.prop("status", b"disabled\0")), "pool-missing");
    frame_trial(trial_tree(0x8000000, false, |d| d.cells("reg", &[0x7000000, 1])), "pool-missing");
    frame_trial(trial_tree(0x8000000, false, |d| {
      d.end(); d.begin("other"); d.cells("size", &[65536]);
    }), "pool-contract");
    for (key, cells, reason) in [
      ("memory-region", &[1, 64][..], "pool-binding"), ("memory-region", &[0], "pool-binding"),
      ("phandle", &[64], "pool-owner"), ("linux,phandle", &[64], "pool-owner"),
      ("memory-region", &[8], "accepted"),
    ] {
      let mut d = trial_tree(0x8000000, false, |_| ());
      d.begin("late"); d.cells(key, cells); d.end();
      frame_trial(d, reason);
    }
    frame_trial(trial_tree(0, false, |_| ()), "range");
  }

  #[test]
  fn frame_trial_full_window_scan_budget_and_recovery() {
    let bad = trial_tree(0x4000000, true, |_| ());
    let start = std::time::Instant::now();
    for _ in 0..64 { frame_trial(bad.clone(), "pool-no-fit"); }
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    frame_trial(trial_tree(0x8000000, true, |_| ()), "accepted");
  }

  fn before_ram() -> Dtb {
    let mut d = Dtb::default();
    d.begin("");
    d.widths(1, 1);
    d.begin("early");
    d.cells("memory-region", &[8, 7]);
    d.end();
    d.reservations();
    d.begin("linux,cma");
    d.prop("compatible", b"shared-dma-pool\0");
    d.cells("phandle", &[7]);
    d.cells("size", &[0x4000000]);
    d.cells("alignment", &[4096]);
    d.cells("alloc-ranges", &[0, 0x8000000, 0x10000000, 4096]);
    d.prop("reusable", &[]);
    d.prop("linux,cma-default", &[]);
    d.end();
    d.begin("another");
    d.cells("size", &[4096]);
    d.end();
    d.begin("fixed");
    d.cells("reg", &[4096, 8192]);
    d.end();
    d.end();
    d
  }

  #[test]
  fn survey_cannot_publish_later_banks_or_hide_a_late_failure() {
    for (size, stop) in [(0, "range"), (0x20000000, "complete")] {
      let mut d = before_ram();
      d.begin("memory");
      d.cells("reg", &[0, size]);
      d.end();
      d.begin("late");
      d.cells("memory-region", &[7]);
      d.end();
      let mut trace = Trace::default();
      assert_eq!(observe(&d.finish(), &mut trace, |_, _, _| panic!("inventory callback")), None);
      let r = trace.record;
      assert_eq!((r.reason, r.survey), ("unplaced-reservation", stop));
      assert!(r.stopped > r.offset);
      assert_eq!(r.unplaced, 2);
      assert_eq!(r.references, if size == 0 { 1 } else { 2 });
      assert_eq!(&r.ranges[..r.count], &[(4096, 8192, true), (0, size as usize, false)]);
      let p = r.pool;
      assert!(p.linux_cma && p.shared && p.reusable && p.default_cma && !p.malformed);
      assert_eq!((p.alignment, p.windows, p.first), (Some(4096), 2, Some((0, 0x8000000))));
    }
  }

  #[test]
  fn malformed_pool_metadata_and_truncated_structure_are_not_a_clean_survey() {
    let mut d = Dtb::ram();
    d.reservations();
    d.begin("linux,cma@0");
    d.prop("compatible", b"shared-dma-pool\0other\0");
    d.cells("size", &[0, 1]);
    d.cells("alloc-ranges", &[0]);
    d.prop("no-map", &[1]);
    d.prop("memory-region", &[1]);
    d.end();
    d.end();
    d.token(BEGIN_NODE);
    let mut trace = Trace::default();
    assert!(observe(&d.blob(), &mut trace, |_, _, _| Some(())).is_none());
    let r = trace.record;
    assert_eq!((r.reason, r.survey), ("unplaced-reservation", "token"));
    assert!(r.bad_refs && r.pool.malformed && r.pool.request.is_none());
    assert!(!r.pool.linux_cma && !r.pool.shared);
  }

  #[test]
  fn survey_stays_bounded_after_range_exhaustion() {
    let mut d = before_ram();
    d.begin("memory");
    d.cells("reg", &[0, 4096].repeat(4096));
    d.end();
    d.begin("late");
    d.cells("memory-region", &vec![7; 4096]);
    d.end();
    let blob = d.finish();
    let start = std::time::Instant::now();
    for _ in 0..32 {
      let mut trace = Trace::default();
      assert!(observe(&blob, &mut trace, |_, _, _| panic!()).is_none());
      let r = trace.record;
      assert_eq!((r.count, r.references, r.survey), (4097, 4097, "complete"));
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    assert!(collect(&Dtb::ram().finish()).is_some());
  }

  #[test]
  fn bounded_trace_still_checks_every_tuple_and_late_overlaps() {
    use crate::physical::inventory;
    for (last, reason) in [(0, "range"), (1, "image-overlap"), (2, "accepted")] {
      let mut d = Dtb::ram();
      d.reservations();
      d.begin("pool");
      let mut cells = [0x400000, 1].repeat(1024);
      cells.extend([if last == 1 { 0x10000 } else { 0x500000 }, last]);
      d.cells("reg", &cells);
      d.end();
      d.end();
      let mut trace = Trace::default();
      let result = inventory(&d.finish(), 0x200000, 0x100000, 1 << 32, &mut trace);
      assert_eq!(result.is_some(), last == 2);
      assert_eq!(trace.record.reason, reason);
      assert_eq!(trace.record.count, 1026);
      assert_eq!(trace.record.ranges[7], (0x400000, 1, true));
    }
  }

  #[test]
  fn discovery_subtracts_storage_initrd_and_overlapping_carveouts_before_allocation() {
    use crate::physical::{discover, FRAME_SIZE as P};
    let mut d = Dtb::default();
    d.reserve(20 * P as u64, 1);
    d.begin("");
    d.widths(2, 2);
    d.begin("memory@0");
    d.cells("reg", &[0, 0, 0, 26 << 16, 1, 0, 0, 1 << 16]);
    d.end();
    d.begin("chosen");
    d.cells("linux,initrd-start", &[21 << 16]);
    d.cells("linux,initrd-end", &[22 << 16]);
    d.end();
    d.begin("reserved-memory");
    d.widths(2, 2);
    d.prop("ranges", &[]);
    d.begin("test@140000");
    d.cells("reg", &[0, 20 << 16, 0, 1]);
    d.end();
    d.end();
    let blob = d.finish();
    let mut inventory = discover(&blob, 24 * P - 8, 19 * P, 1 << 32).unwrap();
    assert_eq!(inventory.source, "FDT");
    assert_eq!(inventory.stats.reserved, 23);
    assert_eq!(inventory.stats.capacity, 3);
    for page in [19, 22, 25] { assert_eq!(inventory.take(), Some(page * P)); }
    assert_eq!(inventory.take(), None);
    assert!(discover(&blob, 24 * P, 21 * P, 1 << 32).is_none());
  }

  #[test]
  fn pi_banks_and_exclusions_in_wire_order() {
    let mut d = Dtb::default();
    d.reserve(0, 16);
    d.reserve(0x1_0000_1234, 0x2_0000_0000);
    d.token(NOP);
    d.begin("");
    d.prop("compatible", b"raspberrypi,4-model-b\0brcm,bcm2711\0");
    d.widths(2, 1);
    d.begin("memory@0");
    d.cells("reg", &[0, 0, 0x3c00_0000, 1, 0, 0x8000_0000]);
    d.token(NOP);
    d.prop("device_type", b"memory\0");
    d.prop("status", b"okay\0");
    d.end();
    d.begin("soc");
    d.widths(3, 0);
    d.begin("memory@1");
    d.cells("reg", &[1]);
    d.end();
    d.end();
    d.begin("reserved-memory");
    d.prop("ranges", &[]);
    d.widths(2, 1);
    d.begin("gpu@1000");
    d.prop("no-map", &[]);
    d.cells("reg", &[0, 4096, 64, 1, 32, 128]);
    d.end();
    d.begin("pool");
    d.cells("reg", &[0, 256, 32]);
    d.prop("reusable", &[]);
    d.prop("status", b"disabled\0");
    d.end();
    d.end();
    d.begin("chosen");
    d.cells("linux,initrd-end", &[1, 0x2000]);
    d.cells("linux,initrd-start", &[0, 0xffff_f000]);
    d.begin("bootloader");
    d.end();
    d.end();
    d.begin("memory");
    d.cells("reg", &[0, 0x8000_0000, 4096]);
    d.end();
    let mut blob = d.finish();
    blob.extend([0xff; 8]);
    assert_eq!(collect(&blob).unwrap(), vec![
      (0, 16, true), (0x1_0000_1234, 0x2_0000_0000, true),
      (0, 0x3c00_0000, false), (0x1_0000_0000, 0x8000_0000, false),
      (4096, 64, true), (0x1_0000_0020, 128, true), (256, 32, true),
      (0xffff_f000, 0x3000, true), (0x8000_0000, 4096, false),
    ]);
  }

  #[test]
  fn default_and_explicit_cell_widths() {
    for (a, s, reg, start, size) in [
      (0, 0, vec![1, 4, 9], 0x1_0000_0004, 9),
      (1, 1, vec![4, 9], 4, 9),
      (1, 2, vec![4, 1, 9], 4, 0x1_0000_0009),
      (2, 2, vec![2, 4, 1, 9], 0x2_0000_0004, 0x1_0000_0009),
    ] {
      let mut d = Dtb::default();
      d.begin("");
      if a != 0 {
        d.widths(a, s);
      }
      d.begin("memory");
      d.cells("reg", &reg);
      d.end();
      assert_eq!(collect(&d.finish()), Some(vec![(start, size, false)]));
    }
  }

  #[test]
  fn disabled_ram_and_disabled_dynamic_pool_are_not_claimed() {
    let mut d = Dtb::ram();
    d.begin("memory@4000");
    d.cells("reg", &[0x4000, 64]);
    d.prop("status", b"disabled\0");
    d.end();
    d.reservations();
    d.begin("pool");
    d.cells("size", &[4096]);
    d.prop("status", b"disabled\0");
    d.end();
    d.end();
    d.begin("chosen@0");
    d.cells("linux,initrd-start", &[256]);
    d.cells("linux,initrd-end", &[512]);
    d.end();
    assert_eq!(collect(&d.finish()), Some(vec![(0, 0x4000, false), (256, 256, true)]));
  }

  #[test]
  fn callback_failure_is_immediate_and_late_errors_are_not_success() {
    let mut d = Dtb::ram();
    d.reserve(8, 8);
    d.begin("memory@4000");
    d.cells("reg", &[0x4000, 1, 0x5000, 2]);
    d.end();
    let mut blob = d.finish();
    for stop in 1..=4 {
      let mut calls = 0;
      assert_eq!(parse(&blob, |_, _, _| {
        calls += 1;
        (calls != stop).then_some(())
      }), None);
      assert_eq!(calls, stop);
    }
    let end = word(&mut &blob[12..]).unwrap() - 4;
    put(&mut blob, end, NOP);
    assert_eq!(collect(&blob), None);
  }

  #[test]
  fn header_bounds_alignment_version_and_truncation() {
    let blob = Dtb::ram().finish();
    for n in 0..blob.len() {
      assert_eq!(collect(&blob[..n]), None);
    }
    for (offset, bad) in [
      (0, 0), (4, 39), (4, blob.len() + 1), (8, 52), (8, 57), (8, usize::MAX),
      (12, 40), (12, usize::MAX), (16, 32), (16, 41), (16, 48), (16, 64),
      (20, 16), (20, 18), (24, 18), (32, 0), (32, usize::MAX), (36, 0), (36, usize::MAX),
    ] {
      let mut b = blob.clone();
      put(&mut b, offset, bad);
      assert_eq!(collect(&b), None, "field {offset} = {bad}");
    }
    let mut b = blob;
    b.resize(MAX_BYTES + 1, 0);
    put(&mut b, 4, MAX_BYTES);
    assert!(collect(&b).is_some());
    put(&mut b, 4, MAX_BYTES + 1);
    assert_eq!(collect(&b), None);
  }

  #[test]
  fn single_byte_corruption_never_panics_or_emits_invalid_intervals() {
    let mut blob = Dtb::ram().finish();
    for i in 0..blob.len() {
      let original = blob[i];
      for byte in 0..=255 {
        blob[i] = byte;
        let _ = parse(&blob, |start, size, _| {
          assert!(size > 0 && start.checked_add(size).is_some());
          Some(())
        });
      }
      blob[i] = original;
    }
  }

  #[test]
  fn map_requires_terminator_and_nonwrapping_ranges() {
    for (start, size) in [(1, 0), (u64::MAX, 1), (2, u64::MAX)] {
      let mut d = Dtb::ram();
      d.reserve(start, size);
      assert_eq!(collect(&d.finish()), None);
    }
    let mut b = Dtb::ram().finish();
    put(&mut b, 52, 1);
    assert_eq!(collect(&b), None);
  }

  #[test]
  fn structure_grammar_and_property_bounds() {
    for extra in [vec![END], vec![END_NODE], vec![99], vec![BEGIN_NODE],
      vec![END_NODE, BEGIN_NODE, 0], vec![PROP, 0, 0], vec![END_NODE, END]]
    {
      let mut d = Dtb::ram();
      for t in extra {
        d.token(t);
      }
      assert_eq!(collect(&d.finish()), None);
    }
    for (len, offset) in [(usize::MAX, 0), (0, usize::MAX), (0, 1)] {
      let mut d = Dtb::ram();
      d.begin("soc");
      d.token(PROP);
      d.token(len);
      d.token(if offset == 1 { d.names.len() - 1 } else { offset });
      d.end();
      assert_eq!(collect(&d.finish()), None);
    }
    let mut d = Dtb::ram();
    d.names.pop();
    assert_eq!(collect(&d.finish()), None);
    let mut d = Dtb::ram();
    d.begin("memory@4000");
    d.prop("device_type", b"memory\0");
    *d.tokens.last_mut().unwrap() = b'm';
    d.cells("reg", &[0x4000, 0x1000]);
    d.end();
    assert_eq!(collect(&d.finish()).unwrap()[1], (0x4000, 0x1000, false));
    let mut d = Dtb::ram();
    d.token(BEGIN_NODE);
    d.tokens.extend([b'a'; 256]);
    d.end();
    assert_eq!(collect(&d.finish()), None);
  }

  #[test]
  fn depth_is_bounded_without_recursion() {
    for depth in [MAX_DEPTH, MAX_DEPTH + 1] {
      let mut d = Dtb::ram();
      for _ in 1..depth {
        d.begin("bus");
      }
      for _ in 1..depth {
        d.end();
      }
      assert_eq!(collect(&d.finish()).is_some(), depth == MAX_DEPTH);
    }
  }

  #[test]
  fn invalid_cells_and_memory_tuples() {
    for (a, s, reg) in [
      (0, 1, vec![1]), (3, 1, vec![0, 0, 1, 1]), (1, 0, vec![1]),
      (1, 3, vec![1, 0, 0, 1]), (1, 1, vec![]), (1, 1, vec![0, 1, 2]),
      (1, 1, vec![0, 0]), (2, 2, vec![u32::MAX, u32::MAX, 0, 1]),
    ] {
      let mut d = Dtb::default();
      d.begin("");
      d.widths(a, s);
      d.begin("memory");
      d.cells("reg", &reg);
      d.end();
      assert_eq!(collect(&d.finish()), None);
    }
    let mut d = Dtb::default();
    d.begin("");
    assert_eq!(collect(&d.clone().finish()), None);
    d.begin("memory");
    d.prop("status", b"disabled\0");
    d.end();
    assert_eq!(collect(&d.finish()), None);
  }

  #[test]
  fn ambiguous_or_constrained_ram_fails_even_after_valid_ram() {
    for (key, value) in [
      ("status", &b"okay"[..]), ("device_type", b"cpu\0"), ("reg", &[0; 8]),
      ("linux,usable-memory", &[0; 8]), ("hotpluggable", &[]),
    ] {
      let mut d = Dtb::ram();
      d.begin("memory@4000");
      d.cells("reg", &[0x4000, 4096]);
      d.prop(key, value);
      d.end();
      assert_eq!(collect(&d.finish()), None);
    }
    let mut d = Dtb::ram();
    d.begin("memory");
    d.end();
    assert_eq!(collect(&d.finish()), None);
  }

  #[test]
  fn unsupported_reservation_layouts() {
    for case in 0..9 {
      let mut d = Dtb::ram();
      d.begin("reserved-memory");
      if case != 0 {
        d.widths(if case == 1 { 2 } else { 1 }, 1);
      }
      if case != 2 {
        d.prop("ranges", if case == 3 { &[0; 12] } else { &[] });
      }
      d.begin("pool");
      match case {
        4 => d.cells("size", &[128]),
        5 => d.cells("reg", &[1]),
        6 => d.cells("reg", &[1, 0]),
        _ => d.cells("reg", &[1, 16]),
      }
      if case == 7 {
        d.begin("nested");
        d.end();
      }
      d.end();
      d.end();
      if case == 8 {
        d.reservations();
        d.end();
      }
      assert_eq!(collect(&d.finish()), None, "case {case}");
    }
  }

  #[test]
  fn initrd_requires_one_complete_consistent_exclusive_range() {
    for (a, b) in [
      (vec![], vec![8]), (vec![4], vec![]), (vec![4], vec![4]), (vec![8], vec![4]),
      (vec![4], vec![0, 8]), (vec![0, 0, 4], vec![0, 0, 8]),
    ] {
      let mut d = Dtb::ram();
      d.begin("chosen");
      if !a.is_empty() {
        d.cells("linux,initrd-start", &a);
      }
      if !b.is_empty() {
        d.cells("linux,initrd-end", &b);
      }
      d.end();
      assert_eq!(collect(&d.finish()), None);
    }
    for key in ["linux,initrd-start", "linux,initrd-end", "linux,usable-memory-range"] {
      let mut d = Dtb::ram();
      d.begin("chosen");
      d.cells("linux,initrd-start", &[1]);
      d.cells("linux,initrd-end", &[2]);
      d.cells(key, &[2]);
      d.end();
      assert_eq!(collect(&d.finish()), None);
    }
  }
}
