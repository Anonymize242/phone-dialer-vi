//! Phone Dialer: a dial pad on the game's own phone. Call 911 and an operator asks whether
//! you need police, fire or an ambulance; call a mechanic to fix your car.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code))]

extern crate alloc;

mod boats;
mod button;
mod cars;
mod glass;
mod stock;
mod ui;
mod units;

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

use ui::{Ask, SERVICES};
use viper::button_prompt::{ButtonPrompt, InputDevice};
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::phone::{PhoneApp, PhoneAppInfo, PhoneSession, PhoneSource};
use viper::{pad, surface, Flow, Game, Key, Mod, PadButton, Result};
use viper_rt::sys;

#[cfg(not(test))]
viper::register!(register);

const PROMPT: &str = "dial_pad";
/// How often the phone's page is looked at, and the controller's button in Contacts.
const PAGE_EVERY: u32 = 5;
const BUTTON_EVERY_MS: u64 = 30;
const ROW_CARS: usize = SERVICES.len();
const ROW_HOME: usize = ROW_CARS + 1;
const PAGE_CARS: u32 = 1;
const PAGE_BOATS: u32 = 2;

struct Dialer {
    /// The next time the dial pad comes up it wasn't asked for: the game's own phone stays.
    /// VIper starts with a mod's screen on; this mod only shows its when Y is pressed.
    stock_first: Rc<Cell<bool>>,
}

impl PhoneApp for Dialer {
    fn info(&self) -> PhoneAppInfo {
        PhoneAppInfo::new("phone_dialer", "Dial Pad")
    }

    fn source(&self) -> PhoneSource {
        PhoneSource::ExternalProducer { producer_id: String::from("phone_dialer") }
    }

    fn on_open(&mut self, g: &Game<'_>, phone: &mut PhoneSession) -> Result<()> {
        if self.stock_first.replace(false) {
            phone.set_active(false);
            return Ok(());
        }
        // B goes back a screen; on the dial pad itself, to the game's own phone.
        phone.set_capture_back(true);
        g.withdraw_prompt(PROMPT);
        glass::show();
        Ok(())
    }

    fn on_message(&mut self, _: &Game<'_>, phone: &mut PhoneSession, msg: &str) -> Result<()> {
        if msg == "leave" {
            phone.set_active(false);
        }
        Ok(())
    }

    fn on_close(&mut self, _: &Game<'_>) -> Result<()> {
        glass::hide();
        // Put away with the dial pad still up: the next time starts with the game's own phone.
        if !surface::is_phone_rendering(sys::now_ms()) {
            self.stock_first.set(true);
        }
        Ok(())
    }
}

/// What a row of the player's vehicles stands for.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Boat(viper::Model),
    /// The page with all boats.
    Boats,
    Car(cars::Car),
    Nothing,
}

struct DialerMenu {
    units: units::Shared,
    /// What the page with the cars shows.
    cars: Vec<Pick>,
    boats: Vec<viper::Model>,
}

impl DialerMenu {
    /// The page's rows, and what each stands for.
    fn car_rows(&self, g: &Game<'_>) -> (Vec<Row>, Vec<Pick>) {
        let (mut rows, mut picks) = (Vec::new(), Vec::new());
        for boat in boats::mine(g) {
            let (text, far) = boats::row(g, boat);
            rows.push(Row::action(units::car_name(g, boat.hash())).detail(far).description(text));
            picks.push(Pick::Boat(boat));
        }
        rows.push(Row::submenu("Boats & Jet Skis").description("Every boat and jet ski in the game. The one you pick stays on this list."));
        picks.push(Pick::Boats);
        let owned = cars::owned();
        if owned.is_empty() {
            let text = if cars::looking() { "Looking for your cars..." } else { "No cars of yours found" };
            rows.push(Row::action(text).description("The game itself says which are yours. An impounded one may be missing."));
            picks.push(Pick::Nothing);
        }
        let at = g.player().and_then(|p| p.position()).ok();
        for c in owned {
            let car = cars::loaded(g, &c);
            let place = car.as_ref().and_then(|v| v.position().ok()).unwrap_or(c.at);
            let away = at.map_or(0.0, |a| a.distance(place));
            let far = if away < 1_000.0 { alloc::format!("{away:.0} m") } else { alloc::format!("{:.1} km", away / 1_000.0) };
            let text = if car.is_some() { "Someone drives it over to you." } else { "Far away, so one of the same model is put near you." };
            rows.push(Row::action(units::car_name(g, c.model)).detail(far).description(text));
            picks.push(if boats::is_boat(c.model) { Pick::Boat(viper::Model::from_hash(c.model)) } else { Pick::Car(c) });
        }
        (rows, picks)
    }
}

impl MenuHandler for DialerMenu {
    fn open(&mut self, _: &Game<'_>) -> Result<Page> {
        let mut rows: Vec<Row> = SERVICES
            .iter()
            .map(|s| Row::action(alloc::format!("Call {}", s.name())).description("The same as calling them on the phone."))
            .collect();
        cars::refresh();
        rows.push(Row::submenu("Call Your Vehicles").description("All the vehicles you own. Pick one to have it brought to you."));
        rows.push(Row::action("Send Them Home").description("Calls off everyone you called."));
        Ok(Page::new(0, "Phone Dialer", rows))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        let Event::Selected { page, row } = event else { return Ok(()) };
        if page == PAGE_BOATS {
            let Some(&boat) = self.boats.get(row) else { return Ok(()) };
            menu.close();
            boats::remember(g, boat);
            return call_boat(g, boat);
        }
        if page == PAGE_CARS {
            match self.cars.get(row) {
                Some(Pick::Boat(b)) => {
                    menu.close();
                    return call_boat(g, *b);
                }
                Some(Pick::Boats) => {
                    let all = boats::all(g);
                    self.boats = all.iter().map(|b| b.0).collect();
                    let rows = all.into_iter().map(|b| Row::action(b.1).description("Put on the water near you, and kept on your list."));
                    menu.push(Page::new(PAGE_BOATS, "Boats & Jet Skis", rows.collect()));
                }
                Some(Pick::Car(car)) => {
                    menu.close();
                    return if units::bring(&self.units, g, car)? { Ok(()) } else { units::put_copy(&self.units, g, car.model) };
                }
                _ => {}
            }
            return Ok(());
        }
        if row == ROW_CARS {
            let (rows, picks) = self.car_rows(g);
            self.cars = picks;
            menu.push(Page::new(PAGE_CARS, "Your Vehicles", rows));
            return Ok(());
        }
        menu.close();
        if row == ROW_HOME {
            units::send_home(&self.units, g);
            return Ok(());
        }
        SERVICES.get(row).map_or(Ok(()), |s| units::call(&self.units, g, *s))
    }

    fn tick(&mut self, g: &Game<'_>, menu: &mut Menu) {
        // The search may end while the page is up.
        let Some(page) = menu.page_mut().filter(|p| p.id == PAGE_CARS && self.cars.contains(&Pick::Nothing)) else { return };
        if !cars::looking() {
            let (rows, picks) = self.car_rows(g);
            if picks != self.cars || page.rows.iter().any(|r| r.label.starts_with("Looking")) {
                self.cars = picks;
                page.set_rows(rows);
            }
        }
    }
}

/// Brings a boat of the player's over the water, or puts one of its model there.
fn call_boat(g: &Game<'_>, boat: viper::Model) -> Result<()> {
    if g.player()?.vehicle()?.is_some_and(|v| v.model() == Ok(boat)) {
        return g.notify("You're already in it.");
    }
    if boats::bring(g, boat)? { Ok(()) } else { boats::put(g, boat) }
}

/// Puts the dial pad on the phone, as VIper's own button does.
fn open_pad() {
    if !glass::is_shown() {
        viper::log!("dial pad opened from Contacts");
        viper::__private::queue_action(b"phone_toggle");
    }
}

fn register(m: &mut Mod) {
    m.author("Anonymize242").description("Dial 911 on your phone for police, fire or an ambulance");
    let units = units::Shared::default();
    m.phone_app(Dialer { stock_first: Rc::new(Cell::new(true)) });
    m.mod_menu(DialerMenu { units: units.clone(), cars: Vec::new(), boats: Vec::new() });
    // VIper itself switches the phone's screen on Y; this only says so.
    m.button_prompt(ButtonPrompt::new(PROMPT, PadButton::Y, Key::Tab), |_| Ok(()));

    // In the phone's Contacts app, like the second tab of a real phone.
    let in_contacts = Rc::new(Cell::new(false));
    let here = in_contacts.clone();
    m.action("contacts_dial_pad", Key::E, move |_| {
        if here.get() {
            open_pad();
        }
        Ok(())
    });

    let at_start = units.clone();
    m.on_start(move |g| {
        // A loaded game has nobody from before.
        units::clear(&at_start, g);
        cars::refresh();
        g.every(500, |_| match glass::start() {
            Ok(false) => Ok(Flow::Continue),
            Ok(true) => {
                viper::log!("the dial pad is ready");
                Ok(Flow::Stop)
            }
            Err(e) => {
                viper::log!("no dial pad on the phone: {e}");
                Ok(Flow::Stop)
            }
        });
        let units = at_start.clone();
        g.every(150, move |g| {
            let r = match glass::take_ask() {
                Some(Ask::Call(s)) => units::call(&units, g, s),
                Some(Ask::SendHome) => {
                    units::send_home(&units, g);
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = r {
                viper::log!("the call failed: {e}");
            }
            Ok(Flow::Continue)
        });
        let units = at_start.clone();
        g.every(3_000, move |g| {
            units::learn_cruiser(&units, g);
            if let Some(m) = g.player().ok().and_then(|p| p.vehicle().ok().flatten()?.model().ok()) {
                boats::remember(g, m);
            }
            Ok(Flow::Continue)
        });
        let mut stock = stock::Stock::default();
        let mut button = button::Button::default();
        let (mut turn, mut held) = (0, false);
        let (mut seen, mut told) = ((0, 0), 0);
        let in_contacts = in_contacts.clone();
        g.every(BUTTON_EVERY_MS, move |g| {
            let now = sys::now_ms();
            // Windows does not see every controller's buttons that the game does.
            let (windows, game) = (pad::read_game_pad(now).buttons, pad::read_game_devices().map_or(0, |p| p.buttons));
            let rb = (windows | game) & pad::BTN_RB != 0;
            if in_contacts.get() && (windows, game) != seen && told < 60 {
                told += 1;
                viper::log!("buttons in Contacts: {windows:#06x} from Windows, {game:#06x} from the game");
            }
            seen = (windows, game);
            let let_go = core::mem::replace(&mut held, rb) && !rb;
            turn = (turn + 1) % PAGE_EVERY;
            if turn == 0 {
                let out = !glass::is_shown() && surface::is_phone_rendering_recent(now, 400) && surface::producer_alive();
                let contacts = out && stock.contacts_open(now);
                in_contacts.set(contacts);
                if contacts {
                    g.withdraw_prompt(PROMPT);
                    button.show(g, g.input_device() == InputDevice::Controller);
                } else {
                    button.hide(g);
                    if out {
                        let _ = g.offer_prompt(PROMPT, "Dial pad");
                    }
                }
            }
            // When it is let go: the dial pad itself uses the button too.
            if let_go && in_contacts.get() {
                in_contacts.set(false);
                button.hide(g);
                open_pad();
            }
            Ok(Flow::Continue)
        });
        Ok(())
    });
    m.on_unload(move |g| {
        units::clear(&units, g);
        cars::stop();
        glass::stop();
        stock::stop();
        Ok(())
    });
}
