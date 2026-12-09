//! The file-store boundary for maps and films received from the session host.
use crate::file::FileStore;
use crate::{Error, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub(super) fn resource_name(units: &[u16], film: bool) -> Option<PathBuf> {
    let name = String::from_utf16(units).ok()?;
    let mut pieces = name.split(['/', '\\']);
    let folder = if film { "Films" } else { "Maps" };
    if !pieces.next()?.eq_ignore_ascii_case(folder) {
        return None;
    }
    let mut path = PathBuf::from(folder);
    for part in pieces {
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
        {
            return None;
        }
        let stem = part.split('.').next()?.trim_end().to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        {
            return None;
        }
        path.push(part);
    }
    let extension = if film { "rfm" } else { "rmp" };
    path.extension()?
        .eq_ignore_ascii_case(extension)
        .then_some(path)
}

struct Pending {
    file: NamedTempFile,
    destination: PathBuf,
    size: u64,
    written: u64,
    crc: u32,
}

pub(crate) struct Download {
    root: PathBuf,
    expected: Option<(PathBuf, u32, bool)>,
    pending: Option<Pending>,
    failure: Option<Error>,
}

fn invalid(message: &str) -> Error {
    Error::Protocol(message.into())
}

impl Download {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            expected: None,
            pending: None,
            failure: None,
        }
    }

    pub(super) fn expect(&mut self, name: Option<(&[u16], u32, bool)>) {
        self.pending = None;
        self.failure = None;
        self.expected = name.and_then(|(n, crc, film)| Some((resource_name(n, film)?, crc, film)));
    }

    pub(super) fn take_failure(&mut self) -> Option<Error> {
        self.failure.take()
    }

    fn destination(&self, name: &Path) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.root)?;
        let root = self.root.canonicalize()?;
        let mut parent = root.clone();
        for component in name.parent().unwrap_or(Path::new("")).iter() {
            parent.push(component);
            match std::fs::create_dir(&parent) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
            parent = parent.canonicalize()?;
            if !parent.starts_with(&root) || !parent.is_dir() {
                return Err(invalid("download folder is outside the profile"));
            }
        }
        Ok(parent.join(
            name.file_name()
                .ok_or_else(|| invalid("missing download filename"))?,
        ))
    }
}

impl FileStore for Download {
    fn open(&mut self, _: &[u16], _: u32) -> Result<()> {
        Err(invalid("download requires a transfer header"))
    }

    fn begin_receive(&mut self, name: &[u16], size: i32) -> Result<bool> {
        self.pending = None;
        let Some((expected, _, film)) = &self.expected else {
            return Ok(false);
        };
        if resource_name(name, *film).as_ref() != Some(expected) {
            return Ok(false);
        }
        let size = u64::try_from(size).map_err(|_| invalid("invalid download size"))?;
        let destination = self.destination(expected)?;
        let file = NamedTempFile::new_in(destination.parent().expect("profile subfolder"))?;
        self.pending = Some(Pending {
            file,
            destination,
            size,
            written: 0,
            crc: 0,
        });
        Ok(true)
    }

    fn is_open(&mut self) -> bool {
        self.pending.is_some()
    }
    fn read(&mut self, _: &mut [u8]) -> Result<usize> {
        Err(invalid("download is write-only"))
    }
    fn size(&mut self) -> Result<i32> {
        Err(invalid("download size comes from its header"))
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let p = self
            .pending
            .as_mut()
            .ok_or_else(|| invalid("no active download"))?;
        if bytes.len() as u64 > p.size - p.written {
            return Err(invalid("download exceeds its declared size"));
        }
        p.file.write_all(bytes)?;
        p.written += bytes.len() as u64;
        p.crc = crate::file::update_map_checksum(p.crc, bytes);
        Ok(())
    }

    fn finish_receive(&mut self) -> Result<()> {
        let p = self
            .pending
            .take()
            .ok_or_else(|| invalid("no active download"))?;
        let (_, crc, _) = self
            .expected
            .take()
            .ok_or_else(|| invalid("no requested download"))?;
        if p.written != p.size || p.crc != crc {
            return Err(invalid(
                "download size or checksum differs from the requested resource",
            ));
        }
        p.file
            .persist_noclobber(p.destination)
            .map_err(|e| e.error)?;
        Ok(())
    }

    fn receive_failed(&mut self, error: Error) -> Result<()> {
        self.pending = None;
        self.expected = None;
        self.failure = Some(error);
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        self.pending = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_requested_map_is_published() {
        let profile = tempfile::tempdir().unwrap();
        let mut file = Download::new(profile.path().to_owned());
        let name: Vec<_> = "Maps/Example.RMP".encode_utf16().collect();
        let other: Vec<_> = "Maps/Other.RMP".encode_utf16().collect();
        let dest = profile.path().join("Maps/Example.RMP");
        let bytes = b"complete";
        let request = Some((name.as_slice(), crate::file::map_checksum(bytes), false));
        assert!(!file.begin_receive(&name, 8).unwrap());
        file.expect(request);
        assert!(!file.begin_receive(&other, 8).unwrap());
        assert!(file.begin_receive(&name, 8).unwrap());
        file.write(&bytes[..2]).unwrap();
        file.close().unwrap();
        assert!(!dest.exists());

        assert!(file.begin_receive(&name, 8).unwrap());
        file.write(b"bad data").unwrap();
        assert!(file.finish_receive().is_err());
        assert!(!dest.exists());

        file.expect(request);
        assert!(file.begin_receive(&name, 8).unwrap());
        file.write(bytes).unwrap();
        assert!(!dest.exists());
        file.finish_receive().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
        file.expect(request);
        assert!(file.begin_receive(&name, 8).unwrap());
        file.write(bytes).unwrap();
        std::fs::write(&dest, b"existing map").unwrap();
        assert!(file.finish_receive().is_err());
        assert_eq!(std::fs::read(dest).unwrap(), b"existing map");
    }
}
