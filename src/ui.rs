//! What the phone shows: a dial pad, contacts, the 911 operator and a call. Plain logic and
//! painting, with no game in it, so it can be tested on its own.

/// The phone's screen, in pixels.
pub const W: usize = 512;
pub const H: usize = 1024;

pub const UP: i32 = 0;
pub const DOWN: i32 = 1;
pub const LEFT: i32 = 2;
pub const RIGHT: i32 = 3;
pub const SELECT: i32 = 4;
pub const BACK: i32 = 5;
pub const TAB_NEXT: i32 = 7;
pub const TAB_PREV: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Police,
    Ambulance,
    Fire,
    Mechanic,
}

pub const SERVICES: [Service; 4] = [Service::Police, Service::Ambulance, Service::Fire, Service::Mechanic];

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Police => "Police",
            Service::Ambulance => "Ambulance",
            Service::Fire => "Fire Department",
            Service::Mechanic => "Mechanic",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Service::Police => "police",
            Service::Ambulance => "ambulance",
            Service::Fire => "fire",
            Service::Mechanic => "mechanic",
        }
    }

    fn color(self) -> u32 {
        match self {
            Service::Police => 0x2F6BFF,
            Service::Ambulance => 0x1FAF7A,
            Service::Fire => 0xE5482F,
            Service::Mechanic => 0xE09A1F,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Key(u8),
    Ring,
    Operator,
    NotInService,
    HangUp,
    /// Cuts off whatever is playing.
    Quiet,
}

/// What the player asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Back to the game's own phone.
    Leave,
    Call(Service),
    SendHome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Keypad,
    Contacts,
    /// Ringing; what answers comes after [`RING_MS`].
    Ringing(Answer),
    Operator,
    /// Someone picked up; `line` says what they say.
    Talking(Answer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Operator,
    Service(Service),
    Home,
    Nobody,
}

pub const RING_MS: u64 = 1_700;
const MAX_DIGITS: usize = 11;
const LINE: usize = 160;
const KEYS: [u8; 12] = *b"123456789*0#";
/// Under the keys: contacts, call, delete.
const CELL_CONTACTS: usize = 12;
const CELL_CALL: usize = 13;
const CELL_DELETE: usize = 14;
const MECHANIC: &[u8] = b"5550110";
const CONTACTS: usize = 6;
const OPERATOR: [Service; 3] = [Service::Police, Service::Fire, Service::Ambulance];
const QUESTION: &str = "911 emergency.";

pub struct Ui {
    pub screen: Screen,
    sel: usize,
    digits: [u8; MAX_DIGITS],
    len: usize,
    since: u64,
    line: [u8; LINE],
    line_len: usize,
    second: u64,
    pub dirty: bool,
    pub ask: Option<Ask>,
    pub sound: Option<Sound>,
}

impl Ui {
    pub const fn new() -> Ui {
        Ui {
            screen: Screen::Keypad,
            sel: 4,
            digits: [0; MAX_DIGITS],
            len: 0,
            since: 0,
            line: [0; LINE],
            line_len: 0,
            second: 0,
            dirty: true,
            ask: None,
            sound: None,
        }
    }

    /// Back to an empty dial pad.
    pub fn reset(&mut self) {
        self.len = 0;
        self.go(Screen::Keypad, 4, 0);
    }

    fn go(&mut self, screen: Screen, sel: usize, now: u64) {
        self.screen = screen;
        self.sel = sel;
        self.since = now;
        self.second = 0;
        self.line_len = 0;
        self.dirty = true;
    }

    /// What the other end says.
    pub fn say(&mut self, text: &str) {
        let n = text.len().min(LINE);
        self.line[..n].copy_from_slice(&text.as_bytes()[..n]);
        self.line_len = n;
        self.dirty = true;
    }

    fn line(&self) -> &str {
        core::str::from_utf8(&self.line[..self.line_len]).unwrap_or("")
    }

    /// Time passes: the call is answered, the clock runs.
    pub fn tick(&mut self, now: u64) {
        let past = now.saturating_sub(self.since);
        match self.screen {
            Screen::Ringing(to) if past >= RING_MS => match to {
                Answer::Operator => {
                    self.go(Screen::Operator, 0, now);
                    self.sound = Some(Sound::Operator);
                }
                Answer::Service(s) => {
                    self.go(Screen::Talking(to), 0, now);
                    self.ask = Some(Ask::Call(s));
                }
                Answer::Home => {
                    self.go(Screen::Talking(to), 0, now);
                    self.ask = Some(Ask::SendHome);
                }
                Answer::Nobody => {
                    self.go(Screen::Talking(to), 0, now);
                    self.say("The number you have dialed is not in service.");
                    self.sound = Some(Sound::NotInService);
                }
            },
            Screen::Talking(_) | Screen::Operator if past / 1000 != self.second => {
                self.second = past / 1000;
                self.dirty = true;
            }
            _ => {}
        }
    }

    pub fn press(&mut self, nav: i32, now: u64) {
        self.dirty = true;
        match self.screen {
            Screen::Keypad => self.keypad(nav, now),
            Screen::Contacts => match nav {
                UP => self.sel = (self.sel + CONTACTS - 1) % CONTACTS,
                DOWN => self.sel = (self.sel + 1) % CONTACTS,
                BACK | TAB_NEXT | TAB_PREV => self.go(Screen::Keypad, 4, now),
                SELECT => {
                    let to = match self.sel {
                        0 => Answer::Operator,
                        5 => Answer::Home,
                        n => Answer::Service(SERVICES[n - 1]),
                    };
                    self.dial(to, now);
                }
                _ => {}
            },
            Screen::Operator => match nav {
                UP => self.sel = (self.sel + 3) % 4,
                DOWN => self.sel = (self.sel + 1) % 4,
                SELECT if self.sel < 3 => {
                    let s = OPERATOR[self.sel];
                    self.go(Screen::Talking(Answer::Service(s)), 0, now);
                    self.sound = Some(Sound::Quiet);
                    self.ask = Some(Ask::Call(s));
                }
                SELECT | BACK => self.hang_up(now),
                _ => {}
            },
            Screen::Ringing(_) | Screen::Talking(_) => {
                if matches!(nav, SELECT | BACK) {
                    self.hang_up(now);
                }
            }
        }
    }

    fn hang_up(&mut self, now: u64) {
        self.len = 0;
        self.go(Screen::Keypad, 4, now);
        self.sound = Some(Sound::HangUp);
    }

    fn dial(&mut self, to: Answer, now: u64) {
        self.go(Screen::Ringing(to), 0, now);
        self.sound = Some(Sound::Ring);
    }

    fn keypad(&mut self, nav: i32, now: u64) {
        let (row, col) = (self.sel / 3, self.sel % 3);
        match nav {
            UP => self.sel = (row + 4) % 5 * 3 + col,
            DOWN => self.sel = (row + 1) % 5 * 3 + col,
            LEFT => self.sel = row * 3 + (col + 2) % 3,
            RIGHT => self.sel = row * 3 + (col + 1) % 3,
            BACK => self.ask = Some(Ask::Leave),
            TAB_NEXT | TAB_PREV => self.go(Screen::Contacts, 0, now),
            SELECT => match self.sel {
                CELL_CONTACTS => self.go(Screen::Contacts, 0, now),
                CELL_DELETE => self.len = self.len.saturating_sub(1),
                CELL_CALL => {
                    let to = match &self.digits[..self.len] {
                        b"" => return,
                        b"911" => Answer::Operator,
                        MECHANIC => Answer::Service(Service::Mechanic),
                        _ => Answer::Nobody,
                    };
                    self.dial(to, now);
                }
                n => {
                    if self.len < MAX_DIGITS {
                        self.digits[self.len] = KEYS[n];
                        self.len += 1;
                    }
                    self.sound = Some(Sound::Key(KEYS[n]));
                }
            },
            _ => {}
        }
    }

    // ---- painting ----------------------------------------------------------------------------

    /// Paints the whole screen into `px` (B, G, R, A), `stride` bytes a row.
    pub fn draw(&self, px: &mut [u8], stride: usize, now: u64) {
        let mut c = Canvas { px, stride };
        c.clear(0x0B0D14);
        match self.screen {
            Screen::Keypad => self.draw_keypad(&mut c),
            Screen::Contacts => {
                c.center(256, 84, SMALL, 0x8D95A8, "Contacts");
                let rows: [(&str, &str, u32); CONTACTS] = [
                    ("Emergency", "911", 0xD8324A),
                    ("Police", "Direct line", Service::Police.color()),
                    ("Ambulance", "Direct line", Service::Ambulance.color()),
                    ("Fire Department", "Direct line", Service::Fire.color()),
                    ("Mechanic", "555-0110", Service::Mechanic.color()),
                    ("Send Them Home", "Calls off your units", 0x59627A),
                ];
                for (i, (name, sub, color)) in rows.into_iter().enumerate() {
                    self.row(&mut c, 140 + i as i32 * 130, i, name, sub, color);
                }
                c.center(256, 936, SMALL, 0x8D95A8, "B  Dial pad");
            }
            Screen::Operator => {
                self.caller(&mut c, "911 Operator", 0xD8324A, "911", 150, now);
                c.wrap(256, 362, MID, 0xFFFFFF, QUESTION);
                for (i, s) in OPERATOR.into_iter().enumerate() {
                    self.row(&mut c, 480 + i as i32 * 118, i, s.name(), "", s.color());
                }
                self.end_button(&mut c, 890, self.sel == 3);
            }
            Screen::Ringing(to) | Screen::Talking(to) => {
                let (name, color, icon) = match to {
                    Answer::Operator => ("Emergency", 0xD8324A, "911"),
                    Answer::Service(s) => (s.name(), s.color(), &s.name()[..1]),
                    Answer::Home => ("Dispatch", 0x59627A, "D"),
                    Answer::Nobody => ("Unknown", 0x59627A, "?"),
                };
                self.caller(&mut c, name, color, icon, 280, now);
                if matches!(self.screen, Screen::Talking(_)) {
                    c.wrap(256, 520, MID, 0xFFFFFF, self.line());
                }
                self.end_button(&mut c, 820, true);
            }
        }
    }

    fn draw_keypad(&self, c: &mut Canvas) {
        c.center(256, 84, SMALL, 0x8D95A8, "Phone");
        // 555-0110 once there are more than three digits.
        let mut t = [0u8; MAX_DIGITS + 1];
        let mut n = 0;
        for (i, d) in self.digits[..self.len].iter().enumerate() {
            if i == 3 && self.len <= 7 {
                t[n] = b'-';
                n += 1;
            }
            t[n] = *d;
            n += 1;
        }
        let shown = core::str::from_utf8(&t[..n]).unwrap_or("");
        c.center(256, 200, BIG, 0xFFFFFF, shown);
        if self.len == 0 {
            c.center(256, 200, SMALL, 0x59627A, "Enter a number");
        }
        for cell in 0..15 {
            let (x, y) = (110 + (cell % 3) as i32 * 146, 330 + (cell / 3) as i32 * 128);
            let on = cell == self.sel;
            let color = match cell {
                CELL_CALL => 0x22A85A,
                _ if on => 0x3E4761,
                _ => 0x1B2030,
            };
            if on {
                c.disc(x, y, 60, 0xFFFFFF);
                c.disc(x, y, 55, 0x0B0D14);
            }
            c.disc(x, y, 52, color);
            match cell {
                CELL_CONTACTS => {
                    // A person.
                    c.disc(x, y - 11, 12, 0xFFFFFF);
                    c.round(x - 21, y + 6, 42, 20, 10, 0xFFFFFF);
                }
                CELL_CALL => c.center(x, y, MID, 0xFFFFFF, "Call"),
                CELL_DELETE => c.center(x, y, SMALL, 0xFFFFFF, "Delete"),
                k => c.center(x, y, BIG, 0xFFFFFF, core::str::from_utf8(&KEYS[k..k + 1]).unwrap_or("")),
            }
        }
        c.center(256, 936, SMALL, 0x8D95A8, "RB  Contacts      B  Back");
    }

    /// A line to pick, with a coloured dot.
    fn row(&self, c: &mut Canvas, y: i32, i: usize, name: &str, sub: &str, color: u32) {
        let on = i == self.sel;
        if on {
            c.round(24, y - 4, 464, 112, 28, 0xFFFFFF);
            c.round(29, y + 1, 454, 102, 24, 0x2A3146);
        } else {
            c.round(29, y + 1, 454, 102, 24, 0x161A27);
        }
        c.disc(84, y + 52, 32, color);
        c.center(84, y + 52, MID, 0xFFFFFF, &name[..1]);
        if sub.is_empty() {
            c.text(134, y + 52, MID, 0xFFFFFF, name);
        } else {
            c.text(134, y + 36, MID, 0xFFFFFF, name);
            c.text(134, y + 74, SMALL, 0x8D95A8, sub);
        }
    }

    fn caller(&self, c: &mut Canvas, name: &str, color: u32, icon: &str, y: i32, now: u64) {
        c.disc(256, y, 72, color);
        c.center(256, y, if icon.len() > 1 { MID } else { BIG }, 0xFFFFFF, icon);
        c.center(256, y + 104, MID, 0xFFFFFF, name);
        if matches!(self.screen, Screen::Ringing(_)) {
            c.center(256, y + 146, SMALL, 0x8D95A8, "Calling...");
        } else {
            let s = now.saturating_sub(self.since) / 1000;
            let d = |v: u64| b'0' + (v % 10) as u8;
            let t = [d(s / 600), d(s / 60), b':', d(s % 60 / 10), d(s % 60)];
            c.center(256, y + 146, SMALL, 0x8D95A8, core::str::from_utf8(&t).unwrap_or(""));
        }
    }

    fn end_button(&self, c: &mut Canvas, y: i32, on: bool) {
        if on {
            c.round(140, y - 44, 232, 88, 44, 0xFFFFFF);
            c.round(145, y - 39, 222, 78, 39, 0x0B0D14);
        }
        c.round(148, y - 36, 216, 72, 36, 0xD8324A);
        c.center(256, y, MID, 0xFFFFFF, "Hang Up");
    }
}

// ---- drawing ----------------------------------------------------------------------------------

/// Barlow Semi Condensed Bold (SIL Open Font License), drawn at three sizes: 95 glyphs each of
/// `offset u32, w, h, x, y, advance`, padded to 12 bytes, then their coverage.
static FONT: &[u8] = include_bytes!("font.bin");
const GLYPHS: usize = 95;
/// (which size, cap top below the line's top, cap height)
type Size = (usize, i32, i32);
const SMALL: Size = (0, 8, 20);
const MID: Size = (1, 12, 28);
const BIG: Size = (2, 18, 46);

struct Glyph {
    data: &'static [u8],
    w: i32,
    x: i32,
    y: i32,
    advance: i32,
}

fn glyph(size: Size, ch: u8) -> Glyph {
    let ch = if (32..127).contains(&ch) { ch } else { b'?' };
    let e = &FONT[(size.0 * GLYPHS + (ch - 32) as usize) * 12..][..12];
    let at = u32::from_le_bytes([e[0], e[1], e[2], e[3]]) as usize;
    let (w, h) = (e[4] as usize, e[5] as usize);
    Glyph {
        data: &FONT[3 * GLYPHS * 12 + at..][..w * h],
        w: w as i32,
        x: e[6] as i8 as i32,
        y: e[7] as i8 as i32,
        advance: e[8] as i32,
    }
}

fn width(size: Size, s: &str) -> i32 {
    s.bytes().map(|b| glyph(size, b).advance).sum()
}

struct Canvas<'a> {
    px: &'a mut [u8],
    stride: usize,
}

impl Canvas<'_> {
    fn clear(&mut self, color: u32) {
        let p = pixel(color);
        for row in self.px.chunks_mut(self.stride).take(H) {
            for d in row[..W * 4].chunks_exact_mut(4) {
                d.copy_from_slice(&p);
            }
        }
    }

    /// Mixes `color` in, `a` of 255.
    fn dot(&mut self, x: i32, y: i32, color: u32, a: i32) {
        if a <= 0 || x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
            return;
        }
        let at = y as usize * self.stride + x as usize * 4;
        let p = pixel(color);
        for (d, s) in self.px[at..at + 3].iter_mut().zip(p) {
            *d = (*d as i32 + (s as i32 - *d as i32) * a.min(255) / 255) as u8;
        }
    }

    fn disc(&mut self, cx: i32, cy: i32, r: i32, color: u32) {
        self.round(cx - r, cy - r, 2 * r, 2 * r, r, color);
    }

    /// A filled rectangle with round corners and smooth edges.
    fn round(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, color: u32) {
        for py in 0..h {
            // Twice the distance (in half pixels) into the corner's circle.
            let dy = corner(py, h, r);
            for px in 0..w {
                let dx = corner(px, w, r);
                let a = if dx == 0 || dy == 0 {
                    255
                } else {
                    let (d2, r2) = (dx * dx + dy * dy, 4 * r * r);
                    // How far inside the circle, in pixels: (r2 - d2) / (4 r), as 255ths.
                    (r2 - d2) * 255 / (4 * r) + 127
                };
                self.dot(x + px, y + py, color, a.min(255));
            }
        }
    }

    /// Text starting at `x`, its capitals centred on `y`.
    fn text(&mut self, mut x: i32, y: i32, size: Size, color: u32, s: &str) {
        let top = y - size.1 - size.2 / 2;
        for b in s.bytes() {
            let g = glyph(size, b);
            for (i, a) in g.data.iter().enumerate() {
                let (gx, gy) = (i as i32 % g.w, i as i32 / g.w);
                self.dot(x + g.x + gx, top + g.y + gy, color, *a as i32);
            }
            x += g.advance;
        }
    }

    fn center(&mut self, x: i32, y: i32, size: Size, color: u32, s: &str) {
        self.text(x - width(size, s) / 2, y, size, color, s);
    }

    /// Centred text over as many lines as it needs.
    fn wrap(&mut self, x: i32, mut y: i32, size: Size, color: u32, s: &str) {
        let mut rest = s.trim();
        while !rest.is_empty() {
            let mut end = 0;
            for (i, _) in rest.match_indices(' ').chain([(rest.len(), "")]) {
                if width(size, &rest[..i]) > 440 && end > 0 {
                    break;
                }
                end = i;
            }
            self.center(x, y, size, color, &rest[..end]);
            y += size.2 + 20;
            rest = rest[end..].trim_start();
        }
    }
}

fn corner(p: i32, len: i32, r: i32) -> i32 {
    let c = 2 * p + 1;
    if c < 2 * r {
        2 * r - c
    } else if c > 2 * (len - r) {
        c - 2 * (len - r)
    } else {
        0
    }
}

fn pixel(color: u32) -> [u8; 4] {
    [color as u8, (color >> 8) as u8, (color >> 16) as u8, 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dial(ui: &mut Ui, number: &str) {
        for d in number.bytes() {
            ui.sel = KEYS.iter().position(|k| *k == d).unwrap();
            ui.press(SELECT, 0);
            assert_eq!(ui.sound.take(), Some(Sound::Key(d)));
        }
        ui.sel = CELL_CALL;
        ui.press(SELECT, 0);
    }

    #[test]
    fn the_operator_answers_911_and_sends_what_is_picked() {
        let mut ui = Ui::new();
        dial(&mut ui, "911");
        assert_eq!((ui.screen, ui.sound.take()), (Screen::Ringing(Answer::Operator), Some(Sound::Ring)));
        ui.tick(RING_MS - 1);
        assert_eq!(ui.sound, None);
        ui.tick(RING_MS);
        assert_eq!((ui.screen, ui.sound.take()), (Screen::Operator, Some(Sound::Operator)));
        assert_eq!(ui.ask, None);
        ui.press(DOWN, 3000);
        ui.press(SELECT, 3000);
        assert_eq!(ui.ask.take(), Some(Ask::Call(Service::Fire)));
        ui.say("They're coming.");
        assert_eq!(ui.line(), "They're coming.");
        ui.press(BACK, 5000);
        assert_eq!((ui.screen, ui.len, ui.ask), (Screen::Keypad, 0, None));
    }

    #[test]
    fn hanging_up_while_it_rings_calls_nobody() {
        let mut ui = Ui::new();
        dial(&mut ui, "5550110");
        ui.press(SELECT, 500);
        ui.tick(9000);
        assert_eq!((ui.screen, ui.ask), (Screen::Keypad, None));
    }

    #[test]
    fn numbers_reach_the_right_people() {
        for (n, to) in [
            ("911", Answer::Operator),
            ("5550110", Answer::Service(Service::Mechanic)),
            ("5551234", Answer::Nobody),
            ("9111", Answer::Nobody),
        ] {
            let mut ui = Ui::new();
            dial(&mut ui, n);
            assert_eq!(ui.screen, Screen::Ringing(to), "{n}");
        }
        let mut ui = Ui::new();
        dial(&mut ui, "");
        assert_eq!(ui.screen, Screen::Keypad);
    }

    #[test]
    fn contacts_call_directly() {
        for (i, want) in [
            (1, Ask::Call(Service::Police)),
            (2, Ask::Call(Service::Ambulance)),
            (3, Ask::Call(Service::Fire)),
            (4, Ask::Call(Service::Mechanic)),
            (5, Ask::SendHome),
        ] {
            let mut ui = Ui::new();
            ui.press(TAB_NEXT, 0);
            for _ in 0..i {
                ui.press(DOWN, 0);
            }
            ui.press(SELECT, 0);
            ui.tick(RING_MS);
            assert_eq!(ui.ask, Some(want));
        }
    }

    #[test]
    fn the_pad_wraps_and_back_leaves() {
        let mut ui = Ui::new();
        for nav in [UP, DOWN, LEFT, RIGHT] {
            for _ in 0..20 {
                ui.press(nav, 0);
                assert!(ui.sel < 15);
            }
        }
        dial(&mut ui, "12345678901");
        ui.press(BACK, 0);
        ui.sel = 0;
        for _ in 0..20 {
            ui.press(SELECT, 0);
        }
        assert_eq!(ui.len, MAX_DIGITS);
        ui.sel = CELL_DELETE;
        ui.press(SELECT, 0);
        assert_eq!(ui.len, MAX_DIGITS - 1);
        ui.press(BACK, 0);
        assert_eq!(ui.ask, Some(Ask::Leave));
    }

    /// Paints every screen, and writes them out to look at when SHOTS names a folder.
    #[test]
    fn every_screen_paints() {
        let mut shots = std::vec::Vec::new();
        let mut shot = |name: &str, ui: &Ui, now| {
            let mut px = std::vec![0u8; 1024 * 4 * 1024];
            ui.draw(&mut px, 1024 * 4, now);
            shots.push((std::string::String::from(name), px));
        };
        let mut ui = Ui::new();
        shot("keypad", &ui, 0);
        dial(&mut ui, "5550110");
        shot("ringing", &ui, 0);
        let mut ui = Ui::new();
        ui.press(TAB_NEXT, 0);
        shot("contacts", &ui, 0);
        ui.press(SELECT, 0);
        ui.tick(RING_MS);
        shot("operator", &ui, 6000);
        ui.press(SELECT, 7000);
        ui.say("Your location has been identified and a SWAT team has been dispatched to your location.");
        shot("talking", &ui, 72_000);
        if let Ok(dir) = std::env::var("SHOTS") {
            for (n, px) in &shots {
                std::fs::write(std::format!("{dir}/{n}.bgra"), px).unwrap();
            }
        }
    }
}
