// SPDX-License-Identifier: MIT OR Apache-2.0

//! HOSFS v1, little endian. Sector zero: 8-byte magic, 4-byte checksum of
//! bytes 12..512, 52 reserved zero bytes, fourteen 32-byte records. Record:
//! kind, parent, data LBA, reserved, size:u16, reserved:u16, checksum:u32,
//! zero-padded name[20]. IDs are one-based; zero denotes the root/no extent.
//! Data LBAs 1..=15 leave one spare even when every record is a full file.

use super::{Error, Info, Kind, Namespace, Path, Volume, valid};
use crate::block::Sector;

const MAGIC: &[u8; 8] = b"HOSFS\x01\0\0";
const SLOTS: u8 = 14;
const ROOT: Info = Info { name: [0; 20], kind: Kind::Directory, size: 0 };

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
pub(super) struct Native([Option<Entry>; SLOTS as usize]);

impl Native {
  fn entry(&self, id: u8) -> Result<&Entry, Error> {
    self.0.get(id.wrapping_sub(1) as usize).and_then(Option::as_ref).ok_or(Error::Corrupt)
  }

  fn info(&self, id: u8) -> Result<Info, Error> {
    if id == 0 { Ok(ROOT) } else { Ok(self.entry(id)?.info) }
  }

  fn child(&self, parent: u8, name: &[u8]) -> Option<u8> {
    self.0.iter().position(|slot| slot.is_some_and(|e| {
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
  fn empty() -> Self { Self([None; SLOTS as usize]) }

  fn create(&mut self, path: &Path, kind: Kind) -> Result<(), Error> {
    let mut parts = path.components();
    let name = parts.next_back().ok_or(Error::Exists)?;
    let parent = self.walk(parts)?;
    if self.info(parent)?.kind != Kind::Directory { return Err(Error::NotDirectory); }
    if self.child(parent, name).is_some() { return Err(Error::Exists); }
    let slot = self.0.iter_mut().find(|slot| slot.is_none()).ok_or(Error::Full)?;
    let mut info = Info { kind, ..ROOT };
    info.name[..name.len()].copy_from_slice(name);
    *slot = Some(Entry { info, parent, lba: 0, sum: 0 });
    Ok(())
  }

  fn remove(&mut self, path: &Path, leases: u16) -> Result<(), Error> {
    let id = self.walk(path.components())?;
    if id == 0 { return Err(Error::Denied); }
    if leases & (1 << id) != 0 { return Err(Error::Busy); }
    if self.0.iter().flatten().any(|e| e.parent == id) { return Err(Error::NotEmpty); }
    self.0[id as usize - 1] = None;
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

  fn seal(&mut self, path: &Path, leases: u16) -> Result<(), Error> {
    let id = self.file(path, true)?;
    if leases & (1 << id) != 0 { return Err(Error::Busy); }
    self.0[id as usize - 1].as_mut().unwrap().info.kind = Kind::ReadOnly;
    Ok(())
  }

  fn extent(&self, id: u8) -> Result<u8, Error> { Ok(self.entry(id)?.lba) }

  fn verify(&self, id: u8, data: &Sector) -> Result<usize, Error> {
    let e = self.entry(id)?;
    if e.lba != 0 && checksum(data) != e.sum { return Err(Error::Corrupt); }
    Ok(e.info.size)
  }

  // Update only a staged copy. The published extent is still in use until
  // the replacement metadata sector has completed successfully.
  fn replace(&mut self, id: u8, bytes: &[u8], data: &mut Sector) -> Result<u8, Error> {
    if bytes.len() > data.len() { return Err(Error::Size); }
    if self.entry(id)?.info.kind != Kind::File { return Err(Error::Denied); }
    let lba = if bytes.is_empty() { 0 } else {
      (1..=15).find(|&n| self.0.iter().flatten().all(|e| e.lba != n)).ok_or(Error::Full)?
    };
    data.fill(0);
    data[..bytes.len()].copy_from_slice(bytes);
    let e = self.0[id as usize - 1].as_mut().unwrap();
    e.lba = lba;
    e.info.size = bytes.len();
    e.sum = if lba == 0 { 0 } else { checksum(data) };
    Ok(lba)
  }

  fn encode(&self, sector: &mut Sector) {
    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    for (slot, r) in self.0.iter().zip(sector[64..].as_chunks_mut::<32>().0) {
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

  fn decode(sector: &Sector) -> Result<Self, Error> {
    if &sector[..8] != MAGIC || sector[8..12] != checksum(&sector[12..]).to_le_bytes() ||
       sector[12..64] != [0; 52] { return Err(Error::Corrupt); }
    let mut table = Self::empty();
    let mut used = 0u16;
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
         size > 512 || (kind == Kind::Directory && size != 0) || (size == 0) != (lba == 0) ||
         (size == 0 && sum != 0) || lba > 15 || used & (1 << lba) != 0 { return Err(Error::Corrupt); }
      if lba != 0 { used |= 1 << lba; }
      let info = Info { kind, size, name: name.try_into().unwrap() };
      table.0[i] = Some(Entry { info, parent, lba, sum });
    }
    // Parents may follow their children after slot reuse. Bound every walk
    // and reject cycles, dangling references and non-directory parents.
    for e in table.0.iter().flatten() {
      let mut parent = e.parent;
      let mut seen = 0u16;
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
    Ok(self.0.iter().flatten().filter(|e| e.parent == id).nth(index).map(|e| e.info))
  }
}
