// SPDX-License-Identifier: MIT OR Apache-2.0

//! Single-mount virtual filesystem. Operations are serialized; an open file
//! exclusively leases its entry until drop. Never submit raw block writes to
//! a mounted volume. Mount does not write; only explicit format initializes it.
//!
//! # Using the service
//!
//! Submit `Op::Mount` or (on disposable media only) `Op::Format` with a
//! foreground callback. Both leave the volume mounted on success. Submit
//! `Create` for each parent before its children. `Open` returns a `File` in
//! `Value::Opened`; move it into `Read` or fill `File::bytes` and submit
//! `Write`. Recover the file from `Report::op` even on failure. Drop it to
//! close. A rejected submission returns the operation without a callback.
//!
//! Eight waiting operations share one active slot. Each open file owns one
//! 64 KiB frame; disk I/O uses at most one additional scratch frame. Metadata
//! queries use no block requests. ReadAt returns a short read at EOF;
//! WriteAt preserves the rest of the file and zero-fills holes. Partial I/O
//! verifies the entire old extent, trading extra reads for a single checksum.
//! File::bytes still addresses the first sector; File::contents spans staging.
//! `Change` checks the listing generation at dispatch. Move updates a single
//! parent/name after validating the subtree. Copy verifies and allocates a
//! separate extent before publishing; neither operation replaces a destination.
//! The source slot is local to this mount, not a persistent file identifier.
//!
//! # Layout and recovery
//!
//! V2 uses LBAs 0..128 on SD or 0..16 on RAM (exclusive ends). Format
//! destroys existing metadata including any partition table. V1 mounts read-only;
//! export its files before formatting. Do not mix raw writes with mounted I/O.
//! Thirty entries share two alternating directory snapshots. A replacement
//! needs a new contiguous extent even when overwriting. The previous directory
//! stays live until publication; a failed publication invalidates the mount.
//! Drop outstanding handles before remounting. Recovery selects the newest
//! structurally valid snapshot. Check verifies live data separately. Checksums
//! detect accidental damage, not tampering. Ordering assumes completed sector
//! writes persist in order; no physical power-loss or device flush guarantee.
//!
//! Slot IDs play the role of entity IDs, with metadata and extents keyed by
//! slot. All lookups need both identity and parent/name, and mutations must
//! publish the whole table together. Separate ECS component stores would add
//! joins and synchronization here without a query that benefits from them.

use crate::block;

#[path = "fs/native.rs"]
mod native;
#[path = "fs/service.rs"]
mod service;
pub use service::*;
#[cfg(test)]
#[path = "fs/tests.rs"]
mod tests;

/// Filesystem diagnostics, including the underlying device failure when available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
  /// Noncanonical path or unsupported component.
  Path,
  /// No matching child.
  Missing,
  /// Name already in use in this directory.
  Exists,
  /// A path prefix or listing target is a file.
  NotDirectory,
  /// Only regular files can be opened.
  IsDirectory,
  /// Cannot remove a directory containing children.
  NotEmpty,
  /// No more directory slots or insufficient free sectors.
  Full,
  /// Free sectors exist but not in a sufficiently long run.
  Fragmented,
  /// V1 media cannot be modified in place.
  Legacy,
  /// Refuse to wrap the generation counter.
  Generation,
  /// A caller's directory snapshot no longer describes this volume.
  Changed,
  /// Volume or entry already leased.
  Busy,
  /// No current volume.
  Unmounted,
  /// Read-only file, read-only handle or protected root.
  Denied,
  /// Unsupported file or transfer size.
  Size,
  /// Unknown volume, malformed metadata or bad data checksum.
  Corrupt,
  /// No temporary transfer frame available.
  NoFrame,
  /// Block request failed.
  Device(block::Error),
}

const MAX_PATH: usize = 95;

/// Canonical absolute path, at most 95 ASCII bytes including separators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path([u8; MAX_PATH], u8);

fn valid(name: &[u8]) -> bool {
  (1..=20).contains(&name.len()) && name != b"." && name != b".." &&
    name.iter().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
}

impl Path {
  /// Top-level directory of the mounted volume.
  pub const ROOT: Self = {
    let mut bytes = [0; MAX_PATH];
    bytes[0] = b'/';
    Self(bytes, 1)
  };

  /// The canonical ASCII path without padding.
  pub fn as_str(&self) -> &str { core::str::from_utf8(&self.0[..self.1 as usize]).unwrap() }

  /// Append exactly one valid basename; never accept a separator or traversal.
  pub fn child(mut self, name: &str) -> Result<Self, Error> {
    let start = self.1 as usize;
    let offset = start + usize::from(start > 1);
    if !valid(name.as_bytes()) || offset + name.len() > MAX_PATH { return Err(Error::Path); }
    if start > 1 { self.0[start] = b'/'; }
    self.0[offset..offset + name.len()].copy_from_slice(name.as_bytes());
    self.1 = (offset + name.len()) as u8;
    Ok(self)
  }

  /// Return the enclosing directory, or remain at root.
  pub fn parent(mut self) -> Self {
    let end = self.as_str().rfind('/').unwrap().max(1);
    self.0[end..].fill(0);
    self.1 = end as u8;
    self
  }

  /// Accept `/` or slash-separated names of 1–20 letters, digits, dots, `_` or `-`.
  /// Reject empty components, `.` and `..` instead of silently normalizing them.
  pub fn parse(s: &str) -> Result<Self, Error> {
    let rest = s.strip_prefix('/').ok_or(Error::Path)?;
    if s.len() > MAX_PATH || (!rest.is_empty() && !rest.as_bytes().split(|&c| c == b'/').all(valid)) {
      return Err(Error::Path);
    }
    let mut path = Self([0; MAX_PATH], s.len() as u8);
    path.0[..s.len()].copy_from_slice(s.as_bytes());
    Ok(path)
  }

  fn components(&self) -> impl DoubleEndedIterator<Item = &[u8]> {
    self.0[1..self.1 as usize].split(|&c| c == b'/').filter(|s| !s.is_empty())
  }
}

/// Entry type and persistent access policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
  /// Container for child entries.
  Directory,
  /// Mutable regular file.
  File,
  /// Regular file sealed against further writes.
  ReadOnly,
}

/// Directory or lookup result. The root has an empty name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
  /// One-based slot for generation-checked moves and copies on this mount.
  /// Zero denotes root and cannot be moved or copied.
  pub slot: u8,
  name: [u8; 20],
  /// Entry type.
  pub kind: Kind,
  /// Logical byte count; zero for directories.
  pub size: usize,
}

impl Info {
  #[cfg(test)]
  pub(crate) fn fixture(name: &str, kind: Kind, size: usize) -> Self {
    assert!(valid(name.as_bytes()));
    let mut info = Self { slot: 1, name: [0; 20], kind, size };
    info.name[..name.len()].copy_from_slice(name.as_bytes());
    info
  }

  /// Validated ASCII basename without padding.
  pub fn name(&self) -> &str {
    let end = self.name.iter().position(|&c| c == 0).unwrap_or(self.name.len());
    core::str::from_utf8(&self.name[..end]).unwrap()
  }
}

/// Maximum logical file length and staging capacity on v2.
pub const MAX_FILE: usize = 8192;

/// Allocation and recovery snapshot. Counts exclude metadata sectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
  /// Current publication sequence, absent on legacy read-only media.
  pub generation: Option<u64>,
  /// Sectors not referenced by any live extent.
  pub free: usize,
  /// Largest contiguous allocation possible without compaction.
  pub largest: usize,
  /// Number of distinct runs of free sectors.
  pub runs: usize,
  /// Only one valid snapshot remains; a successful publication repairs redundancy.
  pub degraded: bool,
  /// Candidate starts examined by the last committed replacement since mount.
  pub allocation_probes: usize,
}

// Private snapshots are published only after a confirmed metadata write.
trait Volume: Namespace + Copy {
  fn empty(limit: u8) -> Self;
  fn encode(&self, bytes: &mut [u8]);
  fn mount(bytes: &[u8], limit: u8) -> Result<Self, Error>;
  fn advance(&mut self) -> Result<u64, Error>;
  fn space(&self) -> Space;
  fn generation(&self) -> Option<u64>;
  fn create(&mut self, path: &Path, kind: Kind) -> Result<(), Error>;
  fn relocate(&mut self, id: u8, dest: &Path, leases: u32) -> Result<(), Error>;
  fn source(&self, id: u8, leases: u32) -> Result<Info, Error>;
  fn remove(&mut self, path: &Path, leases: u32) -> Result<(), Error>;
  fn seal(&mut self, path: &Path, leases: u32) -> Result<(), Error>;
  fn file(&self, path: &Path, write: bool) -> Result<u8, Error>;
  fn extent(&self, id: u8) -> Result<(u8, usize), Error>;
  fn next_file(&self, after: u8) -> Option<u8>;
  fn verify(&self, id: u8, data: &[u8]) -> Result<(), Error>;
  fn replace(&mut self, id: u8, size: usize, data: &[u8]) -> Result<u8, Error>;
}

/// Namespace interface independent of the on-disk record encoding.
pub trait Namespace {
  /// Resolve an absolute path.
  fn stat(&self, path: &Path) -> Result<Info, Error>;
  /// Return the nth direct child in slot order, or None at end. Mutations may reorder entries.
  fn list(&self, directory: &Path, index: usize) -> Result<Option<Info>, Error>;
}
