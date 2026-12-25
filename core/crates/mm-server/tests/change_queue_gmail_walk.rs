//! Random walks over the change queue on Gmail (`queue_world`): messages filed, archived and thrown away from whichever
//! list shows them, one under another's Message-ID among them, taken back, discarded and tried again, as answers are
//! lost, another client files them too and a label is numbered afresh. Once all is over the queue is dry, no message is
//! gone from the server, and every label is listed as its server has it.
//!
//! `WALKS=1000..3000` takes other seeds than the suite's few, and `WALK=6031` tells one.

#![allow(clippy::unwrap_used)]

mod queue_world;

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use queue_world::{ALL_MAIL as ALL, Doing, GMAIL, Row, Trouble, World, number};

const SPAM: &str = "[Gmail]/Spam";
const TRASH: &str = "[Gmail]/Trash";
const FOLDERS: [&str; 6] = ["INBOX", "Clients", "Travel", ALL, SPAM, TRASH];
/// Each message, its Message-ID and the labels it has: the last two are two mails under one.
const MAIL: [(&str, &str, &[&str]); 5] = [
    ("one", "<one@example.test>", &["INBOX", "Clients", ALL]),
    ("two", "<two@example.test>", &["INBOX", ALL]),
    ("three", "<three@example.test>", &["Clients", "Travel", ALL]),
    ("four", "<four@example.test>", &["INBOX", "Travel", ALL]),
    ("forged", "<four@example.test>", &[SPAM]),
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((z ^ (z >> 31)) % n as u64).unwrap()
    }

    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
}

fn step(w: &World, rng: &mut Rng, group: usize, told: &mut Vec<String>) {
    let shown: Vec<_> = w.rows(GMAIL).into_iter().filter(|row| row.hidden.is_none()).collect();
    let open: Vec<_> = w.queue().into_iter().filter(|(_, _, state)| state != "done").collect();
    match rng.below(16) {
        0..=5 if !shown.is_empty() => {
            let row = rng.pick(&shown);
            // The forged one stays out of All Mail: an archive finds its message there by its Message-ID.
            let out = row.words == "forged";
            let (kind, to) = rng.pick(if out {
                &[("trash", None), ("junk", None)] as &[_]
            } else {
                &[
                    ("archive", None),
                    ("trash", None),
                    ("junk", None),
                    ("move", Some("Travel")),
                    ("move", Some(SPAM)),
                    ("move", Some("INBOX")),
                ]
            });
            told.push(format!("{group}: {kind} {to:?} of {} in {}", row.words, row.folder));
            if rng.below(4) == 0 {
                w.server.meets(GMAIL, "LOGIN", Trouble::Lost);
            }
            // By itself, or with all its label lists.
            let whole = rng.below(3) == 0;
            let with =
                |other: &&Row| other.pk == row.pk || whole && other.folder == row.folder && other.words != "forged";
            let pks: Vec<i64> = shown.iter().filter(with).map(|row| row.pk).collect();
            match &w.files_each(kind, &pks, to, &group.to_string())[..] {
                [] => {}
                [accepted] => told.push(format!("   #{} {:?}", number(accepted), w.tries(accepted))),
                accepted => told.push(format!("   {:?}", w.tries_together(accepted))),
            }
        }
        6 | 7 => {
            let undone = rng.below(group + 1);
            told.push(format!("undo of {undone}: {:?}", w.undone(&undone.to_string()).map(|it| it.reversed)));
        }
        8 if !open.is_empty() => {
            let (id, kind, state) = rng.pick(&open);
            told.push(format!("discard of #{id} ({kind}, {state}): {}", w.discards(GMAIL, id).is_ok()));
        }
        9 if !open.is_empty() => {
            let (id, kind, state) = rng.pick(&open);
            told.push(format!("retry of #{id} ({kind}, {state}): {}", w.commands.retry(id).is_ok()));
        }
        10 | 11 => {
            let verb = rng.pick(&["LOGIN", "MOVE", "STORE", "SELECT"]);
            let trouble = rng.pick(&[Trouble::Lost, Trouble::DoneUnheard, Trouble::No]);
            told.push(format!("{verb} is to meet {trouble:?}"));
            w.server.meets(GMAIL, verb, trouble);
        }
        12 => {
            let folder = rng.pick(&["INBOX", "Clients", "Travel"]);
            told.push(format!("{folder} is numbered afresh"));
            w.server.renumber(GMAIL, folder, &["four", "two"]);
        }
        13 => {
            // Not one of the two under one Message-ID: with an answer lost too, nothing tells which of them went.
            let mut inbox = w.server.all(GMAIL);
            inbox.retain(|(folder, _, words, _)| folder == "INBOX" && !["four", "forged"].contains(&words.as_str()));
            if !inbox.is_empty() {
                let (folder, uid, words, _) = rng.pick(&inbox);
                told.push(format!("another client archives {words}"));
                let account = GMAIL.to_owned();
                w.server.another_client(&Doing::Label { account, folder, uids: vec![uid], add: false });
            }
        }
        14 => {
            let folder = rng.pick(&FOLDERS);
            told.push(format!("{folder} is synced"));
            let _ = w.ingest.sync_folder(GMAIL, folder, false, None);
        }
        _ => {
            told.push("time passes".to_owned());
            w.later(90);
            w.passes();
        }
    }
}

/// What isn't as it should be once all is over.
fn broke(w: &World) -> Option<String> {
    w.server.meets_no_more();
    for _ in 0..4 {
        w.later(4000);
        w.passes();
        w.sync(GMAIL, &FOLDERS);
        FOLDERS.iter().for_each(|folder| w.reconcile(GMAIL, folder));
    }
    let waits: Vec<_> = w.queue().into_iter().filter(|(_, _, state)| !matches!(&**state, "done" | "error")).collect();
    if !waits.is_empty() {
        return Some(format!("{waits:?} still waits"));
    }
    if let Some((words, ..)) = MAIL.iter().find(|(words, ..)| w.server.at(GMAIL, words).is_empty()) {
        return Some(format!("{words} is lost"));
    }
    let live = w.server.all(GMAIL).into_iter().filter(|(.., flags)| !flags.contains(&"\\Deleted".to_owned()));
    let there: BTreeSet<_> = live.map(|(folder, uid, words, _)| (folder, i64::from(uid), words)).collect();
    let rows = w.rows(GMAIL).into_iter().filter(|row| row.hidden.is_none());
    let listed: BTreeSet<_> = rows.map(|row| (row.folder, row.uid, row.words)).collect();
    let unlisted: Vec<_> = there.difference(&listed).collect();
    let not_there: Vec<_> = listed.difference(&there).collect();
    (there != listed).then(|| format!("not listed: {unlisted:?}, listed and not there: {not_there:?}"))
}

fn walk(seed: u64) -> (Option<String>, Vec<String>) {
    let w = World::new(&["MOVE", "UIDPLUS", "CONDSTORE"]);
    for folder in FOLDERS {
        w.server.holds(GMAIL, folder, &[]);
        for (words, mid, _) in MAIL.iter().filter(|(_, _, labels)| labels.contains(&folder)) {
            w.server.arrives(GMAIL, folder, mid, words);
        }
    }
    w.sync(GMAIL, &FOLDERS);
    let (mut rng, mut told) = (Rng(seed), Vec::new());
    (0..18).for_each(|group| step(&w, &mut rng, group, &mut told));
    (broke(&w), told)
}

#[test]
fn whatever_comes_every_label_ends_listed_as_its_server_has_it() {
    let one = std::env::var("WALK").ok().map(|seed| seed.parse::<u64>().unwrap());
    let seeds = std::env::var("WALKS").unwrap_or_else(|_| "0..60".to_owned());
    let (from, to) = seeds.split_once("..").unwrap();
    let (from, to) = one.map_or_else(|| (from.parse().unwrap(), to.parse().unwrap()), |one| (one, one + 1));
    let next = AtomicU64::new(from);
    let broken: Mutex<Vec<(u64, String)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(seed) = Some(next.fetch_add(1, Ordering::SeqCst)).filter(|seed| *seed < to) {
                    if let (Some(why), told) = walk(seed) {
                        broken.lock().unwrap().push((seed, format!("walk {seed}: {why}\n  {}", told.join("\n  "))));
                    }
                }
            });
        }
    });
    let mut broken = broken.into_inner().unwrap();
    broken.sort_by_key(|(_, told)| told.len());
    let which: Vec<u64> = broken.iter().map(|(seed, _)| *seed).collect();
    assert!(broken.is_empty(), "{} broke: {which:?}\n{}", which.len(), broken[0].1);
}
