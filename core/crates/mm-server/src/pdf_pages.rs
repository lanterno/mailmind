//! A PDF's first pages drawn for its preview (`mm_mailbox::ports::PdfPages`), each in a process of its own.
//!
//! A PDF is a stranger's program for drawing pages, and reading one can ask for more memory or time than any page is
//! worth: a few megabytes of deflate can stand for gigabytes. So the server never reads one itself. It starts itself
//! again as `mailmind-server pdf-pages` (`SUBCOMMAND`), with nothing of its environment, hands the PDF over on standard
//! input, and reads the pictures back on standard output (`encode`, `decode`). The child holds at most `MEMORY` bytes,
//! counted by `Capped`, the allocator each program that can be the child sets: past that an allocation fails and the
//! child ends. Past `TIME` it is stopped. At most `AT_ONCE` draw at a time in the whole process, a webmail install's
//! people together; at most `WAITING` more wait for a turn, each `WAIT` at most, and one past either is not drawn, so
//! slow PDFs asked for again and again hold no more than a few of the threads every route runs on. A PDF that won't
//! draw, for whatever reason, is a preview that says it can't be shown. The child starts in `/`, away from the data
//! folder, and on Linux it is confined once it has read its PDF (`confined`): no file, no network, no other program,
//! and a child that can't be confined draws nothing. On macOS nothing else of the system confines it yet (see
//! docs/security.md).
//!
//! The child is this very program (`current_exe`), never one found on a path or named by a person, so `Outside`, which
//! guards the programs a process reaches out to, isn't asked: a webmail person's App, which starts no program of the
//! world's (`PersonOutside`), still previews a PDF.
//!
//! Only a build with the `pdf` feature draws (`mailmind-server`'s, and mm-served's for the tests). The Mac and iPhone
//! app's build leaves the renderer out, whose Quick Look shows the file itself: there `renderer` draws nothing.

use std::sync::Arc;

use mm_mailbox::ports::PdfPages;

#[cfg(all(feature = "pdf", target_os = "linux"))]
mod confined;

#[cfg(feature = "pdf")]
pub use drawing::{Capped, MEMORY, TIME, UNCONFINED, child, decode, encode};

/// What the server is started with to be the child that draws a PDF.
pub const SUBCOMMAND: &str = "pdf-pages";

/// The most PDFs drawn at once, each in a child of its own.
pub const AT_ONCE: usize = 2;
/// The most previews that wait for a turn to draw while `AT_ONCE` are drawing.
pub const WAITING: usize = 2 * AT_ONCE;

/// What draws a PDF's first pages for this build: the process's children where the build carries the renderer, one
/// set of them however many Apps ask, and otherwise nothing.
pub fn renderer() -> Arc<dyn PdfPages> {
    #[cfg(feature = "pdf")]
    {
        drawing::children()
    }
    #[cfg(not(feature = "pdf"))]
    {
        Arc::new(NoPages)
    }
}

/// A build with no renderer: no PDF is drawn.
#[cfg(not(feature = "pdf"))]
#[derive(Debug)]
struct NoPages;

#[cfg(not(feature = "pdf"))]
impl PdfPages for NoPages {
    fn pages(&self, _pdf: &[u8]) -> Option<mm_content::pdf::Pages> {
        None
    }
}

#[cfg(feature = "pdf")]
mod drawing {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::io::{Read, Write};
    use std::path::PathBuf;
    use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
    use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
    use std::time::{Duration, Instant};

    use mm_content::pdf::{self, Pages};
    use mm_kernel::log;
    use mm_mailbox::bodies::PREVIEW_MAX_BYTES;
    use mm_mailbox::ports::PdfPages;

    use super::{AT_ONCE, SUBCOMMAND, WAITING};

    /// The most memory the child holds, its own program included: a page drawn is a few megabytes, and a scanned
    /// page's picture a few tens.
    pub const MEMORY: usize = 512 << 20;
    /// The longest the child is given to draw.
    pub const TIME: Duration = Duration::from_secs(20);
    /// The longest a preview waits for a turn to draw.
    const WAIT: Duration = Duration::from_secs(5);
    /// How often the child is asked whether it has ended.
    const POLL: Duration = Duration::from_millis(10);
    /// The most the child's answer is read of: `pdf::PAGES` pictures at most `pdf::WIDEST` by `pdf::TALLEST`.
    const ANSWER_MAX: u64 = 64 << 20;

    /// The bytes this process holds, counted only once `MEMORY` is in force (`LIMIT`). What was held before is let go
    /// uncounted, so this can go below nothing; that only lends the child what it held as it started.
    static HELD: AtomicIsize = AtomicIsize::new(0);
    /// The most `HELD` may come to, or 0 for no limit: the server's own state, until a child sets it.
    static LIMIT: AtomicUsize = AtomicUsize::new(0);

    /// The allocator of a program that can be the child: the system's, and once the child sets `MEMORY` in force, an
    /// allocation that would hold more fails, which ends the child. Until then it only asks whether a limit is set.
    #[derive(Debug)]
    pub struct Capped;

    /// Whether `size` more bytes may be held, counted as held if so.
    fn take(size: usize) -> bool {
        let limit = LIMIT.load(Ordering::Relaxed);
        if limit == 0 {
            return true;
        }
        let size = isize::try_from(size).unwrap_or(isize::MAX);
        let held = HELD.fetch_add(size, Ordering::Relaxed).saturating_add(size);
        if usize::try_from(held).is_ok_and(|held| held > limit) {
            HELD.fetch_sub(size, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// `size` bytes let go.
    fn give(size: usize) {
        if LIMIT.load(Ordering::Relaxed) != 0 {
            HELD.fetch_sub(isize::try_from(size).unwrap_or(isize::MAX), Ordering::Relaxed);
        }
    }

    // SAFETY: every call goes to the system's allocator with the pointer and layout it was given, unchanged, as
    // `GlobalAlloc`'s contract has them; all this adds is a count of the bytes, and a null answer (an allocation that
    // failed, which the contract allows) where the count would pass the limit.
    #[allow(unsafe_code)]
    unsafe impl GlobalAlloc for Capped {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if !take(layout.size()) {
                return std::ptr::null_mut();
            }
            let at = unsafe { System.alloc(layout) };
            if at.is_null() {
                give(layout.size());
            }
            at
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if !take(layout.size()) {
                return std::ptr::null_mut();
            }
            let at = unsafe { System.alloc_zeroed(layout) };
            if at.is_null() {
                give(layout.size());
            }
            at
        }

        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            unsafe { System.dealloc(at, layout) };
            give(layout.size());
        }

        unsafe fn realloc(&self, at: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let grows = new_size.saturating_sub(layout.size());
            if !take(grows) {
                return std::ptr::null_mut();
            }
            let moved = unsafe { System.realloc(at, layout, new_size) };
            if moved.is_null() {
                give(grows);
            } else {
                give(layout.size().saturating_sub(new_size));
            }
            moved
        }
    }

    /// The pictures as the child writes them: how many, then each one's length and bytes, every number four bytes,
    /// least significant first.
    pub fn encode(pages: &Pages) -> Vec<u8> {
        let mut out = Vec::new();
        for number in [pages.count, pages.pictures.len()] {
            out.extend_from_slice(&u32::try_from(number).unwrap_or(u32::MAX).to_le_bytes());
        }
        for picture in &pages.pictures {
            out.extend_from_slice(&u32::try_from(picture.len()).unwrap_or(u32::MAX).to_le_bytes());
            out.extend_from_slice(picture);
        }
        out
    }

    /// What `encode` wrote, read back; none for anything else, a picture more than `pdf::PAGES` or bytes left over.
    pub fn decode(bytes: &[u8]) -> Option<Pages> {
        fn number(bytes: &mut &[u8]) -> Option<usize> {
            let (head, rest) = bytes.split_first_chunk::<4>()?;
            *bytes = rest;
            usize::try_from(u32::from_le_bytes(*head)).ok()
        }
        let mut rest = bytes;
        let count = number(&mut rest)?;
        let shown = number(&mut rest)?;
        if shown == 0 || shown > pdf::PAGES || shown > count {
            return None;
        }
        let mut pictures = Vec::with_capacity(shown);
        for _ in 0..shown {
            let length = number(&mut rest)?;
            let (picture, after) = rest.split_at_checked(length)?;
            pictures.push(picture.to_vec());
            rest = after;
        }
        rest.is_empty().then_some(Pages { pictures, count })
    }

    /// The exit of a child that could not be confined (`confined`), and so drew nothing.
    pub const UNCONFINED: u8 = 3;

    /// `mailmind-server pdf-pages`: a PDF on standard input, its first pages drawn on standard output, held to
    /// `MEMORY`; exit 1 for a PDF that won't draw. It refuses to draw where the program's allocator isn't `Capped`,
    /// since then nothing holds it to the limit, and on Linux where it can't be confined (`UNCONFINED`).
    pub fn child() -> ExitCode {
        LIMIT.store(MEMORY, Ordering::Relaxed);
        let mut beyond: Vec<u8> = Vec::new();
        if beyond.try_reserve_exact(MEMORY + 1).is_ok() {
            return ExitCode::from(2);
        }
        drop(beyond);
        let mut data = Vec::new();
        let read = std::io::stdin().lock().take(PREVIEW_MAX_BYTES as u64 + 1).read_to_end(&mut data);
        if read.is_err() || data.len() > PREVIEW_MAX_BYTES {
            return ExitCode::FAILURE;
        }
        // Confined before a byte of the PDF is decoded, and with nothing left to read.
        #[cfg(target_os = "linux")]
        if super::confined::confine().is_err() {
            return ExitCode::from(UNCONFINED);
        }
        let Some(pages) = pdf::render(&data) else { return ExitCode::FAILURE };
        let mut out = std::io::stdout().lock();
        match out.write_all(&encode(&pages)).and_then(|()| out.flush()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        }
    }

    /// The process's children that draw, at most `AT_ONCE` at a time: the program this process runs.
    #[derive(Debug)]
    struct Children {
        /// The program, and what it is started with.
        program: Option<PathBuf>,
        args: Vec<&'static str>,
        /// How long a child may draw, and a preview wait for its turn.
        time: Duration,
        wait: Duration,
        /// How many draw, and how many wait.
        drawing: Mutex<(usize, usize)>,
        freed: Condvar,
    }

    /// The process's one set of children.
    pub(super) fn children() -> Arc<dyn PdfPages> {
        static CHILDREN: OnceLock<Arc<Children>> = OnceLock::new();
        CHILDREN.get_or_init(|| Arc::new(Children::new(std::env::current_exe().ok(), vec![SUBCOMMAND]))).clone()
    }

    impl Children {
        fn new(program: Option<PathBuf>, args: Vec<&'static str>) -> Children {
            Children { program, args, time: TIME, wait: WAIT, drawing: Mutex::new((0, 0)), freed: Condvar::new() }
        }

        /// One child, from its start to its answer read.
        fn draw(&self, pdf: &[u8]) -> Option<Pages> {
            let program = self.program.as_ref()?;
            let mut child = Command::new(program)
                .args(&self.args)
                .env_clear()
                .current_dir("/")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let (mut input, output) = (child.stdin.take()?, child.stdout.take()?);
            let answer = std::thread::scope(|scope| {
                // The PDF goes in and the answer comes out at once: either pipe may fill while the other waits.
                scope.spawn(move || {
                    let _ = input.write_all(pdf);
                });
                let reading = scope.spawn(move || {
                    let mut answer = Vec::new();
                    output.take(ANSWER_MAX + 1).read_to_end(&mut answer).ok().map(|_| answer)
                });
                let ended = waited(&mut child, self.time);
                // A child stopped has let go of its pipes, so the threads end too.
                let answer = reading.join().ok().flatten();
                if ended.and_then(|status| status.code()) == Some(i32::from(UNCONFINED)) {
                    log::warning("preview", "a PDF was not drawn, as its child could not be confined", &[], None);
                }
                ended.filter(ExitStatus::success).and(answer)
            })?;
            if answer.len() as u64 > ANSWER_MAX {
                return None;
            }
            decode(&answer)
        }

        /// A turn to draw, waited for while `AT_ONCE` are drawing: none where `WAITING` wait already, or where none
        /// comes within `wait`.
        fn turn(&self) -> Option<Turn<'_>> {
            let mut counts = self.drawing.lock().unwrap_or_else(PoisonError::into_inner);
            if counts.0 >= AT_ONCE {
                if counts.1 >= WAITING {
                    return None;
                }
                counts.1 += 1;
                let busy = |counts: &mut (usize, usize)| counts.0 >= AT_ONCE;
                let (waited, _) =
                    self.freed.wait_timeout_while(counts, self.wait, busy).unwrap_or_else(PoisonError::into_inner);
                counts = waited;
                counts.1 -= 1;
                if counts.0 >= AT_ONCE {
                    log::warning("preview", "no turn to draw a PDF came in time", &[], Some("Busy"));
                    return None;
                }
            }
            counts.0 += 1;
            Some(Turn(self))
        }
    }

    /// A turn to draw, given back as it drops.
    struct Turn<'a>(&'a Children);

    impl Drop for Turn<'_> {
        fn drop(&mut self) {
            let mut counts = self.0.drawing.lock().unwrap_or_else(PoisonError::into_inner);
            counts.0 = counts.0.saturating_sub(1);
            self.0.freed.notify_one();
        }
    }

    /// How the child ended, where it did within `time`; past it, it is stopped.
    fn waited(child: &mut Child, time: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + time;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL),
                Ok(None) => {
                    log::warning("preview", "a PDF took too long to draw, and was stopped", &[], Some("Timeout"));
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    }

    impl PdfPages for Children {
        fn pages(&self, pdf: &[u8]) -> Option<Pages> {
            if !pdf::is_pdf(pdf) || pdf.len() > PREVIEW_MAX_BYTES {
                return None;
            }
            let _turn = self.turn()?;
            self.draw(pdf)
        }
    }

    #[cfg(test)]
    mod tests {
        #![allow(clippy::unwrap_used)]

        use super::*;

        /// A PDF to hand a child: what draws it here is never asked to read it.
        const PDF: &[u8] = b"%PDF-1.4\n";

        #[test]
        fn a_preview_waits_for_a_turn_no_longer_than_its_wait_and_none_past_the_waiting_ones() {
            let children = Children { wait: Duration::from_millis(200), ..Children::new(None, Vec::new()) };
            let held: Vec<Turn<'_>> = (0..AT_ONCE).map(|_| children.turn().unwrap()).collect();
            let started = Instant::now();
            assert!(children.turn().is_none(), "no turn while both are drawing");
            let waited = started.elapsed();
            assert!(waited >= children.wait && waited < children.wait * 10, "{waited:?}");
            // With `WAITING` waiting already, one more is turned away at once.
            *children.drawing.lock().unwrap() = (AT_ONCE, WAITING);
            let started = Instant::now();
            assert!(children.turn().is_none());
            assert!(started.elapsed() < children.wait);
            children.drawing.lock().unwrap().1 = 0;
            // One given back is the next waiting one's.
            std::thread::scope(|scope| {
                let waiting = scope.spawn(|| children.turn().is_some());
                std::thread::sleep(Duration::from_millis(20));
                drop(held);
                assert!(waiting.join().unwrap());
            });
            assert_eq!(*children.drawing.lock().unwrap(), (0, 0));
        }

        #[test]
        fn a_child_that_draws_too_long_is_stopped_at_its_time() {
            // A child that never answers.
            let mut children = Children::new(Some(PathBuf::from("/bin/sleep")), vec!["30"]);
            children.time = Duration::from_millis(300);
            let started = Instant::now();
            assert!(children.pages(PDF).is_none());
            let took = started.elapsed();
            assert!(took >= children.time && took < Duration::from_secs(5), "stopped at its time: {took:?}");
        }
    }
}
