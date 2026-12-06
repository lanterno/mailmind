//! What a webmail person's App may touch beyond itself: the `Outside` every one of their files and hosts is asked of.
//!
//! An install serves many people from one process, each from an App of their own over their own folder
//! (`people/<id>`). Their App opens files only there and in the page's build, beside the system's zone files, which
//! say what time it is where they are; never another person's folder, the install's own files or the shared `/tmp`:
//! their temporary files are in their own folder's `tmp` (`temporary`). It starts no program. Whatever it lets
//! through is then asked of the process's own `Outside` (the system's, or a test's tripwire), which has the last word.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use mm_kernel::seams::{Outside, Tripped};

/// The folder in a person's own that holds their temporary files.
pub const TMP: &str = "tmp";

/// The system's files a person's App reads besides their own: the zone the install runs in, and the zone files a
/// person's zone and an invite's are read from (`mm_store::zone_file`).
const SYSTEM_READS: [&str; 2] = ["/etc/localtime", "/usr/share/zoneinfo"];

/// One person's `Outside`: their folder and the page's build, and nothing else of the disk.
#[derive(Debug)]
pub struct PersonOutside {
    inner: Arc<dyn Outside>,
    folder: PathBuf,
    dist: PathBuf,
}

impl PersonOutside {
    /// A person's, over their `folder` (`people/<id>`) and the page's build in `dist`, asking `inner` of whatever it
    /// lets through.
    pub fn new(inner: Arc<dyn Outside>, folder: PathBuf, dist: PathBuf) -> PersonOutside {
        PersonOutside { inner, folder, dist }
    }

    /// The folder for the person's temporary files: `tmp` in their own.
    pub fn temporary(&self) -> PathBuf {
        self.folder.join(TMP)
    }

    /// Whether `path` is in the person's folder, the page's build or the system's zone files, judged by its text: a
    /// path that climbs (`..`) or isn't absolute is in none of them.
    fn opens(&self, path: &Path) -> bool {
        let climbs = path.components().any(|part| matches!(part, Component::ParentDir | Component::CurDir));
        if climbs || !path.is_absolute() {
            return false;
        }
        let system = SYSTEM_READS.iter().map(Path::new);
        [self.folder.as_path(), self.dist.as_path()].into_iter().chain(system).any(|within| path.starts_with(within))
    }
}

impl Outside for PersonOutside {
    fn open(&self, path: &Path) -> Result<(), Tripped> {
        if !self.opens(path) {
            return Err(Tripped("a file outside the person's folder".into()));
        }
        self.inner.open(path)
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        self.inner.reach(host)
    }

    /// A person's App starts no program: no 1Password, no Keychain tool, nothing else.
    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Err(Tripped("a program, which a person's App never starts".into()))
    }
}
