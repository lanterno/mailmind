//! Random walks over the change queue (`queue_world`), each from its seed alone: what a person files, marks, undoes and
//! drops from the tray, what the worker, a folder's sync and another client do, the trouble a server meets, and what
//! comes between one job's commands to it. After every step no message is lost, copied twice where its server can move,
//! or left hidden by nothing. Once all is over the queue is dry, and each message is where it was last asked to be,
//! with the marks last asked of it, and shown as its server has it.
//!
//! A walk that breaks tells its whole way. `WALKS=1000..3000` takes other seeds than the suite's few, and `WALK=6031`
//! tells one.

#![allow(clippy::unwrap_used)]

mod queue_world;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use mm_mailbox::command::Accepted;
use mm_mailbox::workers::{Stop, run_forever};
use queue_world::{ADA, BEA, Doing, FOLDERS, Row, Trouble, World, number};

struct Rng(u64);

impl Rng {
    fn from(seed: u64) -> Rng {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            rng.next();
        }
        rng
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
}

/// What a person wants of a message: where it is, and its marks in the order they were asked, by their change.
#[derive(Clone, Debug, Default)]
struct Wanted {
    folder: String,
    marks: Vec<(i64, &'static str, bool)>,
}

impl Wanted {
    fn holds(&self, flag: &str) -> bool {
        self.marks.iter().rev().find(|(_, asked, _)| *asked == flag).is_some_and(|(_, _, on)| *on)
    }
}

/// A walk's own state: what is wanted, what is still to be tried, and all it did.
struct Way {
    rng: Rng,
    wanted: BTreeMap<String, Wanted>,
    to_try: Vec<Accepted>,
    /// Each move by its change, and the group its Undo is under: its message, and where it was.
    moves: BTreeMap<i64, (String, String)>,
    undoable: Vec<i64>,
    /// The message each mark is of, and the marks that took the place of one that may have been at the server.
    marks: BTreeMap<i64, String>,
    took_a_place: BTreeSet<i64>,
    given_back: BTreeSet<i64>,
    /// The messages no one can say more of than that they are shown as their server has them: another client had a hand
    /// in them, or a person asked something of a row the server had emptied unheard. And those whose marks alone.
    /// Of one, no one can say more of its twin either: where no UID says which is which, one is taken for the other.
    anywhere: BTreeSet<String>,
    marked_anyhow: BTreeSet<String>,
    /// How many things may come between the commands of the job under way.
    between: usize,
    told: Vec<String>,
}

struct Walk {
    w: World,
    way: Mutex<Way>,
    /// The Inbox held one message twice, as "INBOX 1" and "INBOX 2".
    twins: bool,
    refusals: bool,
    another_client: bool,
}

type Broke = Result<(), String>;

impl Walk {
    fn way(&self) -> MutexGuard<'_, Way> {
        self.way.lock().unwrap()
    }

    fn tell(&self, what: String) {
        self.way().told.push(what);
    }

    /// No one can say more of this message than that it is shown as its server has it, nor of its twin.
    fn unsure_of(&self, way: &mut Way, words: &str) {
        way.anywhere.insert(words.to_owned());
        if self.twins && words != "INBOX 3" {
            way.anywhere.extend(["INBOX 1".to_owned(), "INBOX 2".to_owned()]);
        }
    }

    /// The rows of the messages the walk is about.
    fn rows(&self) -> Vec<Row> {
        self.w.rows(ADA).into_iter().filter(|row| row.words.starts_with("INBOX ")).collect()
    }

    // ── what a person asks, which waits for no gate ──

    fn file(&self, how: &str) {
        let listed: Vec<Row> = self.rows().into_iter().filter(|r| r.hidden.is_none()).collect();
        if listed.is_empty() {
            return;
        }
        let (row, to) = {
            let rng = &mut self.way().rng;
            (rng.pick(&listed), rng.pick(&FOLDERS[1..]))
        };
        if row.folder == to {
            return;
        }
        let (kind, named) = match to {
            "Archive" => ("archive", None),
            "Trash" => ("trash", None),
            _ => ("move", Some(to)),
        };
        let accepted = self.w.files(kind, row.pk, named, &self.way().moves.len().to_string()).unwrap();
        let id = number(&accepted);
        let mut way = self.way();
        way.told.push(format!("{how}#{id} {kind} '{}' of {}/{}", row.words, row.folder, row.uid));
        way.wanted.get_mut(&row.words).unwrap().folder = to.to_owned();
        way.moves.insert(id, (row.words, row.folder));
        way.undoable.push(id);
        way.to_try.push(accepted);
    }

    fn mark(&self, how: &str) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let (row, flag, on) = {
            let rng = &mut self.way().rng;
            (rng.pick(&rows), rng.pick(&["flagged", "seen"]), rng.chance(60))
        };
        let accepted = self.w.marks(row.pk, flag, on).unwrap();
        let id = number(&accepted);
        let mut way = self.way();
        way.told.push(format!("{how}#{id} {flag}={on} '{}' of {}/{} {:?}", row.words, row.folder, row.uid, row.hidden));
        if rows.iter().any(|other| other.words == row.words && other.pk != row.pk) {
            // Its move's answer was lost and the folder it went to read since, so it is shown twice, and marked on
            // each.
            self.unsure_of(&mut way, &row.words);
        }
        // It takes the place of one of its flag still on its way.
        let gone = |other: i64| self.w.command(other).is_none();
        let marks = &mut way.wanted.get_mut(&row.words).unwrap().marks;
        let before = marks.len();
        marks.retain(|(other, asked, _)| *asked != flag || !gone(*other));
        let took = marks.len() < before;
        marks.push((id, flag, on));
        if took {
            way.took_a_place.insert(id);
        }
        way.marks.insert(id, row.words);
        way.to_try.push(accepted);
    }

    /// Another client files or marks a message, which this process hears of by a sync alone.
    fn other_client(&self, how: &str) {
        let all: Vec<_> = self.w.server.all(ADA).into_iter().filter(|(_, _, w, _)| w.starts_with("INBOX ")).collect();
        let mut way = self.way();
        let (Some(_), to, marks) = (all.first(), way.rng.pick(&FOLDERS), way.rng.chance(40)) else { return };
        let (folder, uid, words, _) = way.rng.pick(&all);
        let (account, uids) = (ADA.to_owned(), vec![uid]);
        let doing = if marks || folder == to {
            Doing::Store { account, folder, uids, add: uid % 2 == 0, flags: vec!["\\Flagged".to_owned()] }
        } else {
            Doing::Move { account, from: folder, uids, to: to.to_owned() }
        };
        self.w.server.another_client(&doing);
        way.told.push(format!("{how}another client: {doing:?} ('{words}')"));
        self.unsure_of(&mut way, &words);
    }

    fn sync(&self, how: &str) {
        let folder = self.way().rng.pick(&FOLDERS);
        let said = self.w.ingest.sync_folder(ADA, folder, false, None);
        self.tell(format!("{how}sync of {folder}: {}", if said.is_ok() { "ok" } else { "failed" }));
    }

    fn time(&self) {
        let by = self.way().rng.pick(&[5i64, 25, 61, 1000]);
        self.w.later(by);
        if by > 60 {
            // Whatever a silent server was at, it is done with within the minute it is left alone.
            self.w.server.finish();
        }
        self.tell(format!("{by} s pass"));
    }

    fn trouble(&self) {
        let mut way = self.way();
        let verb = way.rng.pick(&["LOGIN", "SELECT", "FETCH", "MOVE", "MOVE", "STORE", "COPY", "EXPUNGE"]);
        let mut kinds = vec![Trouble::Lost, Trouble::DoneUnheard, Trouble::StillAt];
        if self.refusals {
            kinds.push(Trouble::No);
        }
        let what = way.rng.pick(&kinds);
        way.told.push(format!("the next {verb} meets {what:?}"));
        self.w.server.meets(ADA, verb, what);
    }

    /// What may come between a job's commands: nothing that waits for the gate it holds.
    fn between(&self) {
        let what = {
            let mut way = self.way();
            if way.between == 0 || !way.rng.chance(12) {
                return;
            }
            way.between -= 1;
            way.rng.below(if self.another_client { 7 } else { 5 })
        };
        let how = "      ~ ";
        match what {
            0 => self.file(how),
            1 | 2 => self.mark(how),
            3 => self.sync(how),
            4 => {
                self.w.commands.release(ADA).unwrap();
                self.tell(format!("{how}its changes let go"));
            }
            _ => self.other_client(how),
        }
    }

    // ── what asks for the gate ──

    /// What the server was asked to change since this was last told.
    fn asked(&self) -> String {
        let asked = self.w.server.heard();
        let changes = asked.iter().filter(|said| ["MOVE", "COPY", "STOR", "EXPU"].contains(&&said[..4]));
        changes.map(|said| format!("\n         {said}")).collect()
    }

    fn try_one(&self) {
        let accepted = {
            let mut way = self.way();
            let n = way.to_try.len();
            if n == 0 {
                return;
            }
            let at = way.rng.below(n);
            way.to_try.remove(at)
        };
        let id = number(&accepted);
        self.tell(format!("try of #{id}"));
        let came_to = self.w.tries(&accepted);
        self.tell(format!("   -> #{id} {came_to:?}{}", self.asked()));
    }

    fn pass(&self) {
        self.tell("the worker's pass".to_owned());
        self.w.passes();
        self.tell(format!("   -> passed{}", self.asked()));
    }

    fn undo(&self) {
        let id = {
            let mut way = self.way();
            let n = way.undoable.len();
            if n == 0 {
                return;
            }
            let at = if way.rng.chance(70) { n - 1 } else { way.rng.below(n) };
            way.undoable[at]
        };
        let group = self.way().moves.keys().position(|other| *other == id).unwrap().to_string();
        self.tell(format!("undo of #{id}"));
        let undone = self.w.undone(&group);
        let asked = self.asked();
        let mut way = self.way();
        let (words, from) = way.moves[&id].clone();
        if undone.is_ok() {
            way.undoable.retain(|other| *other != id);
            if way.moves.iter().any(|(other, (moved, _))| *other > id && *moved == words) {
                // Filed again since, or as this was at the server: that may still be to come, or done and stand.
                self.unsure_of(&mut way, &words);
            }
            way.wanted.get_mut(&words).unwrap().folder = from;
        } else {
            // It may have gone back all the same, its answer lost: what is asked of the row it left meets nothing.
            self.unsure_of(&mut way, &words);
        }
        way.told.push(format!("   -> {undone:?}{asked}"));
    }

    fn discard(&self) {
        let open: Vec<_> = self.w.queue().into_iter().filter(|(_, _, state)| state != "done").collect();
        if open.is_empty() {
            return;
        }
        let (id, kind, state) = self.way().rng.pick(&open);
        let begun = self.w.command(id).is_some_and(|change| change.begun);
        self.tell(format!("discard of #{id} ({kind}, {state}{})", if begun { ", begun" } else { "" }));
        let gone = self.w.discards(ADA, id);
        let asked = self.asked();
        let mut way = self.way();
        let dropped = matches!(gone, Ok(Some(_))) && state != "error";
        match (way.moves.get(&id).cloned(), &gone) {
            (Some((words, from)), Ok(_)) if dropped => way.wanted.get_mut(&words).unwrap().folder = from,
            (Some((words, _)), Err(_)) => self.unsure_of(&mut way, &words),
            (None, Ok(_)) if dropped => Self::forget_mark(&mut way, id),
            _ => {}
        }
        way.told.push(format!("   -> {:?}{asked}", gone.map(|gone| gone.is_some())));
    }

    /// The mark `id` was given back: what stood before it stands again, or no one can say where it took the place of
    /// one that may have reached the server.
    fn forget_mark(way: &mut Way, id: i64) {
        let words = way.marks[&id].clone();
        way.wanted.get_mut(&words).unwrap().marks.retain(|(other, _, _)| *other != id);
        if way.took_a_place.contains(&id) {
            way.marked_anyhow.insert(words);
        }
    }

    // ── what holds ──

    /// A change its server refused is as if it was never asked.
    fn refused(&self) {
        let errors: Vec<i64> =
            self.w.queue().into_iter().filter(|(_, _, state)| state == "error").map(|(id, _, _)| id).collect();
        let mut way = self.way();
        for id in errors {
            if !way.given_back.insert(id) {
                continue;
            }
            way.told.push(format!("   (#{id} was refused)"));
            match way.moves.get(&id).cloned() {
                Some((words, from)) => way.wanted.get_mut(&words).unwrap().folder = from,
                None => Self::forget_mark(&mut way, id),
            }
        }
    }

    /// A move whose answer was lost finds its message by its Message-ID where it went, and may take its twin for it.
    fn unheard(&self) {
        let mut way = self.way();
        let moves: Vec<_> = way.moves.iter().map(|(id, (words, _))| (*id, words.clone())).collect();
        for (id, words) in moves {
            if self.twins && self.w.command(id).is_some_and(|change| change.begun && !change.applied) {
                self.unsure_of(&mut way, &words);
            }
        }
    }

    /// Whether a message moves in one command, so that nothing cut short leaves two of it.
    fn moves_whole(&self) -> bool {
        self.w.server.offers("MOVE") && !self.refusals
    }

    fn holds(&self) -> Broke {
        self.refused();
        self.unheard();
        let on_server = self.w.server.all(ADA);
        for words in self.way().wanted.keys() {
            let live = |flags: &[String]| !flags.contains(&"\\Deleted".to_owned());
            let there = on_server.iter().filter(|(_, _, w, _)| w == words);
            let (copies, alive) = there.fold((0, 0), |(n, a), (_, _, _, f)| (n + 1, a + usize::from(live(f))));
            // Cut short as it is removed by copy, the only copy left may be flagged \Deleted until its move is done
            // with.
            if copies == 0 || (alive == 0 && self.moves_whole()) {
                return Err(format!("'{words}' is nowhere on its server"));
            }
            if copies > 1 && self.moves_whole() {
                return Err(format!("'{words}' is on its server {copies} times"));
            }
        }
        let on_their_way: BTreeSet<i64> = (self.w.queue().into_iter())
            .filter(|(_, _, state)| state == "queued" || state == "running")
            .map(|(id, _, _)| id)
            .collect();
        match self.rows().into_iter().find(|row| row.hidden.is_some_and(|by| !on_their_way.contains(&by))) {
            Some(row) => Err(format!("{row:?} is hidden by no change on its way")),
            None => Ok(()),
        }
    }

    /// Everything still to come comes, with no more trouble, and every folder is read again.
    fn settle(&self) -> Broke {
        self.w.server.meets_no_more();
        self.w.server.finish();
        self.way().between = 0;
        self.tell("settling".to_owned());
        while !self.way().to_try.is_empty() {
            self.try_one();
        }
        for _ in 0..10 {
            self.w.later(1000);
            self.pass();
        }
        self.refused();
        let left: Vec<_> =
            self.w.queue().into_iter().filter(|(_, _, state)| state != "done" && state != "error").collect();
        if !left.is_empty() {
            return Err(format!("the queue didn't run dry: {left:?}"));
        }
        self.w.sync(ADA, &FOLDERS);
        for folder in FOLDERS {
            self.w.reconcile(ADA, folder);
        }
        self.as_wanted()
    }

    /// Each message is where it was last asked to be and marked as last asked, and shown so.
    fn as_wanted(&self) -> Broke {
        let (rows, way) = (self.rows(), self.way());
        for (words, wanted) in &way.wanted {
            let mut there = self.w.server.at(ADA, words);
            there.retain(|(_, _, flags)| !flags.contains(&"\\Deleted".to_owned()));
            let [(folder, uid, flags)] = &there[..] else {
                // Copied again where it couldn't be told that a copy had landed: twice there, rather than nowhere.
                if self.moves_whole() || there.is_empty() {
                    return Err(format!("'{words}' is in {there:?}"));
                }
                continue;
            };
            let known = !way.anywhere.contains(words);
            if known && *folder != wanted.folder {
                return Err(format!("'{words}' is in {folder}, and was wanted in {}", wanted.folder));
            }
            let has = |flag: &str| flags.iter().any(|held| held == flag);
            let marked = (has("\\Flagged"), has("\\Seen"));
            if known && !way.marked_anyhow.contains(words) && marked != (wanted.holds("flagged"), wanted.holds("seen"))
            {
                return Err(format!("'{words}' has {flags:?}, and was marked {:?}", wanted.marks));
            }
            let mine: Vec<&Row> = rows.iter().filter(|row| row.words == *words).collect();
            let shown = |row: &Row| (row.folder.clone(), row.uid, row.hidden, (row.flagged, row.seen));
            if mine.len() != 1 || shown(mine[0]) != (folder.clone(), i64::from(*uid), None, marked) {
                return Err(format!("'{words}' is at {folder}/{uid} with {flags:?}, and is shown as {mine:?}"));
            }
        }
        Ok(())
    }

    fn step(&self) -> Broke {
        let step = {
            let mut way = self.way();
            way.between = 2;
            way.rng.below(if self.another_client { 23 } else { 20 })
        };
        match step {
            0..=2 => self.file(""),
            3..=6 => self.mark(""),
            7..=10 => self.try_one(),
            11 | 12 => self.pass(),
            13 | 14 => self.trouble(),
            15 => self.sync(""),
            16 => self.time(),
            17 | 18 => self.undo(),
            19 => self.discard(),
            _ => self.other_client(""),
        }
        self.holds()
    }
}

/// The walk of `seed`, which says what its server offers, whether the Inbox holds one message twice, and who else there
/// is; and all it did, where it broke.
fn walk(seed: u64) -> (Broke, String) {
    let mut rng = Rng::from(seed);
    let mut offers = Vec::new();
    for (capability, percent) in [("MOVE", 65), ("UIDPLUS", 60), ("CONDSTORE", 60)] {
        if rng.chance(percent) {
            offers.push(capability);
        }
    }
    let (twins, refusals, another_client) = (rng.chance(40), rng.chance(25), rng.chance(25));
    let mids: &[&str] = if twins { &["<a@x>", "<a@x>", "<b@x>"] } else { &["<a@x>", "<b@x>"] };
    let told = vec![format!("the server offers {offers:?}, the Inbox holds {mids:?}")];
    let w = World::new(&offers);
    w.server.holds(ADA, "INBOX", mids);
    for folder in &FOLDERS[1..] {
        w.server.holds(ADA, folder, &[&format!("<kept-{folder}@x>")]);
    }
    w.sync(ADA, &FOLDERS);
    let wanted = |n: usize| (format!("INBOX {n}"), Wanted { folder: "INBOX".to_owned(), marks: Vec::new() });
    let way = Way {
        rng,
        wanted: (1..=mids.len()).map(wanted).collect(),
        to_try: Vec::new(),
        moves: BTreeMap::new(),
        undoable: Vec::new(),
        marks: BTreeMap::new(),
        took_a_place: BTreeSet::new(),
        given_back: BTreeSet::new(),
        anywhere: BTreeSet::new(),
        marked_anyhow: BTreeSet::new(),
        between: 0,
        told,
    };
    let walk = Arc::new(Walk { w, way: Mutex::new(way), twins, refusals, another_client });
    let hooked = Arc::downgrade(&walk);
    walk.w.server.between(Some(Arc::new(move || {
        if let Some(walk) = hooked.upgrade() {
            walk.between();
        }
    })));
    let broke = (0..24).try_for_each(|_| walk.step()).and_then(|()| walk.settle());
    walk.w.server.between(None);
    let told = walk.way().told.iter().map(|said| format!("  {said}\n")).collect();
    (broke, told)
}

#[test]
fn whatever_comes_in_whatever_order_every_message_ends_where_it_was_last_asked_to_be() {
    if let Ok(seed) = std::env::var("WALK") {
        let (broke, told) = walk(seed.parse().unwrap());
        eprintln!("{told}");
        return assert_eq!(broke, Ok(()));
    }
    let seeds = std::env::var("WALKS").unwrap_or_else(|_| "1..100".to_owned());
    let (from, to) = seeds.split_once("..").unwrap();
    let (next, to): (_, u64) = (AtomicU64::new(from.parse().unwrap()), to.parse().unwrap());
    let broken: Mutex<Vec<(u64, String)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::SeqCst);
                    if seed >= to {
                        return;
                    }
                    if let (Err(why), told) = walk(seed) {
                        broken.lock().unwrap().push((seed, format!("walk {seed}: {why}\n{told}")));
                    }
                }
            });
        }
    });
    let mut broken = broken.into_inner().unwrap();
    broken.sort_by_key(|(_, told)| told.len());
    let seeds: Vec<u64> = broken.iter().map(|(seed, _)| *seed).collect();
    assert!(broken.is_empty(), "{seeds:?} broke, the shortest:\n{}", broken[0].1);
}

/// People, the worker, syncs and the clock on threads of their own, over two accounts at once: nothing waits for good,
/// and nothing is left running.
#[test]
fn many_at_once_leave_no_change_behind() {
    let w = World::new(&["MOVE", "UIDPLUS", "CONDSTORE"]);
    for account in [ADA, BEA] {
        let mids: Vec<String> = (0..12).map(|n| format!("<{n}-{account}>")).collect();
        w.server.holds(account, "INBOX", &mids.iter().map(String::as_str).collect::<Vec<_>>());
        for folder in &FOLDERS[1..] {
            w.server.holds(account, folder, &[]);
        }
        w.sync(account, &FOLDERS);
    }
    let (over, stop, groups) = (AtomicBool::new(false), Stop::default(), AtomicU64::new(0));
    let person = |mut rng: Rng| {
        while !over.load(Ordering::SeqCst) {
            let account = rng.pick(&[ADA, BEA]);
            let row = rng.pick(&w.rows(account));
            match rng.below(12) {
                0..=3 if row.folder != "Clients" => {
                    let group = groups.fetch_add(1, Ordering::SeqCst).to_string();
                    if let Some(accepted) = w.files("move", row.pk, Some("Clients"), &group) {
                        w.tries(&accepted);
                        w.commands.kick();
                    }
                }
                0..=6 => {
                    if let Some(accepted) = w.marks(row.pk, rng.pick(&["seen", "flagged"]), rng.chance(50)) {
                        w.tries(&accepted);
                        w.commands.kick();
                    }
                }
                7 | 8 => drop(w.undo.undo_last()),
                9 => drop(w.ingest.sync_folder(account, rng.pick(&FOLDERS), false, None)),
                10 => w.server.meets(account, rng.pick(&["LOGIN", "MOVE", "STORE"]), Trouble::Lost),
                _ => {
                    w.later(25);
                    w.commands.release(account).unwrap();
                }
            }
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| run_forever(&*w.commands, &stop));
        let people: Vec<_> = (1..=4).map(|seed| scope.spawn(move || person(Rng::from(seed)))).collect();
        std::thread::sleep(Duration::from_secs(1));
        over.store(true, Ordering::SeqCst);
        people.into_iter().for_each(|person| person.join().unwrap());
        stop.stop();
    });
    w.server.meets_no_more();
    for _ in 0..10 {
        w.later(1000);
        w.passes();
    }
    assert!(w.queue().iter().all(|(_, _, state)| state == "done"), "{:?}", w.queue());
    for account in [ADA, BEA] {
        w.sync(account, &FOLDERS);
        FOLDERS.iter().for_each(|folder| w.reconcile(account, folder));
        let shown: BTreeSet<_> =
            w.rows(account).into_iter().map(|row| (row.words, row.folder, row.uid, row.seen, row.flagged)).collect();
        let there: BTreeSet<_> = (w.server.all(account).into_iter())
            .map(|(folder, uid, words, flags)| {
                let has = |flag: &str| flags.iter().any(|held| held == flag);
                (words, folder, i64::from(uid), has("\\Seen"), has("\\Flagged"))
            })
            .collect();
        assert_eq!((shown.len(), &shown), (12, &there), "each message once, and shown as its server has it");
    }
}
