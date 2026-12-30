//! Which page the game's own phone shows. The home page stays in memory while the phone is away.
//! With the phone out it points to the list of the open pages, the front one last; every page has a
//! fixed number. Where the home page lies differs each time the game starts, so a thread looks for
//! it once. All reads go through Windows, which refuses a bad address instead of crashing, and
//! nothing is written.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use viper_rt::{hooks, sys, win32};

/// The class of a page. In a page: what holds it while it is open, and its number.
const PAGE_CLASS: usize = 0x061A_1AC0;
const PAGE_HOLDER: usize = 0x70;
const PAGE_ID: usize = 0x134;
/// The open pages, in what holds them.
const PAGES: usize = 0x168;
const HOME: u32 = 0x868F_11DD;
/// The Contacts app: its first page, and All Contacts.
const CONTACTS: u32 = 0x16D1_6D18;
const ALL_CONTACTS: u32 = 0xEA47_5FCA;
/// The game's own memory, where the phone was found each time.
const FROM: usize = 0x1_0000_0000;
const TO: usize = 0x1_8000_0000;
const STEP: usize = 1 << 20;
/// How long to wait before looking again, and how often to try.
const AGAIN_MS: u64 = 5_000;
const TRIES: u32 = 12;

static FOUND: AtomicUsize = AtomicUsize::new(0);
static LOOKING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

type ReadMemory = unsafe extern "system" fn(*mut c_void, *const c_void, *mut c_void, usize, *mut usize) -> i32;
type Query = unsafe extern "system" fn(*const c_void, *mut Region, usize) -> usize;

/// `MEMORY_BASIC_INFORMATION`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Region {
    base: usize,
    whole: usize,
    whole_protect: u32,
    partition: u32,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
    pad: u32,
}

/// Fills `out` from `at`; `false` if that can't be read.
fn read_into(at: usize, out: &mut [u8]) -> bool {
    // SAFETY: only looks up a function of a library every process has.
    let Some(f) = (unsafe { win32::resolve_proc("kernel32.dll", "ReadProcessMemory") }) else { return false };
    let mut n = 0;
    // SAFETY: the documented signature; -1 is this process, and the buffer has that many bytes.
    unsafe {
        let f: ReadMemory = core::mem::transmute(f);
        f(usize::MAX as *mut c_void, at as *const c_void, out.as_mut_ptr().cast(), out.len(), &mut n) != 0 && n == out.len()
    }
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    read_into(at, &mut b).then_some(b)
}

fn word(at: usize) -> Option<usize> {
    read(at).map(usize::from_le_bytes)
}

fn number(at: usize) -> Option<u32> {
    read(at).map(u32::from_le_bytes)
}

/// Whether the phone's home page is at `at`.
fn is_home(at: usize, class: usize) -> bool {
    word(at) == Some(class) && number(at + PAGE_ID) == Some(HOME)
}

/// The number of the page in front; 0 with the phone away.
fn front(home: usize) -> Option<u32> {
    let holder = word(home + PAGE_HOLDER)?;
    if holder == 0 {
        return Some(0);
    }
    let pages = holder.checked_add(PAGES)?;
    let (room, open) = (number(pages)?, number(pages + 4)?);
    if open > room || room > 64 {
        return None;
    }
    let Some(last) = (open as usize).checked_sub(1) else { return Some(0) };
    let page = word(word(pages + 8)?.checked_add(8 * last)?)?;
    number(page.checked_add(PAGE_ID)?)
}

/// Looks through the game's memory from `from` to `to`.
fn search(from: usize, to: usize, class: usize) -> Option<usize> {
    const COMMITTED: u32 = 0x1000;
    const PRIVATE: u32 = 0x20000;
    const READ_WRITE: u32 = 0x04;
    const READ_WRITE_RUN: u32 = 0x40;
    const GUARD: u32 = 0x100;
    // SAFETY: the documented signature.
    let query: Query = unsafe { core::mem::transmute(win32::resolve_proc("kernel32.dll", "VirtualQuery")?) };
    let mut part: Vec<u8> = vec![0; STEP];
    // The copy being looked through can hold a copy of the page.
    let own = part.as_ptr() as usize..part.as_ptr() as usize + STEP;
    let mut at = from;
    while at < to {
        let mut r = Region::default();
        // SAFETY: the struct is the one Windows fills, with its size.
        if unsafe { query(at as *const c_void, &mut r, size_of::<Region>()) } == 0 || r.size == 0 {
            break;
        }
        let end = r.base.saturating_add(r.size);
        let plain = r.protect & (READ_WRITE | READ_WRITE_RUN) != 0 && r.protect & GUARD == 0;
        while r.state == COMMITTED && r.kind == PRIVATE && plain && at < end.min(to) {
            if STOP.load(Ordering::Acquire) {
                return None;
            }
            let len = (end.min(to) - at).min(STEP);
            if read_into(at, &mut part[..len]) {
                let words = part[..len].chunks_exact(8).enumerate();
                for (i, _) in words.filter(|(_, w)| **w == class.to_le_bytes()) {
                    if !own.contains(&(at + 8 * i)) && is_home(at + 8 * i, class) {
                        return Some(at + 8 * i);
                    }
                }
            }
            at += len;
        }
        at = end;
    }
    None
}

unsafe extern "system" fn look(_: *mut c_void) -> u32 {
    let since = sys::now_ms();
    let found = search(FROM, TO, hooks::game_base() + PAGE_CLASS);
    viper::log!("the phone's home page in memory: found {}, after {} ms", found.is_some(), sys::now_ms().saturating_sub(since));
    FOUND.store(found.unwrap_or(0), Ordering::Release);
    LOOKING.store(false, Ordering::Release);
    0
}

#[derive(Default)]
pub struct Stock {
    next: u64,
    tries: u32,
    seen: Option<u32>,
    logged: u32,
}

impl Stock {
    /// Whether the phone's Contacts app is in front. Call it while the phone is out.
    pub fn contacts_open(&mut self, now: u64) -> bool {
        let base = hooks::game_base();
        let home = FOUND.load(Ordering::Acquire);
        if base == 0 || LOOKING.load(Ordering::Acquire) {
            return false;
        }
        if home == 0 || !is_home(home, base + PAGE_CLASS) {
            if now >= self.next && self.tries < TRIES && !LOOKING.swap(true, Ordering::AcqRel) {
                self.next = now + AGAIN_MS;
                self.tries += 1;
                // SAFETY: `look` needs no argument, and `stop` waits for it before the mod goes.
                if !unsafe { sys::spawn_thread(look, core::ptr::null_mut()) } {
                    LOOKING.store(false, Ordering::Release);
                }
            }
            return false;
        }
        self.tries = 0;
        let page = front(home);
        if page != self.seen {
            self.seen = page;
            if self.logged < 60 {
                self.logged += 1;
                viper::log!("phone page in front: {page:x?}");
            }
        }
        matches!(page, Some(CONTACTS | ALL_CONTACTS))
    }
}

/// Ends the search and waits for it, before the mod is unloaded.
pub fn stop() {
    STOP.store(true, Ordering::Release);
    for _ in 0..100 {
        if !LOOKING.load(Ordering::Acquire) {
            // Let its last few instructions go by before the mod may be unloaded.
            sys::sleep_ms(20);
            break;
        }
        sys::sleep_ms(10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone: its pages, the list of them and what holds them, as words. `out` or away.
    struct Phone {
        pages: Vec<Vec<u64>>,
        _list: Vec<u64>,
        _holder: Vec<u64>,
    }

    impl Phone {
        fn home(&self) -> usize {
            self.pages[0].as_ptr() as usize
        }
    }

    fn phone(class: usize, ids: &[u32], room: u32, open: u32, out: bool) -> Phone {
        let mut pages: Vec<Vec<u64>> = ids
            .iter()
            .map(|&id| {
                let mut p = vec![0u64; 0x140 / 8];
                p[0] = class as u64;
                p[PAGE_ID / 8] = u64::from(id) << 32;
                p
            })
            .collect();
        let list: Vec<u64> = pages.iter().map(|p| p.as_ptr() as u64).collect();
        let mut holder = vec![0u64; 0x180 / 8];
        holder[PAGES / 8] = u64::from(room) | u64::from(open) << 32;
        holder[PAGES / 8 + 1] = list.as_ptr() as u64;
        if out {
            pages[0][PAGE_HOLDER / 8] = holder.as_ptr() as u64;
        }
        Phone { pages, _list: list, _holder: holder }
    }

    #[test]
    fn the_front_page_is_the_last_open_one() {
        const CLASS: usize = 0x7FF6_1234_0000;
        let ids = [HOME, CONTACTS, 7];
        let p = phone(CLASS, &ids, 3, 2, true);
        assert!(is_home(p.home(), CLASS) && !is_home(p.home(), CLASS + 8));
        assert_eq!(front(p.home()), Some(CONTACTS));
        assert_eq!(front(phone(CLASS, &ids, 3, 1, true).home()), Some(HOME), "closed again, but still in the list");
        assert_eq!(front(phone(CLASS, &ids, 3, 0, true).home()), Some(0));
        assert_eq!(front(phone(CLASS, &ids, 3, 2, false).home()), Some(0), "away");
        assert_eq!(front(phone(CLASS, &ids, 1, 2, true).home()), None, "more open than there is room for");
        assert!(!is_home(phone(CLASS, &[CONTACTS], 1, 1, true).home(), CLASS));
    }

    #[test]
    fn it_is_found_in_memory_and_bad_addresses_are_refused() {
        // A class of its own: the other test makes pages at the same time.
        const CLASS: usize = 0x7FF6_4321_0000;
        let p = phone(CLASS, &[HOME], 1, 1, true);
        let at = p.home();
        assert_eq!(search(at & !0xFFF, at + 0x140, CLASS), Some(at));
        assert_eq!(search(at + 8, at + 0x140, CLASS), None);
        assert_eq!((word(8), front(8)), (None, None));
    }
}
