//! The middle panel (the settings menu) drawn off the present.
//!
//! Drawing the menu is its largest cost: the new look paints the whole output (GDI and a pixel
//! loop over every pixel, 8 M at 4K), the classic look rasters its panel, and either may be
//! squeezed. Drawn in the present, each change of the menu made that present 30 ms longer
//! (two test runs: a 55-77 ms present at every step of a held key, every 90 ms, while the
//! weather list was scrolled). Here a thread of its own draws the newest content asked for; the
//! present takes the finished picture, and until then shows the one before (or, just opened,
//! none yet). Without the thread the present draws it itself, as before.

use std::panic::AssertUnwindSafe;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

use super::{Content, Picture};

/// What a picture is drawn for: the content's number, the output's size and the squeeze (in
/// 4096ths, as `squeeze_of` gives it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Key {
    pub(super) number: u64,
    pub(super) output: (u32, u32),
    pub(super) squeeze: (u32, u32),
}

struct Job {
    key: Key,
    content: Content,
}

/// The newest content asked for, the thread that draws it, and what it drew last.
pub(super) struct Ahead {
    job: Mutex<Option<Job>>,
    wake: Condvar,
    /// The key asked for last: not asked again.
    asked: Mutex<Option<Key>>,
    /// The picture drawn last and its key; `None` in it: the content did not fit.
    done: Mutex<Option<(Key, Option<Picture>)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Ahead {
    pub(super) const fn new() -> Self {
        Self { job: Mutex::new(None), wake: Condvar::new(), asked: Mutex::new(None), done: Mutex::new(None) }
    }

    /// The picture drawn for `key`, once: `Some(None)` if it did not fit, `None` if it is not
    /// drawn yet. A picture drawn for an older content is let go.
    pub(super) fn take(&self, key: Key) -> Option<Option<Picture>> {
        let mut done = lock(&self.done);
        match done.as_ref() {
            Some((k, _)) if *k == key => done.take().map(|(_, picture)| picture),
            Some((k, _)) if k.number < key.number => {
                *done = None;
                None
            }
            _ => None,
        }
    }

    /// Asks the thread for `content` drawn for `key`, in place of what waits, unless `key` was
    /// asked for last.
    pub(super) fn ask(&self, key: Key, content: &Content) {
        {
            let mut asked = lock(&self.asked);
            if *asked == Some(key) {
                return;
            }
            *asked = Some(key);
        }
        *lock(&self.job) = Some(Job { key, content: content.clone() });
        self.wake.notify_one();
    }

    /// The place was hidden: nothing asked or drawn is kept.
    pub(super) fn forget(&self) {
        *lock(&self.asked) = None;
        *lock(&self.job) = None;
        *lock(&self.done) = None;
    }

    /// The thread's loop: draws the newest job with `draw`, for ever. A drawing that panics
    /// gives no picture and the thread goes on.
    pub(super) fn serve(&self, draw: impl Fn(&Content, Key) -> Option<Picture>) {
        loop {
            let job = {
                let mut job = lock(&self.job);
                loop {
                    if let Some(j) = job.take() {
                        break j;
                    }
                    job = self.wake.wait(job).unwrap_or_else(|e| e.into_inner());
                }
            };
            let picture = std::panic::catch_unwind(AssertUnwindSafe(|| draw(&job.content, job.key))).ok().flatten();
            *lock(&self.done) = Some((job.key, picture));
        }
    }
}

static MIDDLE: Ahead = Ahead::new();
static THREAD: OnceLock<bool> = OnceLock::new();

/// The middle place's drawing thread, started at the first call; `None` if it could not be.
pub(super) fn middle() -> Option<&'static Ahead> {
    let started = *THREAD.get_or_init(|| {
        std::thread::Builder::new().name("larp-menu-paint".into()).spawn(|| MIDDLE.serve(super::draw_middle)).is_ok()
    });
    started.then_some(&MIDDLE)
}

/// The middle place was hidden.
pub(super) fn hidden() {
    if THREAD.get().copied() == Some(true) {
        MIDDLE.forget();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::super::{Band, Panel, Row};

    fn content() -> Content {
        Content::Panel(Panel { columns: 10, rows: vec![Row { band: Band::Plain, spans: vec![] }] })
    }

    fn key(number: u64) -> Key {
        Key { number, output: (3840, 2160), squeeze: (4096, 4096) }
    }

    /// A thread serving `ahead` that draws a picture `number` wide (and panics at number 13),
    /// counting its drawings.
    fn serving() -> (Arc<Ahead>, Arc<AtomicUsize>) {
        let ahead = Arc::new(Ahead::new());
        let drawn = Arc::new(AtomicUsize::new(0));
        let (a, d) = (ahead.clone(), drawn.clone());
        std::thread::spawn(move || {
            a.serve(|_, key| {
                d.fetch_add(1, Ordering::SeqCst);
                assert_ne!(key.number, 13, "a drawing that fails");
                Some(Picture { width: key.number as u32, height: 1, pixels: vec![[0; 3]; key.number as usize], rgba: None })
            })
        });
        (ahead, drawn)
    }

    /// What `take` gives for `key` once the thread has drawn it (at most 10 s).
    fn wait(ahead: &Ahead, key: Key) -> Option<Picture> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(picture) = ahead.take(key) {
                return picture;
            }
            assert!(Instant::now() < until, "{key:?} not drawn in 10 s");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn the_present_takes_what_the_thread_drew_and_does_not_wait_for_it() {
        let (ahead, drawn) = serving();
        // Nothing asked: nothing to take, and taking does not draw.
        assert!(ahead.take(key(5)).is_none());
        assert_eq!(drawn.load(Ordering::SeqCst), 0);
        ahead.ask(key(5), &content());
        assert_eq!(wait(&ahead, key(5)).map(|p| p.width), Some(5));
        // Taken once.
        assert!(ahead.take(key(5)).is_none());
        // The same key asked again (each present until the picture is taken) is not drawn again.
        ahead.ask(key(5), &content());
        assert!(lock(&ahead.job).is_none(), "the same key asked twice waits once");
        assert_eq!(drawn.load(Ordering::SeqCst), 1);
        // Another output is another picture.
        let wide = Key { output: (5120, 2160), ..key(5) };
        ahead.ask(wide, &content());
        assert_eq!(wait(&ahead, wide).map(|p| p.width), Some(5));
    }

    #[test]
    fn a_newer_content_takes_the_place_of_the_one_waiting() {
        let (ahead, _) = serving();
        ahead.ask(key(20), &content());
        ahead.ask(key(21), &content());
        ahead.ask(key(22), &content());
        assert_eq!(wait(&ahead, key(22)).map(|p| p.width), Some(22));
        // What was drawn for the older contents is never shown.
        for older in [20, 21] {
            assert!(ahead.take(key(older)).is_none());
        }
        // A picture of an older content is let go when a newer one is looked for.
        *lock(&ahead.done) = Some((key(30), None));
        assert!(ahead.take(key(31)).is_none());
        assert!(lock(&ahead.done).is_none());
    }

    #[test]
    fn a_drawing_that_fails_gives_no_picture_and_the_thread_goes_on() {
        let (ahead, _) = serving();
        ahead.ask(key(13), &content());
        assert!(wait(&ahead, key(13)).is_none(), "no picture");
        ahead.ask(key(14), &content());
        assert_eq!(wait(&ahead, key(14)).map(|p| p.width), Some(14));
    }

    #[test]
    fn hiding_forgets_what_was_asked_and_drawn() {
        let (ahead, drawn) = serving();
        ahead.ask(key(40), &content());
        let until = Instant::now() + Duration::from_secs(10);
        while lock(&ahead.done).is_none() {
            assert!(Instant::now() < until, "not drawn in 10 s");
            std::thread::sleep(Duration::from_millis(1));
        }
        ahead.forget();
        assert!(ahead.take(key(40)).is_none(), "nothing drawn is kept");
        // Shown again: the same key is asked anew.
        ahead.ask(key(40), &content());
        assert_eq!(wait(&ahead, key(40)).map(|p| p.width), Some(40));
        assert_eq!(drawn.load(Ordering::SeqCst), 2);
    }
}
