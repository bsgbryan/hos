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
//! queries use no block requests. Full-file writes issue at most two: first
//! the unused data sector, then the new directory. Failed directory writes
//! invalidate the mount. Drop remaining handles before remounting. Checksums
//! detect accidental damage, not tampering. The single directory sector is
//! not a journal: a torn write or lost power can still destroy the volume.
//!
//! # Layout and scope
//!
//! HOSFS v1 occupies LBAs 0..=15, not a partition. Formatting replaces LBA 0
//! (including any existing partition table). Fourteen records share the root
//! directory table; each nonempty file occupies one 512-byte sector. Names
//! are case-sensitive. Sealing protects file contents, not directory removal.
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
  /// No more directory slots.
  Full,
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
  name: [u8; 20],
  /// Entry type.
  pub kind: Kind,
  /// Logical byte count; zero for directories.
  pub size: usize,
}

impl Info {
  /// Validated ASCII basename without padding.
  pub fn name(&self) -> &str {
    let end = self.name.iter().position(|&c| c == 0).unwrap_or(self.name.len());
    core::str::from_utf8(&self.name[..end]).unwrap()
  }
}

// Static backend contract for single-sector files. Each mutation operates on
// a private snapshot; only a confirmed header write publishes that snapshot.
trait Volume: Namespace + Copy {
  fn empty() -> Self;
  fn encode(&self, sector: &mut block::Sector);
  fn decode(sector: &block::Sector) -> Result<Self, Error>;
  fn create(&mut self, path: &Path, kind: Kind) -> Result<(), Error>;
  fn remove(&mut self, path: &Path, leases: u16) -> Result<(), Error>;
  fn seal(&mut self, path: &Path, leases: u16) -> Result<(), Error>;
  fn file(&self, path: &Path, write: bool) -> Result<u8, Error>;
  fn extent(&self, id: u8) -> Result<u8, Error>;
  fn verify(&self, id: u8, data: &block::Sector) -> Result<usize, Error>;
  fn replace(&mut self, id: u8, bytes: &[u8], data: &mut block::Sector) -> Result<u8, Error>;
}

/// Namespace interface independent of the on-disk record encoding.
pub trait Namespace {
  /// Resolve an absolute path.
  fn stat(&self, path: &Path) -> Result<Info, Error>;
  /// Return the nth direct child in slot order, or None at end. Mutations may reorder entries.
  fn list(&self, directory: &Path, index: usize) -> Result<Option<Info>, Error>;
}
