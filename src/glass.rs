//! Paints the dial pad on the phone. VIper shows whatever a "surface producer" paints into a piece
//! of shared memory on the phone's screen; usually that is a web browser. Here it is a small thread
//! of this mod. It never touches the game: it reads button presses, paints, and leaves what the
//! player asked for in [`take_ask`].

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use alloc::vec::Vec;
use viper_rt::surface::proto::{kind, state, Layout, Region, MAX_MESSAGE};
use viper_rt::surface::{DEFAULT_SHM_FILE, SHM_MAX_H, SHM_MAX_W};
use viper_rt::{surface, sys, win32};

use crate::ui::{Ask, Service, Sound, Ui, H, SERVICES, W};

static BASE: AtomicUsize = AtomicUsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
/// The dial pad is on the phone's screen.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// 0 nothing, 1..=4 a service, 5 send everyone home.
static ASKED: AtomicU32 = AtomicU32::new(0);
const HOME: u32 = 5;

const FRAME_MS: u32 = 16;
const IDLE_MS: u32 = 80;

pub fn is_shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// What the player asked for since the last time, once.
pub fn take_ask() -> Option<Ask> {
    match ASKED.swap(0, Ordering::AcqRel) {
        0 => None,
        HOME => Some(Ask::SendHome),
        n => SERVICES.get(n as usize - 1).map(|s| Ask::Call(*s)),
    }
}

pub fn show() {
    SHOWN.store(true, Ordering::Release);
    surface::send_message(b"show");
}

pub fn hide() {
    SHOWN.store(false, Ordering::Release);
    surface::send_message(b"hide");
}

/// Shows what the other end of the call says, with its recording.
pub fn say(text: &str, voice: &str) {
    let mut m = Vec::from(b"say ".as_slice());
    m.extend_from_slice(voice.as_bytes());
    m.push(b'|');
    m.extend_from_slice(text.as_bytes());
    surface::send_message(&m);
}

/// Starts painting once VIper has made the shared memory. `Ok(false)`: not made yet.
pub fn start() -> Result<bool, &'static str> {
    if RUNNING.load(Ordering::Acquire) {
        return Ok(true);
    }
    if !surface::stats().shm_ready {
        return Ok(false);
    }
    // SAFETY: a plain Windows process; the mapping is kept until the thread ends.
    unsafe {
        let base = map().ok_or("the phone's screen memory can't be opened")?;
        let size = Layout::new(SHM_MAX_W, SHM_MAX_H).size;
        let Ok(mut r) = Region::open(base, size) else {
            unmap(base);
            return Err("the phone's screen memory has another layout");
        };
        // A picture left from the last time the game ran must not show up.
        let _ = r.acquire();
        while r.pop_input().is_some() {}
        r.producer_alive(state::RUNNING, win32::current_process_id(), sys::now_ms());
        BASE.store(base as usize, Ordering::Release);
        STOP.store(false, Ordering::Release);
        RUNNING.store(true, Ordering::Release);
        if !sys::spawn_thread(run, core::ptr::null_mut()) {
            RUNNING.store(false, Ordering::Release);
            unmap(base);
            return Err("the painting thread didn't start");
        }
    }
    Ok(true)
}

/// Ends the thread and waits for it.
pub fn stop() {
    STOP.store(true, Ordering::Release);
    for _ in 0..100 {
        if !RUNNING.load(Ordering::Acquire) {
            // Let its last few instructions go by before the mod may be unloaded.
            sys::sleep_ms(20);
            break;
        }
        sys::sleep_ms(10);
    }
}

unsafe extern "system" fn run(_: *mut c_void) -> u32 {
    let base = BASE.load(Ordering::Acquire) as *mut u8;
    if let Ok(mut r) = Region::open(base, Layout::new(SHM_MAX_W, SHM_MAX_H).size) {
        paint_loop(&mut r);
        sound::stop();
        // Nobody paints any more: the game's own phone stays.
        r.header().publish_seq.store(0, Ordering::Release);
        r.producer_alive(state::EXITED, 0, 0);
    }
    unmap(base);
    RUNNING.store(false, Ordering::Release);
    0
}

fn paint_loop(r: &mut Region) {
    let mut ui = Ui::new();
    let mut showing = false;
    let mut msg = alloc::boxed::Box::new([0u8; MAX_MESSAGE]);
    while !STOP.load(Ordering::Acquire) {
        let now = sys::now_ms();
        r.producer_alive(state::RUNNING, win32::current_process_id(), now);
        while let Some(n) = r.recv_into(true, &mut msg) {
            match &msg[..n] {
                b"show" => {
                    showing = true;
                    ui.dirty = true;
                }
                b"hide" => {
                    showing = false;
                    ui.reset();
                    sound::stop();
                }
                m => {
                    let text = m.strip_prefix(b"say ").and_then(|m| core::str::from_utf8(m).ok());
                    if let Some((voice, text)) = text.and_then(|t| t.split_once('|')) {
                        ui.say(text);
                        sound::play(voice);
                    }
                }
            }
        }
        while let Some(e) = r.pop_input() {
            if showing && e.kind == kind::NAV {
                ui.press(e.a, now);
                pass_on(&mut ui, r);
            }
        }
        if showing {
            ui.tick(now);
            pass_on(&mut ui, r);
            if ui.dirty {
                ui.dirty = false;
                let stride = r.stride();
                ui.draw(r.back_buffer(), stride, now);
                r.publish(W as u32, H as u32, [0, 0, W as u32, H as u32]);
            }
        }
        sys::sleep_ms(if showing { FRAME_MS } else { IDLE_MS });
    }
}

fn pass_on(ui: &mut Ui, r: &Region) {
    match ui.ask.take() {
        Some(Ask::Leave) => {
            r.send(true, b"leave");
        }
        Some(Ask::SendHome) => ASKED.store(HOME, Ordering::Release),
        Some(Ask::Call(s)) => ASKED.store(1 + SERVICES.iter().position(|x| *x == s).unwrap_or(0) as u32, Ordering::Release),
        None => {}
    }
    match ui.sound.take() {
        Some(Sound::Key(k)) => sound::key(k),
        Some(Sound::Ring) => sound::play("ring"),
        Some(Sound::Operator) => sound::play("operator"),
        Some(Sound::NotInService) => sound::play("service"),
        Some(Sound::HangUp) => sound::play("hang"),
        Some(Sound::Quiet) => sound::stop(),
        None => {}
    }
}

/// The recording for a call that `s` answers.
pub fn voice(s: Service) -> &'static str {
    s.key()
}

// ---- the shared memory --------------------------------------------------------------------------

unsafe fn proc(name: &str) -> Option<*const c_void> {
    win32::resolve_proc("kernel32.dll", name)
}

/// Another view of the file VIper mapped.
unsafe fn map() -> Option<*mut u8> {
    type Create = unsafe extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, *mut c_void) -> *mut c_void;
    type Mapping = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, u32, *const u16) -> *mut c_void;
    type View = unsafe extern "system" fn(*mut c_void, u32, u32, u32, usize) -> *mut c_void;
    type Close = unsafe extern "system" fn(*mut c_void) -> i32;
    let create: Create = core::mem::transmute(proc("CreateFileW")?);
    let mapping: Mapping = core::mem::transmute(proc("CreateFileMappingW")?);
    let view: View = core::mem::transmute(proc("MapViewOfFile")?);
    let close: Close = core::mem::transmute(proc("CloseHandle")?);
    let mut path = sys::exe_dir();
    path.extend(DEFAULT_SHM_FILE.encode_utf16());
    path.push(0);
    // Read and write, shared with everyone, only if it is there.
    let file = create(path.as_ptr(), 0xC000_0000, 7, core::ptr::null(), 3, 0x80, core::ptr::null_mut());
    if file.is_null() || file as isize == -1 {
        return None;
    }
    let size = Layout::new(SHM_MAX_W, SHM_MAX_H).size;
    let m = mapping(file, core::ptr::null(), 4, 0, size as u32, core::ptr::null());
    let at = if m.is_null() { core::ptr::null_mut() } else { view(m, 0xF001F, 0, 0, size) };
    // The view keeps the mapping alive.
    if !m.is_null() {
        close(m);
    }
    close(file);
    (!at.is_null()).then_some(at.cast())
}

unsafe fn unmap(base: *mut u8) {
    if let Some(p) = proc("UnmapViewOfFile") {
        let f: unsafe extern "system" fn(*const c_void) -> i32 = core::mem::transmute(p);
        f(base.cast());
    }
}

/// The voice of the people on the phone, the keys and the ringing (`voice/` or `sound/`, 6 letters each), played by Windows from the mod's own memory.
mod sound {
    use super::*;

    macro_rules! wavs {
        ($($n:literal),*) => { &[$(($n, include_bytes!(concat!($n, ".wav")))),*] };
    }

    static WAVS: &[(&str, &[u8])] = wavs![
        "voice/operator", "voice/police", "voice/ambulance", "voice/fire", "voice/mechanic", "voice/already", "voice/service",
        "voice/home", "voice/sorry", "sound/ring", "sound/hang", "sound/k0", "sound/k1", "sound/k2", "sound/k3", "sound/k4",
        "sound/k5", "sound/k6", "sound/k7", "sound/k8", "sound/k9", "sound/ks", "sound/kp"
    ];

    type PlaySound = unsafe extern "system" fn(*const u8, usize, u32) -> i32;
    const ASYNC_NODEFAULT_MEMORY: u32 = 1 | 2 | 4;

    fn player() -> Option<PlaySound> {
        static AT: AtomicUsize = AtomicUsize::new(0);
        let mut at = AT.load(Ordering::Relaxed);
        if at == 0 {
            // SAFETY: Windows' own functions, with their documented signatures.
            unsafe {
                let load: unsafe extern "system" fn(*const u8) -> usize = core::mem::transmute(proc("LoadLibraryA")?);
                let get: unsafe extern "system" fn(usize, *const u8) -> usize = core::mem::transmute(proc("GetProcAddress")?);
                let dll = load(b"winmm.dll\0".as_ptr());
                at = if dll == 0 { 0 } else { get(dll, b"PlaySoundW\0".as_ptr()) };
            }
            AT.store(if at == 0 { 1 } else { at }, Ordering::Relaxed);
        }
        // SAFETY: the address of PlaySoundW.
        (at > 1).then(|| unsafe { core::mem::transmute(at) })
    }

    pub fn play(name: &str) {
        if let (Some(f), Some((_, wav))) = (player(), WAVS.iter().find(|w| w.0[6..] == *name)) {
            // SAFETY: the recording is static, so it outlives the playing.
            unsafe { f(wav.as_ptr(), 0, ASYNC_NODEFAULT_MEMORY) };
        } else {
            // Nothing recorded for it: at least the ringing ends.
            stop();
        }
    }

    pub fn key(k: u8) {
        let name = [b'k', match k { b'*' => b's', b'#' => b'p', d => d }];
        play(core::str::from_utf8(&name).unwrap_or(""));
    }

    /// Also before the mod may be unloaded: nothing may still read its memory.
    pub fn stop() {
        if let Some(f) = player() {
            // SAFETY: a null sound stops the playing one.
            unsafe { f(core::ptr::null(), 0, 0) };
        }
    }

    #[cfg(test)]
    #[test]
    fn every_recording_is_there() {
        for n in ["operator", "service", "ring", "hang", "home", "already", "sorry"].into_iter().chain(SERVICES.map(voice)) {
            let w = WAVS.iter().find(|w| w.0[6..] == *n).expect(n).1;
            assert_eq!((&w[..4], w.len()), (b"RIFF".as_slice(), 44 + u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize));
        }
    }
}

/// Plays both sides without the game: opens the memory, dials 911 through the button queue, and
/// looks at what was painted and asked for. 0 when all is right, else the number of the step.
#[cfg(feature = "selftest")]
#[no_mangle]
pub extern "C" fn dialer_selftest() -> u32 {
    use viper_rt::surface::proto::{nav, InputEvent};
    let wait = |f: &mut dyn FnMut() -> bool| {
        (0..400).any(|_| {
            sys::sleep_ms(10);
            f()
        })
    };
    if !surface::start(DEFAULT_SHM_FILE, W as u32, H as u32) {
        return 1;
    }
    if !surface::stats().hooks_installed {
        return 2;
    }
    if start() != Ok(true) {
        return 3;
    }
    let Some(base) = (unsafe { map() }) else { return 4 };
    let Ok(mut r) = (unsafe { Region::open(base, Layout::new(SHM_MAX_W, SHM_MAX_H).size) }) else { return 5 };
    if !wait(&mut || surface::producer_alive()) {
        return 6;
    }
    // Nothing may be painted before the dial pad is opened.
    sys::sleep_ms(200);
    if r.acquire().is_some() {
        return 7;
    }
    show();
    let mut frame = None;
    if !wait(&mut || {
        frame = r.acquire();
        frame.is_some()
    }) {
        return 8;
    }
    let f = frame.unwrap();
    let px = r.frame_pixels(&f);
    // The background, and the middle of the green call button's edge.
    if (f.width, f.height) != (W as u32, H as u32) || px[..4] != [0x14, 0x0D, 0x0B, 255] || px[842 * f.stride + 210 * 4 + 1] < 0x90 {
        return 9;
    }
    let press = |codes: &[i32]| {
        codes.iter().all(|c| surface::push_input(InputEvent { kind: kind::NAV, a: *c, ..Default::default() }))
    };
    // From the 5: 9, 1, 1, call; the operator answers; the second line is the fire department.
    let (u, d, l, r2, s) = (nav::UP, nav::DOWN, nav::LEFT, nav::RIGHT, nav::SELECT);
    if !press(&[d, r2, s, u, u, l, l, s, s, u, r2, s]) {
        return 10;
    }
    sys::sleep_ms(crate::ui::RING_MS as u32 + 300);
    if take_ask().is_some() || !press(&[d, s]) {
        return 11;
    }
    let mut got = None;
    if !wait(&mut || {
        got = take_ask();
        got.is_some()
    }) || got != Some(Ask::Call(Service::Fire))
    {
        return 12;
    }
    say("Okay, the fire department is on its way.", "fire");
    if !press(&[nav::BACK, nav::BACK]) {
        return 13;
    }
    let mut buf = alloc::boxed::Box::new([0u8; MAX_MESSAGE]);
    if !wait(&mut || surface::recv_message(&mut buf).is_some_and(|n| &buf[..n] == b"leave")) {
        return 14;
    }
    hide();
    stop();
    if RUNNING.load(Ordering::Acquire) || surface::producer_alive() {
        return 15;
    }
    unsafe { unmap(base) };
    surface::shutdown();
    0
}
