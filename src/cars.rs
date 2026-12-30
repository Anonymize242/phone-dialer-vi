//! The cars the player owns. The game keeps a record of each, with its model and where it was left,
//! also while the car itself isn't loaded because the player is far away. Where a record lies
//! differs each time the game starts, so a thread looks for them. All reads go through Windows, which
//! refuses a bad address instead of crashing. Nothing
//! is ever written.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use viper::{Game, Vec3, Vehicle};
use viper_rt::layout::game::archetype;
use viper_rt::{engine, sys, win32};

/// The game's memory where records can be.
const FROM: usize = 0x1_8000_0000;
const TO: usize = 0x1_C000_0000;
const STEP: usize = 1 << 20;
/// Other memory can look like a record too, close to a hundred times. Which are real is only known
/// once their models are looked up, so all have to be kept until then.
const MOST: usize = 2048;
/// A record from where its position starts: the position, the car's own number in two halves with
/// something between them, a small count, the model, and the position once more.
const SIZE: usize = 0x70;
const NUMBER: usize = 0x40;
const COUNT: usize = 0x50;
const MODEL: usize = 0x58;
const AGAIN: usize = 0x60;
/// How near to its record's place a loaded car has to be.
const SAME_PLACE: f32 = 12.0;

static FOUND: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static LOOKING: AtomicBool = AtomicBool::new(false);
static LOOKED: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Car {
    pub number: u64,
    pub model: u64,
    pub at: Vec3,
}

/// Reads a record. Checks its shape only, not whether the game knows the model.
fn parse(b: &[u8]) -> Option<Car> {
    if b.len() < SIZE {
        return None;
    }
    let u = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let place = |o: usize| Vec3::new(f32::from_bits(u(o)), f32::from_bits(u(o + 4)), f32::from_bits(u(o + 8)));
    let sane = |v: f32| v.is_finite() && v.abs() < 20_000.0 && (v == 0.0 || v.abs() > 1e-3);
    let (low, high) = (u(NUMBER), u(NUMBER + 12));
    let (at, again) = (place(0), place(AGAIN));
    let whole = [low, u(NUMBER + 8), high, u(MODEL), u(MODEL + 4)].iter().all(|&v| v >= 0x1_0000);
    let fits = whole
        // 0 at first, and a small number once the car was used.
        && u(NUMBER + 4) < 0x1_0000
        && u(COUNT) == 0
        && (1..=8).contains(&u(COUNT + 4))
        && [at, again].iter().all(|p| sane(p.x) && sane(p.y) && sane(p.z))
        && at.x != 0.0;
    fits.then(|| Car {
        number: u64::from(high) << 32 | u64::from(low),
        model: u64::from(u(MODEL + 4)) << 32 | u64::from(u(MODEL)),
        at,
    })
}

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

fn record(at: usize) -> Option<Car> {
    let mut b = [0; SIZE];
    read_into(at, &mut b).then(|| parse(&b)).flatten()
}

/// Goes through the game's memory for records.
fn search() -> Vec<usize> {
    const COMMITTED: u32 = 0x1000;
    const PRIVATE: u32 = 0x20000;
    const WRITABLE: u32 = 0x04 | 0x40;
    const GUARD: u32 = 0x100;
    let mut found = Vec::new();
    // SAFETY: only looks up a function of a library every process has.
    let Some(proc) = (unsafe { win32::resolve_proc("kernel32.dll", "VirtualQuery") }) else { return found };
    // SAFETY: the documented signature.
    let query: Query = unsafe { core::mem::transmute(proc) };
    let mut part: Vec<u8> = vec![0; STEP];
    // The copy being looked through is not the game's.
    let own = part.as_ptr() as usize..part.as_ptr() as usize + STEP;
    let mut at = FROM;
    while at < TO {
        let mut r = Region::default();
        // SAFETY: the struct is the one Windows fills, with its size.
        if unsafe { query(at as *const c_void, &mut r, size_of::<Region>()) } == 0 || r.size == 0 {
            break;
        }
        let end = r.base.saturating_add(r.size).min(TO);
        let plain = r.protect & WRITABLE != 0 && r.protect & GUARD == 0;
        while r.state == COMMITTED && r.kind == PRIVATE && plain && at + SIZE <= end {
            if STOP.load(Ordering::Acquire) {
                return found;
            }
            let len = (end - at).min(STEP);
            if read_into(at, &mut part[..len]) {
                for o in (0..=len - SIZE).step_by(8) {
                    // The quick check first: a small count after a zero.
                    let count = u32::from_le_bytes([part[o + COUNT + 4], part[o + COUNT + 5], part[o + COUNT + 6], part[o + COUNT + 7]]);
                    if (1..=8).contains(&count) && !own.contains(&(at + o)) && parse(&part[o..o + SIZE]).is_some() {
                        found.push(at + o);
                    }
                }
            }
            if len < STEP {
                break;
            }
            // The next part begins early enough for a record that lies across the two.
            at += len - SIZE;
        }
        at = end;
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn keep(to: &[AtomicUsize], from: &[usize]) {
    if from.len() > to.len() {
        viper::log!("cars: only {} of {} records kept", to.len(), from.len());
    }
    for (i, f) in to.iter().enumerate() {
        f.store(from.get(i).copied().unwrap_or(0), Ordering::Release);
    }
}

unsafe extern "system" fn look(_: *mut c_void) -> u32 {
    let found = search();
    keep(&FOUND, &found);
    viper::log!("cars: {} records", found.len());
    LOOKED.store(true, Ordering::Release);
    LOOKING.store(false, Ordering::Release);
    0
}

/// Starts looking for the records.
pub fn refresh() {
    if !STOP.load(Ordering::Acquire) && !LOOKING.swap(true, Ordering::AcqRel) {
        // SAFETY: `look` needs no argument, and `stop` waits for it before the mod goes.
        if !unsafe { sys::spawn_thread(look, core::ptr::null_mut()) } {
            LOOKING.store(false, Ordering::Release);
        }
    }
}

/// Whether a search is still going on. The one at the start can be too early to find any.
pub fn looking() -> bool {
    LOOKING.load(Ordering::Acquire) || !LOOKED.load(Ordering::Acquire)
}

/// The cars the player owns, as their records say right now.
pub fn owned() -> Vec<Car> {
    let mut cars: Vec<Car> = Vec::new();
    for at in FOUND.iter().map(|f| f.load(Ordering::Acquire)).filter(|&a| a != 0) {
        let Some(car) = record(at) else { continue };
        let known = engine::lookup_model(car.model).is_some_and(|m| m.kind == archetype::TYPE_VEHICLE);
        if known && !cars.iter().any(|c| c.number == car.number) {
            cars.push(car);
        }
    }
    cars
}

/// The car itself, if it is loaded: of its model, and standing where the record says or the one the
/// player drove last. Never one of the traffic.
pub fn loaded<'g>(g: &'g Game<'_>, car: &Car) -> Option<Vehicle<'g>> {
    let last = g.vehicle_from_handle(viper::commands::player_vehicle(g)).map(|v| v.address());
    let mut best: Option<(f32, Vehicle<'g>)> = None;
    for v in g.vehicles() {
        if !v.model().is_ok_and(|m| m.hash() == car.model) || v.is_ambient().unwrap_or(true) {
            continue;
        }
        let Ok(d) = v.position().map(|p| p.distance(car.at)) else { continue };
        if (d < SAME_PLACE || Some(v.address()) == last) && best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, v));
        }
    }
    best.map(|b| b.1)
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

    /// A record as the game had it.
    fn real() -> [u8; SIZE] {
        let words: [u32; SIZE / 4] = [
            0xc512_3260, 0xc5ac_fc0b, 0x4012_196e, 0xff54_ffb7, 0, 0, 0, 0, 1, 1, 0x100, 0, 0, 0, 0, 0x4048_4f22, 0x072b_3ff4, 0,
            0x33a3_6a69, 0x437c_95cc, 0, 2, 0xb8a9_cfad, 0x65a4_6d35, 0xc512_325a, 0xc5ac_fc0a, 0x4000_0000, 0xc512_325a,
        ];
        let mut b = [0; SIZE];
        for (i, w) in words.iter().enumerate() {
            b[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_real_record() {
        let car = parse(&real()).unwrap();
        assert_eq!((car.number, car.model), (0x437c_95cc_072b_3ff4, 0x65a4_6d35_b8a9_cfad));
        assert!(car.at.distance(Vec3::new(-2339.1, -5535.5, 2.3)) < 0.1);
        // The same car later, with a number that was 0 before.
        let mut used = real();
        used[NUMBER + 4] = 0x78;
        assert_eq!(parse(&used), Some(car));
    }

    /// The game had 84 of these, and the only real one came after more than 32 others.
    #[test]
    fn a_record_after_many_others_is_kept() {
        let found: Vec<usize> = (1..=84).collect();
        keep(&FOUND, &found);
        assert!(found.iter().all(|&f| FOUND.iter().any(|k| k.load(Ordering::Acquire) == f)));
        keep(&FOUND, &[]);
        assert!(FOUND.iter().all(|k| k.load(Ordering::Acquire) == 0));
    }

    #[test]
    fn other_memory_is_no_record() {
        assert_eq!(parse(&[0; SIZE]), None);
        assert_eq!(parse(&[0xFF; SIZE]), None);
        assert_eq!(parse(&real()[8..]), None);
        for (at, v) in [(COUNT + 4, 0), (COUNT + 4, 9), (NUMBER + 6, 1), (MODEL + 3, 0xFF), (3, 0x7F)] {
            let mut b = real();
            b[at] = v;
            assert_eq!(parse(&b).is_some(), at == MODEL + 3, "{at:#x}");
        }
    }
}
