//! Read-only inventory of the current game profile. No player names, file
//! contents, or imported folders from other installations are needed here.
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// Folder, extension and minimum size. An unfinished film can consist of
// just its 12-byte archive header. Counts are files, not completed battles.
const CATEGORIES: [(&str, &str, u64); 3] = [
    ("Films", "rfm", 13),
    ("Screenshots", "png", 1),
    ("CampaignSave", "rcs", 1),
];

#[derive(Default)]
pub(super) struct Library {
    pub counts: [usize; 3],
    data: Option<PathBuf>,
    folders: [Option<PathBuf>; 3],
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

// Match aa-bevy's session::own_profile, including second-player overrides.
pub(super) fn profile() -> Option<PathBuf> {
    if let Some(dir) = env_path("OA_PROFILE_DIR") {
        return Some(dir);
    }
    let base = if cfg!(windows) {
        env_path("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env_path("HOME")?.join("Library/Application Support")
    } else {
        env_path("XDG_DATA_HOME").or_else(|| env_path("HOME").map(|p| p.join(".local/share")))?
    };
    Some(base.join("AxisAlliesRust"))
}

fn matches(path: &Path, index: usize, bytes: u64) -> bool {
    let (_, extension, minimum) = CATEGORIES[index];
    bytes >= minimum
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(std::ffi::OsStr::new(extension)))
}

pub(super) fn read() -> Library {
    let mut library = Library::default();
    let Some(data) = profile()
        .and_then(|dir| std::path::absolute(dir.join("data")).ok())
        .filter(|dir| dir.is_dir())
    else {
        return library;
    };
    for (i, (folder, _, _)) in CATEGORIES.iter().enumerate() {
        let dir = data.join(folder);
        let Ok(entries) = dir.read_dir() else {
            continue;
        };
        library.counts[i] = entries
            .flatten()
            .filter(|entry| {
                entry
                    .metadata()
                    .is_ok_and(|meta| meta.is_file() && matches(&entry.path(), i, meta.len()))
            })
            .count();
        library.folders[i] = Some(dir);
    }
    library.data = Some(data);
    library
}

impl Library {
    fn directory(&self, index: Option<usize>) -> Option<&Path> {
        match index {
            None => self.data.as_deref(),
            Some(i) => self.folders.get(i)?.as_deref(),
        }
    }

    /// Use the snapshot for hover and paint. Recheck on the actual click.
    pub fn available(&self, index: Option<usize>) -> bool {
        self.directory(index).is_some()
    }

    pub fn reveal(&self, index: Option<usize>) -> io::Result<()> {
        let dir = self
            .directory(index)
            .filter(|p| p.is_dir())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "This folder is unavailable.")
            })?;
        #[cfg(windows)]
        let mut opener = Command::new(
            env_path("SystemRoot")
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("explorer.exe"),
        );
        #[cfg(target_os = "macos")]
        let mut opener = Command::new("/usr/bin/open");
        #[cfg(not(any(windows, target_os = "macos")))]
        let mut opener = Command::new("xdg-open");
        // Pass the absolute path as one argument. Never invoke a command shell.
        let mut child = opener
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_expected_nonempty_files_and_skips_film_headers() {
        assert!(matches(Path::new("one.RfM"), 0, 13));
        assert!(!matches(Path::new("unused.RFM"), 0, 12));
        assert!(!matches(Path::new("metadata.TGI"), 0, 400));
        assert!(matches(Path::new("one.png"), 1, 10));
        assert!(!matches(Path::new("empty.PNG"), 1, 0));
        assert!(matches(Path::new("save.RCS"), 2, 30));
    }

    #[test]
    fn absent_or_invalid_folder_cannot_invoke_an_opener() {
        let empty = Library::default();
        for index in [None, Some(0), Some(3)] {
            assert!(!empty.available(index));
            assert_eq!(
                empty.reveal(index).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
        }
    }
}
