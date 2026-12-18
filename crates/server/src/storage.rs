//! Saves on disk: `DIR/ACCOUNT/ID.save`, one file each, no index.
//!
//! ```text
//! "EFS1" · time of the last move u64 (ms, little-endian) · unfinished u8 · the engine's save
//! ```
//!
//! A request looks only at its own account's directory. What all accounts use
//! together is counted once, at the start, and kept up to date from then on.

use crate::session::private;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The most bytes in one save.
pub const SAVE_MAX: usize = 256 * 1024;
/// The most bytes in all of an account's saves.
pub const ACCOUNT_MAX: u64 = 4 * 1024 * 1024;
/// The most saves of an account: far more than there are kinds of puzzle.
pub const SAVES_MAX: usize = 256;
/// The most writes of an account in a minute.
pub const WRITES_MAX: u32 = 60;

const MAGIC: [u8; 4] = *b"EFS1";
const HEAD: usize = 13;
/// Files are counted in whole blocks, as the disk does.
const BLOCK: u64 = 4096;

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Stamp {
    /// The time of the save's last move, in ms. It also tells one version from another.
    pub at: u64,
    /// The game is not solved yet.
    pub open: bool,
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub size: u64,
    pub stamp: Stamp,
}

#[derive(Debug)]
pub enum Refusal {
    /// The stored save is not the one to be replaced, but one of this time.
    Conflict(u64),
    Full(&'static str),
    Disk(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(e: io::Error) -> Self {
        Refusal::Disk(e)
    }
}

/// Whether this can be a puzzle's id. Everything else never gets near a path.
pub fn is_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase())
}

fn blocks(len: u64) -> u64 {
    len.div_ceil(BLOCK) * BLOCK
}

fn missing_is<T>(result: io::Result<T>, value: T) -> io::Result<T> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(value),
        other => other,
    }
}

#[derive(Default)]
struct Writes {
    minute: u64,
    of: HashMap<String, u32>,
}

pub struct Storage {
    dir: PathBuf,
    cap: u64,
    /// Bytes on disk of all accounts. Held while anything changes there, so writes go one by one.
    used: Mutex<u64>,
    writes: Mutex<Writes>,
}

impl Storage {
    /// Opens `dir`, made if missing; counts what is there and clears what a crash left half written.
    pub fn open(dir: PathBuf, cap: u64) -> io::Result<Self> {
        make_private_dir(&dir)?;
        let mut used = 0;
        for account in fs::read_dir(&dir)? {
            let account = account?;
            if !account.file_type()?.is_dir() {
                continue;
            }
            used += BLOCK;
            for file in fs::read_dir(account.path())? {
                let file = file?;
                if file.path().extension().is_some_and(|e| e == "tmp") {
                    fs::remove_file(file.path())?;
                } else {
                    used += blocks(file.metadata()?.len());
                }
            }
        }
        Ok(Storage { dir, cap, used: Mutex::new(used), writes: Mutex::default() })
    }

    /// Count a write of this account; false if it has had its share of this minute.
    pub fn may_write(&self, account: &str, now: u64) -> bool {
        let mut writes = self.writes.lock().unwrap();
        if writes.minute != now / 60 {
            // A new map: the old one's memory goes back.
            *writes = Writes { minute: now / 60, of: HashMap::new() };
        }
        let count = writes.of.entry(account.to_owned()).or_default();
        *count += 1;
        *count <= WRITES_MAX
    }

    fn path(&self, account: &str, id: &str) -> PathBuf {
        debug_assert!(is_id(id) && account.bytes().all(|b| b.is_ascii_hexdigit()));
        self.dir.join(account).join(format!("{id}.save"))
    }

    pub fn list(&self, account: &str) -> io::Result<Vec<Entry>> {
        let mut out = Vec::new();
        let Some(files) = missing_is(fs::read_dir(self.dir.join(account)).map(Some), None)? else {
            return Ok(out);
        };
        for file in files {
            let path = file?.path();
            let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if path.extension().is_some_and(|e| e == "save")
                && is_id(id)
                && let Some((stamp, size)) = stamp_of(&path)?
            {
                out.push(Entry { id: id.to_owned(), size, stamp });
            }
        }
        Ok(out)
    }

    pub fn get(&self, account: &str, id: &str) -> io::Result<Option<(Stamp, Vec<u8>)>> {
        let Some(mut bytes) = missing_is(fs::read(self.path(account, id)).map(Some), None)? else {
            return Ok(None);
        };
        Ok(parse_head(&bytes).map(|stamp| (stamp, bytes.split_off(HEAD))))
    }

    /// Store a save in place of the one of time `replaces` (0: of none). Refused if another is there,
    /// but for one of the new save's own time: that is this save, sent again.
    pub fn put(&self, account: &str, id: &str, stamp: Stamp, replaces: u64, save: &[u8]) -> Result<(), Refusal> {
        if save.len() > SAVE_MAX {
            return Err(Refusal::Full("a save may have 256 KB"));
        }
        let path = self.path(account, id);
        let mut used = self.used();
        if let Some((old, _)) = stamp_of(&path)?
            && old.at != replaces
            && old.at != stamp.at
        {
            return Err(Refusal::Conflict(old.at));
        }

        let dir = self.dir.join(account);
        let is_new = !dir.is_dir();
        let (mut others, mut count) = (0, 0);
        if !is_new {
            for file in fs::read_dir(&dir)? {
                let file = file?;
                if file.path() != path {
                    others += file.metadata()?.len().saturating_sub(HEAD as u64);
                    count += 1;
                }
            }
        }
        if count >= SAVES_MAX || others + save.len() as u64 > ACCOUNT_MAX {
            return Err(Refusal::Full("an account may have 4 MB of saves"));
        }
        let before = missing_is(fs::metadata(&path).map(|m| blocks(m.len())), 0)?;
        let after = blocks((HEAD + save.len()) as u64) + if is_new { BLOCK } else { 0 };
        if after > before && *used + after - before > self.cap {
            return Err(Refusal::Full("this server has no room for more saves"));
        }

        if is_new {
            make_private_dir(&dir)?;
        }
        let part = path.with_extension("tmp");
        let written = write_whole(&part, stamp, save).and_then(|()| fs::rename(&part, &path));
        if let Err(e) = written {
            let _ = fs::remove_file(&part);
            if is_new {
                let _ = fs::remove_dir(&dir);
            }
            return Err(e.into());
        }
        *used = *used + after - before;
        Ok(())
    }

    pub fn delete(&self, account: &str, id: &str) -> io::Result<()> {
        let path = self.path(account, id);
        let mut used = self.used();
        let size = missing_is(fs::metadata(&path).map(|m| blocks(m.len())), 0)?;
        missing_is(fs::remove_file(&path), ())?;
        *used = used.saturating_sub(size);
        Ok(())
    }

    /// Remove all there is of an account.
    pub fn delete_all(&self, account: &str) -> io::Result<()> {
        let dir = self.dir.join(account);
        let mut used = self.used();
        let Some(files) = missing_is(fs::read_dir(&dir).map(Some), None)? else {
            return Ok(());
        };
        for file in files {
            let file = file?;
            let size = blocks(file.metadata()?.len());
            fs::remove_file(file.path())?;
            *used = used.saturating_sub(size);
        }
        fs::remove_dir(&dir)?;
        *used = used.saturating_sub(BLOCK);
        Ok(())
    }

    fn used(&self) -> MutexGuard<'_, u64> {
        self.used.lock().unwrap()
    }
}

pub fn make_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn write_whole(path: &Path, stamp: Stamp, save: &[u8]) -> io::Result<()> {
    let mut file = private().create(true).truncate(true).open(path)?;
    let mut head = [0; HEAD];
    head[..4].copy_from_slice(&MAGIC);
    head[4..12].copy_from_slice(&stamp.at.to_le_bytes());
    head[12] = stamp.open as u8;
    file.write_all(&head)?;
    file.write_all(save)?;
    file.sync_data()
}

fn parse_head(bytes: &[u8]) -> Option<Stamp> {
    let head = bytes.get(..HEAD)?;
    (head[..4] == MAGIC).then(|| Stamp { at: u64::from_le_bytes(head[4..12].try_into().unwrap()), open: head[12] != 0 })
}

/// The stamp of a save and its size. None if there is no save there, or a file that is not one.
fn stamp_of(path: &Path) -> io::Result<Option<(Stamp, u64)>> {
    let Some(file) = missing_is(fs::File::open(path).map(Some), None)? else {
        return Ok(None);
    };
    let size = file.metadata()?.len();
    let mut head = Vec::with_capacity(HEAD);
    file.take(HEAD as u64).read_to_end(&mut head)?;
    Ok(parse_head(&head).map(|stamp| (stamp, size - HEAD as u64)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Temp;

    const A: &str = "aa";
    const B: &str = "bb";

    fn open_at(at: u64) -> Stamp {
        Stamp { at, open: true }
    }

    fn storage(dir: &Temp, cap: u64) -> Storage {
        Storage::open(dir.0.join("saves"), cap).unwrap()
    }

    /// What `used` should be.
    fn recount(dir: &Temp) -> u64 {
        *storage(dir, 0).used()
    }

    #[test]
    fn saves_are_kept_listed_and_deleted() {
        let dir = Temp::new();
        let s = storage(&dir, 1 << 20);
        assert!(s.list(A).unwrap().is_empty() && s.get(A, "map").unwrap().is_none());
        s.put(A, "map", open_at(5), 0, b"one").unwrap();
        s.put(A, "pipes", Stamp { at: 6, open: false }, 0, &[7; 5000]).unwrap();
        s.put(B, "map", open_at(7), 0, b"theirs").unwrap();
        let mut list = s.list(A).unwrap();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            list,
            [
                Entry { id: "map".into(), size: 3, stamp: open_at(5) },
                Entry { id: "pipes".into(), size: 5000, stamp: Stamp { at: 6, open: false } },
            ]
        );
        assert_eq!(s.get(A, "map").unwrap(), Some((open_at(5), b"one".to_vec())));
        assert_eq!(*s.used(), 6 * BLOCK);
        assert_eq!(recount(&dir), 6 * BLOCK);
        s.delete(A, "map").unwrap();
        s.delete(A, "map").unwrap();
        assert!(s.get(A, "map").unwrap().is_none());
        assert_eq!(*s.used(), recount(&dir));
        s.delete_all(A).unwrap();
        s.delete_all(A).unwrap();
        assert!(!dir.0.join("saves/aa").exists());
        assert_eq!((*s.used(), recount(&dir)), (2 * BLOCK, 2 * BLOCK));
        assert_eq!(s.get(B, "map").unwrap().unwrap().1, b"theirs");
    }

    #[test]
    fn only_the_save_named_is_replaced() {
        let dir = Temp::new();
        let s = storage(&dir, 1 << 20);
        s.put(A, "map", open_at(100), 0, b"first").unwrap();
        // Another device knows of none, or of an older one.
        for replaces in [0, 50] {
            assert!(matches!(s.put(A, "map", open_at(200), replaces, b"x"), Err(Refusal::Conflict(100))));
        }
        assert_eq!(s.get(A, "map").unwrap().unwrap().1, b"first");
        s.put(A, "map", open_at(200), 100, b"second").unwrap();
        // The answer was lost and the save is sent again.
        s.put(A, "map", open_at(200), 100, b"second").unwrap();
        // Deleted meanwhile: there is nothing to overwrite.
        s.delete(A, "map").unwrap();
        s.put(A, "map", open_at(300), 200, b"third").unwrap();
        assert_eq!(s.get(A, "map").unwrap(), Some((open_at(300), b"third".to_vec())));
    }

    #[test]
    fn sizes_are_limited() {
        let dir = Temp::new();
        let s = storage(&dir, 1 << 30);
        let save = vec![1; SAVE_MAX + 1];
        assert!(matches!(s.put(A, "map", open_at(1), 0, &save), Err(Refusal::Full(_))));
        let names: Vec<String> = ('a'..='p').map(String::from).collect();
        for id in &names {
            s.put(A, id, open_at(1), 0, &save[1..]).unwrap();
        }
        assert!(matches!(s.put(A, "map", open_at(1), 0, b"x"), Err(Refusal::Full(_))), "4 MB are full");
        s.put(A, "a", open_at(2), 1, &save[1..]).unwrap();
        s.put(A, "a", open_at(3), 2, b"less").unwrap();
        s.put(A, "map", open_at(1), 0, b"x").unwrap();
        s.put(B, "map", open_at(1), 0, b"x").unwrap();
        assert_eq!(*s.used(), recount(&dir));
    }

    #[test]
    fn the_number_of_saves_is_limited() {
        let dir = Temp::new();
        let s = storage(&dir, 1 << 30);
        for i in 0..SAVES_MAX {
            let id: String = [i / 26, i % 26].iter().map(|&d| (b'a' + d as u8) as char).collect();
            s.put(A, &id, open_at(1), 0, b"x").unwrap();
        }
        assert!(matches!(s.put(A, "map", open_at(1), 0, b"x"), Err(Refusal::Full(_))));
    }

    #[test]
    fn the_whole_directory_is_limited() {
        let dir = Temp::new();
        let s = storage(&dir, 4 * BLOCK);
        s.put(A, "map", open_at(1), 0, b"x").unwrap();
        s.put(B, "map", open_at(1), 0, b"x").unwrap();
        assert!(matches!(s.put(B, "pipes", open_at(1), 0, b"x"), Err(Refusal::Full(_))));
        assert!(matches!(s.put("cc", "map", open_at(1), 0, b"x"), Err(Refusal::Full(_))));
        assert!(!dir.0.join("saves/cc").exists());
        s.put(A, "map", open_at(2), 1, b"y").unwrap();
        // Counted again after a restart.
        let s = storage(&dir, 4 * BLOCK);
        assert!(matches!(s.put(B, "pipes", open_at(1), 0, b"x"), Err(Refusal::Full(_))));
        s.delete_all(A).unwrap();
        s.put(B, "pipes", open_at(1), 0, b"x").unwrap();
    }

    #[test]
    fn writes_are_limited_by_the_minute() {
        let dir = Temp::new();
        let s = storage(&dir, 0);
        assert!((0..WRITES_MAX).all(|_| s.may_write(A, 600)));
        assert!(!s.may_write(A, 659));
        assert!(s.may_write(B, 659));
        assert!(s.may_write(A, 660));
    }

    #[test]
    fn a_write_is_whole_or_not_there() {
        let dir = Temp::new();
        let s = storage(&dir, 1 << 20);
        s.put(A, "map", open_at(1), 0, b"old").unwrap();
        // The write cannot finish: a directory sits where its temporary file goes.
        let part = dir.0.join("saves/aa/map.tmp");
        fs::create_dir(&part).unwrap();
        assert!(matches!(s.put(A, "map", open_at(2), 1, b"new"), Err(Refusal::Disk(_))));
        assert_eq!(s.get(A, "map").unwrap(), Some((open_at(1), b"old".to_vec())));
        fs::remove_dir(&part).unwrap();
        s.put(A, "map", open_at(2), 1, b"new").unwrap();
        assert!(!part.exists());
        // A crash in the middle of a write leaves this; it is never listed and goes at the next start.
        fs::write(&part, b"EFS1half").unwrap();
        assert_eq!(s.list(A).unwrap().len(), 1);
        storage(&dir, 1 << 20);
        assert!(!part.exists());
        // A damaged file reads as none and can be written over.
        fs::write(dir.0.join("saves/aa/map.save"), b"EFS").unwrap();
        assert!(s.get(A, "map").unwrap().is_none() && s.list(A).unwrap().is_empty());
        s.put(A, "map", open_at(3), 0, b"again").unwrap();
    }

    #[test]
    fn ids_are_plain_words() {
        for good in ["map", "a", &"z".repeat(32)] {
            assert!(is_id(good), "{good}");
        }
        for bad in ["", "../x", "..", ".", "a/b", "a\\b", "Map", "a1", "a b", "é", "a\0", "map.save", &"z".repeat(33)]
        {
            assert!(!is_id(bad), "{bad}");
        }
    }
}
