//! The person's zone, as the C library finds it: the file `TZ` names, or the rule it writes out; with `TZ` unset, the
//! system's own (`/etc/localtime`). A zone that can't be read is UTC's.
//!
//! A webmail person's zone is the one they chose (`ChosenZone`): the zone file their preference names, or the server's
//! own while they name none. It changes as they change it, with their App open.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use mm_kernel::seams::Outside;
use mm_kernel::zone::{Rule, Tzif, Utc, Zone};

/// Where the system keeps its zone files.
pub(crate) const ZONEINFO: &str = "/usr/share/zoneinfo";

/// The zone file at `path`, None where it can't be opened or isn't one.
pub(crate) fn read(path: &Path, outside: &dyn Outside) -> Option<Tzif> {
    outside.open(path).ok()?;
    Tzif::parse(&std::fs::read(path).ok()?)
}

/// The zone `tz` names, the value of `TZ`, None when it is unset.
pub fn person_zone(tz: Option<&str>, outside: &dyn Outside) -> Arc<dyn Zone> {
    let Some(tz) = tz else {
        return read(Path::new("/etc/localtime"), outside)
            .map_or_else(|| Arc::new(Utc) as Arc<dyn Zone>, |z| Arc::new(z));
    };
    let name = tz.strip_prefix(':').unwrap_or(tz);
    if name.is_empty() {
        return Arc::new(Utc);
    }
    // A name that climbs out of the zone files names none of them.
    let path = if name.starts_with('/') { PathBuf::from(name) } else { Path::new(ZONEINFO).join(name) };
    if !name.split('/').any(|part| part == "..")
        && let Some(zone) = read(&path, outside)
    {
        return Arc::new(zone);
    }
    match Rule::parse(name) {
        Some(rule) => Arc::new(rule),
        None => Arc::new(Utc),
    }
}

/// The zone file of the IANA name `name` (`Europe/Lisbon`), None where the system has none by that name or the name
/// isn't one: empty, absolute, or climbing out of the zone files.
pub fn named(name: &str, outside: &dyn Outside) -> Option<Tzif> {
    let named = !name.is_empty()
        && !name.starts_with('/')
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
    if !named {
        return None;
    }
    read(&Path::new(ZONEINFO).join(name), outside)
}

/// The zone a person chose, which they may change while their App is open: every use case handed it reads the new one
/// from then on. While they have chosen none, it is the server's own (`person_zone`).
#[derive(Debug)]
pub struct ChosenZone {
    own: Arc<dyn Zone>,
    chosen: RwLock<Option<Arc<dyn Zone>>>,
    following: Mutex<()>,
}

impl ChosenZone {
    /// The server's own zone `own`, until a person chooses another.
    pub fn new(own: Arc<dyn Zone>) -> ChosenZone {
        ChosenZone { own, chosen: RwLock::new(None), following: Mutex::new(()) }
    }

    /// From now on, the zone `kept` names as it reads the stored preference (`choose`); nothing changes when it can't
    /// read it (None). Those that follow at once take turns, each reading after the one before has chosen, so the zone
    /// in force is the last one stored, whichever order their writes and their follows ran in.
    pub fn follow(&self, kept: impl FnOnce() -> Option<String>, outside: &dyn Outside) {
        let _turn = self.following.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(name) = kept() {
            self.choose(&name, outside);
        }
    }

    /// From now on, the zone `name` names (`named`), or the server's own for "" and for a name the system has no zone
    /// file of. Whether it found that zone.
    pub fn choose(&self, name: &str, outside: &dyn Outside) -> bool {
        let found = named(name, outside).map(|zone| Arc::new(zone) as Arc<dyn Zone>);
        let chose = found.is_some();
        if let Ok(mut chosen) = self.chosen.write() {
            *chosen = found;
        }
        chose
    }

    fn now(&self) -> Arc<dyn Zone> {
        match self.chosen.read() {
            Ok(chosen) => chosen.clone().unwrap_or_else(|| self.own.clone()),
            Err(_) => self.own.clone(),
        }
    }
}

impl Zone for ChosenZone {
    fn offset_at(&self, utc: i64) -> i64 {
        self.now().offset_at(utc)
    }
}
