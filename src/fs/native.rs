// SPDX-License-Identifier: MIT OR Apache-2.0

//! V2: two little-endian 1024-byte banks at LBAs 0 and 2. Each has magic,
//! checksum over bytes 12..1024, sector limit, 3 reserved bytes, generation,
//! 128-bit allocation map, 24 reserved bytes and 30 records. Each record:
//! kind, parent, first LBA, reserved, byte size:u16, reserved:u16, extent
//! checksum:u32, zero-padded name[20]. Length is ceil(size/512). IDs are
//! one-based. V1 uses a single 512-byte bank with a zeroed header tail.

use super::{Error, Info, Kind, MAX_FILE, Namespace, Path, Space, Volume, valid};

const MAGIC: &[u8; 8] = b"HOSFS\x02\0\0";
const LEGACY: &[u8; 8] = b"HOSFS\x01\0\0";
const SLOTS: usize = 30;
const ROOT: Info = Info { slot: 0, name: [0; 20], kind: Kind::Directory, size: 0 };

// FNV-1a detects accidental corruption, not hostile modification.
fn checksum(bytes: &[u8]) -> u32 {
  bytes.iter().fold(0x811c9dc5, |sum, &b| (sum ^ u32::from(b)).wrapping_mul(0x01000193))
}

#[derive(Clone, Copy)]
struct Entry {
  info: Info,
  parent: u8,
  lba: u8,
  sum: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Native {
  entries: [Option<Entry>; SLOTS],
  generation: Option<u64>,
  limit: u8,
  used: u128,
  degraded: bool,
  allocation_probes: usize,
}

fn mask(lba: u8, size: usize) -> u128 {
  ((1u128 << size.div_ceil(512)) - 1) << lba
}

impl Native {
  fn entry(&self, id: u8) -> Result<&Entry, Error> {
    self.entries.get(id.wrapping_sub(1) as usize).and_then(Option::as_ref).ok_or(Error::Corrupt)
  }

  fn info(&self, id: u8) -> Result<Info, Error> {
    if id == 0 { Ok(ROOT) } else { Ok(Info { slot: id, ..self.entry(id)?.info }) }
  }

  fn child(&self, parent: u8, name: &[u8]) -> Option<u8> {
    self.entries.iter().position(|slot| slot.is_some_and(|e| {
      e.parent == parent && e.info.name().as_bytes() == name
    })).map(|i| i as u8 + 1)
  }

  fn walk<'a>(&self, components: impl Iterator<Item = &'a [u8]>) -> Result<u8, Error> {
    let mut id = 0;
    for name in components {
      if self.info(id)?.kind != Kind::Directory { return Err(Error::NotDirectory); }
      id = self.child(id, name).ok_or(Error::Missing)?;
    }
    Ok(id)
  }
}

impl Volume for Native {
  fn empty(limit: u8) -> Self {
    Self { entries: [None; SLOTS], generation: Some(0), limit, used: 0, degraded: false, allocation_probes: 0 }
  }

  fn advance(&mut self) -> Result<u64, Error> {
    let generation = self.generation.ok_or(Error::Legacy)?.checked_add(1).ok_or(Error::Generation)?;
    self.generation = Some(generation);
    self.degraded = false;
    Ok((generation & 1) * 2)
  }

  fn generation(&self) -> Option<u64> { self.generation }

  fn space(&self) -> Space {
    let mut space = Space {
      generation: self.generation, free: 0, largest: 0, runs: 0,
      degraded: self.degraded, allocation_probes: self.allocation_probes,
    };
    let mut run = 0;
    for lba in (if self.generation.is_some() { 4 } else { 1 })..self.limit {
      if self.used & (1 << lba) != 0 { run = 0; continue; }
      if run == 0 { space.runs += 1; }
      run += 1;
      space.free += 1;
      space.largest = space.largest.max(run);
    }
    space
  }

  fn create(&mut self, path: &Path, kind: Kind) -> Result<(), Error> {
    let mut parts = path.components();
    let name = parts.next_back().ok_or(Error::Exists)?;
    let parent = self.walk(parts)?;
    if self.info(parent)?.kind != Kind::Directory { return Err(Error::NotDirectory); }
    if self.child(parent, name).is_some() { return Err(Error::Exists); }
    let slot = self.entries.iter_mut().find(|slot| slot.is_none()).ok_or(Error::Full)?;
    let mut info = Info { kind, ..ROOT };
    info.name[..name.len()].copy_from_slice(name);
    *slot = Some(Entry { info, parent, lba: 0, sum: 0 });
    Ok(())
  }

  fn source(&self, id: u8, leases: u32) -> Result<Info, Error> {
    if id == 0 { return Err(Error::Denied); }
    let info = self.info(id)?;
    if leases & (1 << id) != 0 { return Err(Error::Busy); }
    Ok(info)
  }

  fn relocate(&mut self, id: u8, dest: &Path, leases: u32) -> Result<(), Error> {
    self.source(id, leases)?;
    let mut parts = dest.components();
    let name = parts.next_back().ok_or(Error::Denied)?;
    let parent = self.walk(parts)?;
    if self.info(parent)?.kind != Kind::Directory { return Err(Error::NotDirectory); }
    if self.child(parent, name).is_some() { return Err(Error::Exists); }
    // Check every descendant before changing the one parent link. A valid
    // destination alone does not bound the lengths of the paths below it.
    for (index, slot) in self.entries.iter().enumerate() {
      if slot.is_none() { continue; }
      let mut ancestor = index as u8 + 1;
      let mut length = dest.as_str().len();
      while ancestor != 0 {
        if ancestor == id {
          if index + 1 == parent as usize || length > super::MAX_PATH { return Err(Error::Path); }
          if leases & (1 << (index + 1)) != 0 { return Err(Error::Busy); }
          break;
        }
        let entry = self.entry(ancestor)?;
        length += 1 + entry.info.name().len();
        ancestor = entry.parent;
      }
    }
    let entry = self.entries[id as usize - 1].as_mut().unwrap();
    entry.parent = parent;
    entry.info.name.fill(0);
    entry.info.name[..name.len()].copy_from_slice(name);
    Ok(())
  }

  fn remove(&mut self, path: &Path, leases: u32) -> Result<(), Error> {
    let id = self.walk(path.components())?;
    if id == 0 { return Err(Error::Denied); }
    if leases & (1 << id) != 0 { return Err(Error::Busy); }
    if self.entries.iter().flatten().any(|e| e.parent == id) { return Err(Error::NotEmpty); }
    let old = self.entry(id)?;
    self.used &= !mask(old.lba, old.info.size);
    self.entries[id as usize - 1] = None;
    Ok(())
  }

  fn file(&self, path: &Path, write: bool) -> Result<u8, Error> {
    let id = self.walk(path.components())?;
    match self.info(id)?.kind {
      Kind::Directory => Err(Error::IsDirectory),
      Kind::ReadOnly if write => Err(Error::Denied),
      _ => Ok(id),
    }
  }

  fn seal(&mut self, path: &Path, leases: u32) -> Result<(), Error> {
    let id = self.file(path, true)?;
    if leases & (1 << id) != 0 { return Err(Error::Busy); }
    self.entries[id as usize - 1].as_mut().unwrap().info.kind = Kind::ReadOnly;
    Ok(())
  }

  fn extent(&self, id: u8) -> Result<(u8, usize), Error> {
    let e = self.entry(id)?;
    Ok((e.lba, e.info.size))
  }

  fn next_file(&self, after: u8) -> Option<u8> {
    self.entries.iter().enumerate().skip(after as usize)
      .find(|(_, e)| e.is_some_and(|entry| entry.lba != 0)).map(|(i, _)| i as u8 + 1)
  }

  fn verify(&self, id: u8, data: &[u8]) -> Result<(), Error> {
    let e = self.entry(id)?;
    if data.len() != e.info.size.div_ceil(512) * 512 || (e.lba != 0 && checksum(data) != e.sum) {
      return Err(Error::Corrupt);
    }
    Ok(())
  }

  fn replace(&mut self, id: u8, size: usize, data: &[u8]) -> Result<u8, Error> {
    if self.generation.is_none() { return Err(Error::Legacy); }
    if size > MAX_FILE || data.len() != size.div_ceil(512) * 512 { return Err(Error::Size); }
    let old = *self.entry(id)?;
    if old.info.kind != Kind::File { return Err(Error::Denied); }
    // First fit while the old extent is still reserved. Never touch live data.
    let count = size.div_ceil(512) as u8;
    let lba = if count == 0 { 0 } else {
      (4..=self.limit.saturating_sub(count)).find(|&n| self.used & mask(n, size) == 0)
        .ok_or_else(|| if self.space().free >= count as usize { Error::Fragmented } else { Error::Full })?
    };
    // First fit examines every possible start from LBA 4 through the chosen one.
    self.allocation_probes = usize::from(lba.saturating_sub(3));
    self.used = (self.used & !mask(old.lba, old.info.size)) | mask(lba, size);
    let e = self.entries[id as usize - 1].as_mut().unwrap();
    e.lba = lba;
    e.info.size = size;
    e.sum = if lba == 0 { 0 } else { checksum(data) };
    Ok(lba)
  }

  fn encode(&self, sector: &mut [u8]) {
    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[12] = self.limit;
    sector[16..24].copy_from_slice(&self.generation.unwrap().to_le_bytes());
    sector[24..40].copy_from_slice(&self.used.to_le_bytes());
    for (slot, r) in self.entries.iter().zip(sector[64..].as_chunks_mut::<32>().0) {
      let Some(e) = slot else { continue };
      r[0] = match e.info.kind { Kind::Directory => 1, Kind::File => 2, Kind::ReadOnly => 3 };
      r[1] = e.parent;
      r[2] = e.lba;
      r[4..6].copy_from_slice(&(e.info.size as u16).to_le_bytes());
      r[8..12].copy_from_slice(&e.sum.to_le_bytes());
      r[12..].copy_from_slice(&e.info.name);
    }
    let sum = checksum(&sector[12..]);
    sector[8..12].copy_from_slice(&sum.to_le_bytes());
  }

  fn mount(bytes: &[u8], limit: u8) -> Result<Self, Error> {
    if bytes.len() != 2048 || !matches!(limit, 16 | 128) { return Err(Error::Corrupt); }
    if &bytes[..8] == LEGACY && let Ok(old) = Self::decode(&bytes[..512], 16, None) {
      return Ok(old);
    }
    let a = Self::decode(&bytes[..1024], limit, Some(0));
    let b = Self::decode(&bytes[1024..], limit, Some(1));
    match (a, b) {
      (Ok(a), Ok(b)) => Ok(if a.generation > b.generation { a } else { b }),
      (Ok(mut good), Err(_)) | (Err(_), Ok(mut good)) => { good.degraded = true; Ok(good) }
      _ => Err(Error::Corrupt),
    }
  }
}

impl Native {
  fn decode(sector: &[u8], limit: u8, bank: Option<u64>) -> Result<Self, Error> {
    if sector[8..12] != checksum(&sector[12..]).to_le_bytes() { return Err(Error::Corrupt); }
    let mut table = Self::empty(limit);
    if let Some(index) = bank {
      let generation = u64::from_le_bytes(sector[16..24].try_into().unwrap());
      if &sector[..8] != MAGIC || generation & 1 != index || sector[12] != limit ||
         sector[13..16] != [0; 3] || sector[40..64] != [0; 24] { return Err(Error::Corrupt); }
      table.generation = Some(generation);
    } else {
      if sector[12..64] != [0; 52] { return Err(Error::Corrupt); }
      table.generation = None;
    }
    let mut used = 0u128;
    for (i, r) in sector[64..].as_chunks::<32>().0.iter().enumerate() {
      if *r == [0; 32] { continue; }
      let kind = match r[0] {
        1 => Kind::Directory, 2 => Kind::File, 3 => Kind::ReadOnly, _ => return Err(Error::Corrupt),
      };
      let (parent, lba) = (r[1], r[2]);
      let size = u16::from_le_bytes([r[4], r[5]]) as usize;
      let sum = u32::from_le_bytes(r[8..12].try_into().unwrap());
      let name = &r[12..];
      let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
      if !valid(&name[..end]) || name[end..].iter().any(|&c| c != 0) ||
         table.child(parent, &name[..end]).is_some() || r[3] != 0 || r[6..8] != [0; 2] ||
         size > if bank.is_some() { MAX_FILE } else { 512 } || (kind == Kind::Directory && size != 0) || (size == 0) != (lba == 0) ||
         (size == 0 && sum != 0) || (bank.is_some() && (1..4).contains(&lba)) ||
         lba as usize + size.div_ceil(512) > limit as usize || used & mask(lba, size) != 0 {
        return Err(Error::Corrupt);
      }
      used |= mask(lba, size);
      let info = Info { slot: 0, kind, size, name: name.try_into().unwrap() };
      table.entries[i] = Some(Entry { info, parent, lba, sum });
    }
    if bank.is_some() && sector[24..40] != used.to_le_bytes() { return Err(Error::Corrupt); }
    table.used = used;
    // Parents may follow their children after slot reuse. Bound every walk
    // and reject cycles, dangling references and non-directory parents.
    for e in table.entries.iter().flatten() {
      let mut parent = e.parent;
      let mut seen = 0u32;
      let mut length = 1 + e.info.name().len();
      while parent != 0 {
        let p = table.entry(parent)?;
        if p.info.kind != Kind::Directory || seen & (1 << parent) != 0 { return Err(Error::Corrupt); }
        length += 1 + p.info.name().len();
        if length > super::MAX_PATH { return Err(Error::Corrupt); }
        seen |= 1 << parent;
        parent = p.parent;
      }
    }
    Ok(table)
  }
}

impl Namespace for Native {
  fn stat(&self, path: &Path) -> Result<Info, Error> { self.info(self.walk(path.components())?) }

  fn list(&self, path: &Path, index: usize) -> Result<Option<Info>, Error> {
    let id = self.walk(path.components())?;
    if self.info(id)?.kind != Kind::Directory { return Err(Error::NotDirectory); }
    self.entries.iter().enumerate().filter(|(_, e)| e.is_some_and(|entry| entry.parent == id))
      .nth(index).map(|(i, _)| self.info(i as u8 + 1)).transpose()
  }
}
