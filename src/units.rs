//! The units that come: spawned on a road some way off, driven to the caller, doing their job, and
//! gone again. How police look for trouble is adapted from VIper's "Call 911" example.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::appearance::{ModelOutfit, Outfit};
use viper::{
    Blip, BlipType, DrivingStyle, Error, Flow, Gait, Game, Model, Ped, RelationshipGroup, Result, ScriptHandle, Seat,
    TaskKind, Vec3, Weapon,
};
use viper_rt::command::Args;
use viper_rt::{engine, math};

use crate::cars::{self, Car};
use crate::glass;
use crate::ui::Service;

const TICK_MS: u64 = 500;
/// How far off they start.
const NEAR: f32 = 70.0;
const FAR: f32 = 170.0;
/// Close enough to get out.
const ARRIVED: f32 = 22.0;
const SPEED: f32 = 24.0;
/// Emergency driving: around traffic instead of waiting behind it, and through red lights.
const URGENT: DrivingStyle = DrivingStyle(0x0010_403F);
/// Not there by then: they are put on a road nearer by, and again after as long, nearer still.
const STUCK_MS: u64 = 25_000;
const NEARER: [(f32, f32); 3] = [(35.0, 80.0), (25.0, 45.0), (15.0, 35.0)];
const GIVE_UP_MS: u64 = 120_000;
const WORK_MAX_MS: u64 = 60_000;
/// How long they look around, or wait, when there is nothing (left) to do.
const LOOK_MS: u64 = 12_000;
const SPAWN_MS: u64 = 30_000;
/// They are removed once they are this far away, or after this long.
const GONE: f32 = 110.0;
const GONE_MS: u64 = 60_000;
const LOST: f32 = 450.0;
/// They wait this long to be dressed before they drive off, and get this long in all.
const DRESS_HOLD_MS: u64 = 10_000;
const DRESS_MS: u64 = 40_000;

const AMBULANCES: &[u64] = &[0x3B06_70BE_A710_2573, 0x4987_C27A_FC04_1E6D];
const FIRE_TRUCKS: &[u64] = &[0x9F17_4535_F077_6A5B];
const TOW_TRUCKS: &[u64] = &[0x3F0D_910B_190D_B6FC];
/// A plain saloon, for police when the game has no car named so.
const SALOON: u64 = 0x7237_3068_D9E0_599E;
const POLICE: &[u64] = &[0x38F7_2C47_5916_5F35, 0x1790_F600_F07B_321B, 0xA818_DEF9_0575_E389];
const MEDICS: &[u64] = &[0x9039_78ED_51A7_B94A, 0x6134_9993_0030_2880];
const MECHANICS: &[u64] = &[0x203B_84A1_6BA6_BC77];
const VALET: u64 = 0x7220_3D01_DECD_2655;
/// Close enough to hand a car over, and how long its driver is seen walking off.
const HANDED_OVER: f32 = 12.0;
const WALK_OFF_MS: u64 = 25_000;
/// Where one like the player's own is put when the game has unloaded that.
const COPY_NEAR: f32 = 9.0;
const COPY_FAR: f32 = 60.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Coming,
    Working,
    Leaving,
}

struct Unit {
    service: Service,
    /// `None` until it has been spawned.
    car: Option<ScriptHandle>,
    crew: Vec<ScriptHandle>,
    blip: Option<Blip>,
    phase: Phase,
    since: u64,
    goal: Vec3,
    /// Who has nothing to draw yet, and the clothes asked for.
    bare: Vec<(ScriptHandle, Model, Option<ModelOutfit>)>,
    /// On their way (they wait until they can be seen).
    off: bool,
    /// Steps in a row the car has stood still.
    still: u32,
    /// How often they were put nearer.
    moved: usize,
    /// The car to fix.
    target: Option<ScriptHandle>,
    /// Since when they stand next to what they came for.
    at_it: Option<u64>,
    /// When there was last something to do.
    busy: u64,
    done: u32,
    id: u32,
    /// The player's own car is being brought: what it is called. It is never removed.
    own: Option<String>,
}

#[derive(Default)]
pub struct Units {
    /// The car police of the game itself were last seen driving.
    cruiser: Option<Model>,
    list: Vec<Unit>,
    next: u32,
    running: bool,
    /// One like the player's own, which is too far away to be loaded.
    copy: Option<ScriptHandle>,
}

pub type Shared = Rc<RefCell<Units>>;

/// Says it on the phone while the dial pad is up, else as a message.
fn tell(g: &Game<'_>, text: &str, voice: &str) {
    if glass::is_shown() {
        glass::say(text, voice);
    } else {
        let _ = g.notify(text);
    }
}

pub fn call(units: &Shared, g: &Game<'_>, service: Service) -> Result<()> {
    if units.borrow().list.iter().any(|u| u.own.is_none() && u.service == service && u.phase != Phase::Leaving) {
        tell(g, "I said hold on! Help is already on the way.", "already");
        return Ok(());
    }
    let me = g.player()?;
    let at = me.position()?;
    let mut target = None;
    if service == Service::Mechanic {
        let car = match me.vehicle()? {
            Some(v) => Some(v),
            None => g.nearest_vehicle(30.0).ok(),
        };
        let Some(car) = car else {
            tell(g, "I'm sorry. There is no vehicle near you to fix.", "sorry");
            return Ok(());
        };
        target = Some(car.handle()?);
    }
    let Some((spot, heading)) = road_spot(g, at, NEAR, FAR) else {
        tell(g, "I'm sorry. Nobody can get to you there.", "sorry");
        return Ok(());
    };
    let now = g.now_ms();
    let salt = now as usize / 7;
    let cruiser = units.borrow().cruiser;
    let Some(car) = pick_car(g, service, salt, cruiser) else {
        tell(g, "I'm sorry. Nobody is free right now.", "sorry");
        return Ok(());
    };
    let id = {
        let mut u = units.borrow_mut();
        u.next += 1;
        let id = u.next;
        u.list.push(Unit {
            service,
            car: None,
            crew: Vec::new(),
            blip: None,
            phase: Phase::Coming,
            since: now,
            goal: at,
            bare: Vec::new(),
            off: false,
            still: 0,
            moved: 0,
            target,
            at_it: None,
            busy: now,
            done: 0,
            id,
            own: None,
        });
        id
    };
    let models = match service {
        Service::Police => POLICE,
        Service::Ambulance | Service::Fire => MEDICS,
        Service::Mechanic => MECHANICS,
    };
    let crew = if service == Service::Mechanic { 1 } else { 2 };
    spawn(units, g, id, car, (0..crew).map(|i| Model::from_hash(models[(salt + i) % models.len()])).collect(), spot, heading);
    let text = match service {
        Service::Police => "Your location has been identified and a SWAT team has been dispatched to your location.",
        Service::Ambulance => "Your location has been identified. You will be rescued shortly.",
        Service::Fire => "Please hold and someone will be with you shortly.",
        Service::Mechanic => "No problem. I can help you with that.",
    };
    tell(g, text, glass::voice(service));
    watch(units, g);
    Ok(())
}

/// Calls everyone off.
pub fn send_home(units: &Shared, g: &Game<'_>) {
    let now = g.now_ms();
    for u in units.borrow_mut().list.iter_mut() {
        leave(g, u, now);
    }
    tell(g, "Everyone is called back. Goodbye.", "home");
}

/// Removes everyone at once.
pub fn clear(units: &Shared, g: &Game<'_>) {
    let list = core::mem::take(&mut units.borrow_mut().list);
    for u in &list {
        remove(g, u);
    }
}

/// What a car is called.
pub fn car_name(g: &Game<'_>, model: u64) -> String {
    let m = g.vehicle_models().into_iter().find(|m| m.model.hash() == model);
    m.filter(|m| !m.name.is_empty()).map_or_else(|| String::from("Your car"), |m| m.label())
}

/// Puts one of the same model near the player. The one from before is moved, if it is still around.
#[allow(dead_code)]
pub fn put_copy(units: &Shared, g: &Game<'_>, model: u64) -> Result<()> {
    let (name, me) = (car_name(g, model), g.player()?);
    let Some((to, heading)) = road_spot(g, me.position()?, COPY_NEAR, COPY_FAR) else {
        return g.notify(&format!("There is no room for your {name} here."));
    };
    let text = format!("Your {name} is near you.");
    let before = units.borrow().copy.and_then(|h| g.vehicle_from_handle(h));
    if let Some(v) = before.filter(|v| v.is_alive() && v.model().is_ok_and(|m| m.hash() == model)) {
        if v.occupants()?.is_empty() {
            v.entity().set_position(to)?;
            v.entity().set_heading(heading)?;
            return g.notify(&text);
        }
    }
    let (units, model) = (units.clone(), Model::from_hash(model));
    g.sequence("own_car_copy")
        .then(move |g| {
            if !g.request_model(model)? {
                return Err(Error::ModelStreaming);
            }
            let r = g.spawn_vehicle(model, to, heading).and_then(|v| v.handle());
            viper::log!("cars: one of the same model at {:.1} {:.1} {:.1}: {:?}", to.x, to.y, to.z, r.as_ref().map(|_| ()));
            units.borrow_mut().copy = r.as_ref().ok().copied();
            g.notify(if r.is_ok() { &text } else { "Your car can't be put here." })
        })
        .wait(350)
        .then(move |g| {
            g.release_model(model);
            Ok(())
        })
        .start();
    Ok(())
}

/// Has one of the player's own cars brought to them: a driver gets in where it stands, on a road
/// nearer by if that is far off. The car itself comes, with all that is in it. `false` if the game has
/// unloaded it, as it does with all that is far away: then it can't come.
pub fn bring(units: &Shared, g: &Game<'_>, car: &Car) -> Result<bool> {
    let name = car_name(g, car.model);
    if units.borrow().list.iter().any(|u| u.own.is_some() && u.phase != Phase::Leaving) {
        return g.notify("A car is already on its way to you.").map(|()| true);
    }
    let me = g.player()?;
    let at = me.position()?;
    let Some(v) = cars::loaded(g, car) else {
        viper::log!("cars: {name} is not loaded, {:.0} m away", car.at.distance(at));
        return Ok(false);
    };
    let place = v.position()?;
    let away = place.distance(at);
    viper::log!("cars: {name} is loaded, {away:.0} m away");
    if v.occupants()?.iter().any(|(_, p)| p.address() == me.address()) {
        return g.notify("You're already in it.").map(|()| true);
    }
    if !v.occupants()?.is_empty() {
        return g.notify(&format!("Somebody is in your {name}.")).map(|()| true);
    }
    if away < HANDED_OVER {
        return g.notify(&format!("{name} is right next to you.")).map(|()| true);
    }
    let now = g.now_ms();
    let id = {
        let mut u = units.borrow_mut();
        u.next += 1;
        let id = u.next;
        u.list.push(Unit {
            service: Service::Mechanic,
            car: Some(v.handle()?),
            crew: Vec::new(),
            blip: None,
            phase: Phase::Coming,
            since: now,
            goal: at,
            bare: Vec::new(),
            off: false,
            still: 0,
            moved: 0,
            target: None,
            at_it: None,
            busy: now,
            done: 0,
            id,
            own: Some(name.clone()),
        });
        id
    };
    let units1 = units.clone();
    let who = Model::from_hash(VALET);
    g.sequence("phone_dialer_car")
        .then(move |g| {
            let mut units = units1.borrow_mut();
            let Some(u) = units.list.iter_mut().find(|u| u.id == id && u.phase == Phase::Coming) else { return Ok(()) };
            if !g.request_model(who)? {
                return Err(Error::ModelStreaming);
            }
            let r = (|| {
                let v = u.car.and_then(|h| g.vehicle_from_handle(h)).ok_or(Error::NotFound)?;
                // Got into it meanwhile: it needs no driver.
                if !v.occupants()?.is_empty() {
                    return Err(Error::NotFound);
                }
                let at = g.player()?.position()?;
                if v.position()?.distance(at) > FAR {
                    if let Some((spot, h)) = road_spot(g, at, NEAR, FAR) {
                        v.entity().set_position(spot)?;
                        v.entity().set_heading(h)?;
                    }
                }
                let _ = v.set_engine_on(true, true, false);
                let p = g.spawn_ped(who, v.position()? + Vec3::new(2.6, 0.0, 0.3), v.heading()?)?;
                let h = p.handle()?;
                u.crew.push(h);
                u.bare.push((h, who, ModelOutfit::default_for(g, who).ok()));
                p.put_in_vehicle(&v, Seat::Driver)?;
                u.blip = g.add_blip_on_vehicle(BlipType::CAR, &v).ok();
                if let Some(b) = u.blip {
                    let _ = g.set_blip_style(b, BlipType::BLUE, true);
                    let _ = g.set_blip_name(b, "Your car");
                }
                Ok(())
            })();
            if let Err(e) = r {
                viper::log!("cars: no driver: {e}");
                // With nobody to wait for, the next step ends it.
                u.phase = Phase::Leaving;
            }
            g.release_model(who);
            Ok(())
        })
        .start();
    g.notify(&format!("{name} is on its way to you."))?;
    watch(units, g);
    Ok(true)
}

fn remove(g: &Game<'_>, u: &Unit) {
    if let Some(b) = u.blip {
        let _ = g.remove_blip(b);
    }
    for p in u.crew.iter().filter_map(|h| g.ped_from_handle(*h)) {
        let _ = p.entity().delete();
    }
    if u.own.is_some() {
        return;
    }
    if let Some(v) = u.car.and_then(|h| g.vehicle_from_handle(h)) {
        // Never with the player in it.
        let mine = g.player().is_ok_and(|p| p.vehicle().is_ok_and(|m| m.is_some_and(|m| m.address() == v.address())));
        if !mine {
            let _ = v.entity().delete();
        }
    }
}

fn spawn(units: &Shared, g: &Game<'_>, id: u32, car: Model, crew: Vec<Model>, at: Vec3, heading: f32) {
    let (u1, u2) = (units.clone(), units.clone());
    let (crew1, crew2) = (crew.clone(), crew);
    g.sequence("phone_dialer_unit")
        .then(move |g| {
            let mut units = u1.borrow_mut();
            let Some(u) = units.list.iter_mut().find(|u| u.id == id && u.phase == Phase::Coming) else { return Ok(()) };
            let mut ready = g.request_model(car)?;
            for m in &crew1 {
                ready &= g.request_model(*m)?;
            }
            if !ready {
                return Err(Error::ModelStreaming);
            }
            let v = g.spawn_vehicle(car, at, heading)?;
            u.car = Some(v.handle()?);
            Ok(())
        })
        .wait(350)
        .then(move |g| {
            let mut units = u2.borrow_mut();
            let u = units.list.iter_mut().find(|u| u.id == id);
            if let Some((u, v)) = u.and_then(|u| u.car.and_then(|h| g.vehicle_from_handle(h)).map(|v| (u, v))) {
                let _ = v.set_engine_on(true, true, false);
                for (i, m) in crew2.iter().enumerate() {
                    let side = Vec3::new(if i == 0 { 2.6 } else { -2.6 }, 0.0, 0.3);
                    let Ok(p) = g.spawn_ped(*m, at + side, heading) else { continue };
                    equip(g, u.service, &p);
                    let _ = p.put_in_vehicle(&v, if i == 0 { Seat::Driver } else { Seat::Passenger(0) });
                    if let Ok(h) = p.handle() {
                        u.crew.push(h);
                        u.bare.push((h, *m, ModelOutfit::default_for(g, *m).ok()));
                    }
                }
                u.blip = g.add_blip_on_vehicle(BlipType::CAR, &v).ok();
                if let Some(b) = u.blip {
                    let _ = g.set_blip_style(b, BlipType::BLUE, true);
                    let _ = g.set_blip_name(b, u.service.name());
                }
                viper::log!("{:?}: {} of {} people in the car", u.service, u.crew.len(), crew2.len());
            }
            g.release_model(car);
            for m in &crew2 {
                g.release_model(*m);
            }
            Ok(())
        })
        .start();
}

fn equip(g: &Game<'_>, service: Service, p: &Ped<'_>) {
    if service != Service::Police {
        return;
    }
    let cop = RelationshipGroup::from_name("COP");
    if g.has_relationship_group(cop) {
        let _ = p.set_relationship_group(cop);
    }
    let _ = p.set_max_health(250);
    let _ = p.set_health(250);
    let _ = p.set_accuracy(70);
    if let Some(w) = pistol(g) {
        let _ = g.give_weapon(p, w, 240);
    }
}

fn pistol(g: &Game<'_>) -> Option<Weapon> {
    let is = |n: &str| {
        let n = n.to_ascii_lowercase();
        n.contains("pistol") && !n.contains("flare") && !n.contains("stun")
    };
    g.weapons().into_iter().find(|w| is(&w.name) || is(&w.group)).map(|w| w.weapon)
}

// ---- cars and roads -----------------------------------------------------------------------------

/// Whether a vehicle's shown name is a police road car's.
pub fn is_police_car(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| n.contains(w));
    has(&["police", "vcpd", "sheriff", "patrol", "trooper", "interceptor"]) && is_road_car(name)
}

/// Not a boat, aircraft, bike or the like.
fn is_road_car(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| n.contains(w));
    !has(&[
            "boat", "predator", "maverick", "heli", "bike", "motorcycle", "bus", "transport", "riot", "trailer", "jet", "plane",
            "atv", "quad", "dinghy", "tactical", "armored",
    ])
}

/// The game has no car that is named a police car, so the car its own police drive by in is
/// remembered for the next call. Who the police are is seen from an officer of ours who is out: the
/// people of one group are companions to each other.
pub fn learn_cruiser(units: &Shared, g: &Game<'_>) {
    let Ok(mut units) = units.try_borrow_mut() else { return };
    if units.cruiser.is_some() {
        return;
    }
    let officer = units.list.iter().filter(|u| u.service == Service::Police).flat_map(|u| &u.crew);
    let Some(officer) = officer.filter_map(|h| g.ped_from_handle(*h)).find(up) else { return };
    for v in g.vehicles() {
        let Ok(Some(d)) = v.driver() else { continue };
        let ours = v.handle().is_ok_and(|h| units.list.iter().any(|u| u.car == Some(h)));
        if ours || feels(g, &officer, &d) != Some(0) {
            continue;
        }
        let Ok(model) = v.model() else { continue };
        let name = g.vehicle_models().iter().find(|m| m.model.hash() == model.hash()).map(|m| m.label()).unwrap_or_default();
        if !is_road_car(&name) {
            continue;
        }
        viper::log!("the police drive a {name} ({:#018x})", model.hash());
        units.cruiser = Some(model);
        return;
    }
}

fn pick_car(g: &Game<'_>, service: Service, salt: usize, cruiser: Option<Model>) -> Option<Model> {
    let all = g.vehicle_models();
    if service == Service::Police {
        if cruiser.is_some() {
            return cruiser;
        }
        let cars: Vec<_> = all.iter().filter(|m| is_police_car(&m.label())).collect();
        if !cars.is_empty() {
            let m = cars[salt % cars.len()];
            viper::log!("police car: {} (one of {})", m.label(), cars.len());
            return Some(m.model);
        }
    }
    let list: &[u64] = match service {
        Service::Police => &[SALOON],
        Service::Ambulance => AMBULANCES,
        Service::Fire => FIRE_TRUCKS,
        Service::Mechanic => TOW_TRUCKS,
    };
    let there: Vec<&u64> = list.iter().filter(|h| all.iter().any(|m| m.model.hash() == **h)).collect();
    (!there.is_empty()).then(|| Model::from_hash(*there[salt % there.len()]))
}

/// Somewhere on a road `lo` to `hi` metres from `at`: just behind a car that is driving there, or
/// (with no traffic) flat dry ground.
pub fn road_spot(g: &Game<'_>, at: Vec3, lo: f32, hi: f32) -> Option<(Vec3, f32)> {
    let cars: Vec<(Vec3, f32, bool)> = g
        .vehicles()
        .iter()
        .filter_map(|v| {
            let p = v.position().ok()?;
            let driven = v.speed().is_ok_and(|s| s > 3.0) && v.driver().is_ok_and(|d| d.is_some());
            Some((p, v.heading().ok()?, driven))
        })
        .collect();
    let free = |p: Vec3| cars.iter().all(|c| c.0.distance(p) > 6.0);
    let dry = |p: Vec3| !matches!(g.water_height(p), Ok(Some(w)) if w > p.z - 0.5);
    let ground = |p: Vec3| engine::ground_z(p + Vec3::new(0.0, 0.0, 2.0)).is_some_and(|z| (z - p.z).abs() < 2.5);
    let mid = (lo + hi) / 2.0;
    let mut best: Option<(f32, Vec3, f32)> = None;
    for (p, h, _) in cars.iter().filter(|c| c.2) {
        let spot = *p - math::forward(*h) * 10.0;
        let d = spot.distance(at);
        if d < lo || d > hi || !free(spot) || !dry(spot) || !ground(spot) {
            continue;
        }
        let off = (d - mid).abs();
        if best.is_none_or(|b| off < b.0) {
            best = Some((off, spot + Vec3::new(0.0, 0.0, 0.4), *h));
        }
    }
    if let Some((_, p, h)) = best {
        return Some((p, h));
    }
    for i in 0..24 {
        let out = math::forward(i as f32 * 2.4) * (lo + (hi - lo) * (i % 4) as f32 / 4.0);
        let p = at + out;
        let Some(z) = engine::ground_z(p + Vec3::new(0.0, 0.0, 30.0)) else { continue };
        let p = Vec3::new(p.x, p.y, z + 0.6);
        if free(p) && dry(p) && (z - at.z).abs() < 15.0 {
            return Some((p, math::heading_of(at - p)));
        }
    }
    None
}

fn drive(g: &Game<'_>, u: &Unit) {
    let car = u.car.and_then(|h| g.vehicle_from_handle(h));
    let driver = u.crew.first().and_then(|h| g.ped_from_handle(*h));
    if let (Some(v), Some(p)) = (car, driver) {
        let style = if u.service == Service::Mechanic { DrivingStyle::NORMAL } else { URGENT };
        let _ = p.drive_to(&v, u.goal, SPEED, style, 10.0);
    }
}

/// A person made from a model has no clothes and no body to draw until its outfit is on. VIper tries
/// that once; this keeps at it, and looks whether it worked.
fn dress(g: &Game<'_>, u: &mut Unit, past: u64) {
    let service = u.service;
    u.bare.retain_mut(|(h, model, outfit)| {
        let Some(p) = g.ped_from_handle(*h) else { return false };
        let worn = Outfit::of(g, &p).map(|o| {
            let n = o.items(g).len();
            o.release(g);
            n
        });
        if let Ok(n @ 1..) = worn {
            viper::log!("{service:?}: one of the crew wears {n} pieces after {past} ms");
            return false;
        }
        match outfit {
            Some(o) if o.is_loaded() => {
                let r = o.apply_now(&p);
                viper::log!("{service:?}: dressing one of the crew ({model}): {r:?}");
                // Not taken: ask for it anew.
                if !matches!(r, Ok(true)) {
                    *outfit = None;
                }
            }
            Some(_) => {}
            None => *outfit = ModelOutfit::default_for(g, *model).ok(),
        }
        if past > DRESS_MS {
            viper::log!("{service:?}: one of the crew ({model}) has no clothes after {past} ms: {worn:?}");
            return false;
        }
        true
    });
}

// ---- what they do -------------------------------------------------------------------------------

fn watch(units: &Shared, g: &Game<'_>) {
    if core::mem::replace(&mut units.borrow_mut().running, true) {
        return;
    }
    let units = units.clone();
    g.every(TICK_MS, move |g| {
        let mut all = units.borrow_mut();
        let now = g.now_ms();
        let mut gone = Vec::new();
        // Between two characters, or while the game loads, there is no player for a moment.
        let Ok(me) = g.player() else { return Ok(Flow::Continue) };
        let Ok(at) = me.position() else { return Ok(Flow::Continue) };
        for u in all.list.iter_mut() {
            if !step(g, u, &me, at, now) {
                gone.push(u.id);
            }
        }
        for u in all.list.iter().filter(|u| gone.contains(&u.id)) {
            remove(g, u);
        }
        all.list.retain(|u| !gone.contains(&u.id));
        if all.list.is_empty() {
            all.running = false;
            return Ok(Flow::Stop);
        }
        Ok(Flow::Continue)
    });
}

/// One step of a unit's work; `false` when it is over and can be removed.
fn step(g: &Game<'_>, u: &mut Unit, me: &viper::Player<'_>, at: Vec3, now: u64) -> bool {
    let past = now.saturating_sub(u.since);
    if u.crew.is_empty() {
        if u.phase == Phase::Leaving {
            return false;
        }
        if past > SPAWN_MS {
            viper::log!("{:?}: nobody came, the models didn't load or the car wasn't made", u.service);
            tell(g, "I'm sorry. Nobody is free right now.", "sorry");
            return false;
        }
        return true;
    }
    let crew: Vec<Ped<'_>> = u.crew.iter().filter_map(|h| g.ped_from_handle(*h)).filter(|p| up(p)).collect();
    dress(g, u, past);
    if !u.off && u.phase == Phase::Coming {
        if !u.bare.is_empty() && past < DRESS_HOLD_MS {
            return true;
        }
        u.off = true;
        drive(g, u);
    }
    let car = u.car.and_then(|h| g.vehicle_from_handle(h));
    let place = car.as_ref().and_then(|v| v.position().ok()).or_else(|| crew.first().and_then(|p| p.position().ok()));
    let Some(place) = place else { return false };
    let away = place.distance(at);
    let arrived = if u.own.is_some() { HANDED_OVER } else { ARRIVED };
    if u.own.is_some() && u.phase == Phase::Coming && me.vehicle().ok().flatten().zip(car.as_ref()).is_some_and(|(a, b)| a.address() == b.address()) {
        leave(g, u, now);
        return true;
    }
    if away > LOST {
        return false;
    }
    match u.phase {
        Phase::Coming => {
            if crew.is_empty() {
                leave(g, u, now);
                return true;
            }
            let slow = car.as_ref().is_some_and(|v| v.speed().is_ok_and(|s| s < 1.0));
            // A stop at a crossing is not the end of the way.
            u.still = if slow { u.still + 1 } else { 0 };
            if away < arrived || (away < 45.0 && u.still >= 10) {
                u.phase = Phase::Working;
                u.since = now;
                u.busy = now;
                u.goal = at;
                if let Some(v) = &car {
                    for p in &crew {
                        let _ = p.leave_vehicle(v);
                    }
                }
                viper::log!("{:?}: there after {} s", u.service, past / 1000);
                if let Some(name) = &u.own {
                    let _ = g.notify(&format!("{name} is here."));
                    leave(g, u, now);
                    return true;
                }
                let _ = g.notify(&format!("{} has arrived.", u.service.name()));
            } else if past > GIVE_UP_MS {
                viper::log!("{:?}: gave up {away:.0} m away", u.service);
                let _ = g.notify(&format!("{} couldn't get to you.", u.own.as_deref().unwrap_or(u.service.name())));
                leave(g, u, now);
            } else if past > STUCK_MS * (u.moved as u64 + 1) && u.moved < NEARER.len() {
                let (lo, hi) = NEARER[u.moved];
                u.moved += 1;
                let spot = road_spot(g, at, lo, hi);
                viper::log!("{:?}: still {away:.0} m away after {} s, moved nearer: {}", u.service, past / 1000, spot.is_some());
                if let (Some(v), Some((spot, h))) = (&car, spot) {
                    let _ = v.entity().set_position(spot);
                    let _ = v.entity().set_heading(h);
                    u.goal = at;
                    drive(g, u);
                }
            } else if at.distance(u.goal) > 25.0 {
                u.goal = at;
                drive(g, u);
            }
        }
        Phase::Working => {
            // Time to climb out first.
            if past < 2_000 {
                return true;
            }
            let over = match u.service {
                Service::Police => police(g, u, &crew, me, now),
                Service::Ambulance => ambulance(g, u, &crew, me, now),
                Service::Fire => fire(g, u, &crew, at, now),
                Service::Mechanic => mechanic(g, u, &crew, now),
            };
            // A gunfight may take longer.
            let limit = if u.service == Service::Police { 5 * WORK_MAX_MS } else { WORK_MAX_MS };
            if over || crew.is_empty() || past > limit {
                leave(g, u, now);
            }
        }
        Phase::Leaving if u.own.is_some() => {
            // Out of the car first, then off on foot.
            if past > 4_000 && u.at_it.is_none() {
                u.at_it = Some(now);
                for p in &crew {
                    let _ = p.wander();
                }
            }
            return past < WALK_OFF_MS;
        }
        Phase::Leaving => {
            if away > GONE || past > GONE_MS {
                return false;
            }
            // Off they go once everyone is in, or after a while without the rest.
            if u.at_it.is_none() {
                if let (Some(v), Some(driver)) = (&car, crew.first()) {
                    let inside = |p: &Ped<'_>| p.vehicle().is_ok_and(|x| x.is_some());
                    if crew.iter().all(inside) || (past > 14_000 && inside(driver)) {
                        u.at_it = Some(now);
                        let _ = driver.cruise(v, 14.0, DrivingStyle::NORMAL);
                    }
                }
            }
        }
    }
    true
}

fn up(p: &Ped<'_>) -> bool {
    p.is_alive() && !p.death_state().is_ok_and(|d| d.is_dead())
}

fn leave(g: &Game<'_>, u: &mut Unit, now: u64) {
    if u.phase == Phase::Leaving {
        return;
    }
    u.phase = Phase::Leaving;
    u.since = now;
    u.at_it = None;
    if let Some(b) = u.blip.take() {
        let _ = g.remove_blip(b);
    }
    let Some(v) = u.car.and_then(|h| g.vehicle_from_handle(h)) else { return };
    if u.own.is_some() {
        for p in u.crew.iter().filter_map(|h| g.ped_from_handle(*h)) {
            let _ = p.leave_vehicle(&v);
        }
        return;
    }
    for (i, p) in u.crew.iter().enumerate().filter_map(|(i, h)| Some((i, g.ped_from_handle(*h)?))) {
        if up(&p) && !p.vehicle().is_ok_and(|x| x.is_some()) {
            let seat = if i == 0 { Seat::Driver } else { Seat::Passenger(0) };
            let _ = p.enter_vehicle(&v, seat, Gait::Walk, Some(20_000));
        }
    }
}

/// Whether `p` has been standing within `near` of `to` for `ms`; walks there until then.
fn stand_by(u: &mut Unit, p: &Ped<'_>, to: &viper::Entity<'_>, near: f32, ms: u64, now: u64) -> bool {
    let close = p.position().ok().zip(to.position().ok()).is_some_and(|(a, b)| a.distance(b) < near);
    if !close {
        u.at_it = None;
        // Asked again now and then: whoever they go to may move.
        if u.done.is_multiple_of(6) {
            let _ = p.go_to_entity(to, Gait::Run);
        }
        u.done += 1;
        return false;
    }
    let since = *u.at_it.get_or_insert_with(|| {
        let _ = p.face(to, Some(ms as u32));
        now
    });
    now.saturating_sub(since) >= ms
}

fn ambulance(g: &Game<'_>, u: &mut Unit, crew: &[Ped<'_>], me: &viper::Player<'_>, now: u64) -> bool {
    let Some(medic) = crew.first() else { return true };
    if !stand_by(u, medic, &me.entity(), 2.6, 2_500, now) {
        return false;
    }
    let text = match me.heal() {
        Ok(()) => "The paramedics patched you up.",
        Err(_) => "The paramedics couldn't help you.",
    };
    let _ = g.notify(text);
    true
}

fn mechanic(g: &Game<'_>, u: &mut Unit, crew: &[Ped<'_>], now: u64) -> bool {
    let (Some(who), Some(car)) = (crew.first(), u.target.and_then(|h| g.vehicle_from_handle(h))) else {
        let _ = g.notify("The mechanic can't find your vehicle.");
        return true;
    };
    if !stand_by(u, who, &car.entity(), 4.5, 5_000, now) {
        return false;
    }
    let _ = car.repair();
    let _ = g.notify("Your vehicle is fixed.");
    true
}

fn fire(g: &Game<'_>, u: &mut Unit, crew: &[Ped<'_>], at: Vec3, now: u64) -> bool {
    // One flame at a time, nearest to the crew first, so it dies down instead of vanishing.
    let from = crew.first().and_then(|p| p.position().ok()).unwrap_or(at);
    let burning = g.closest_fire(from, 45.0).ok().flatten().or_else(|| g.closest_fire(at, 45.0).ok().flatten());
    if let Some(flame) = burning {
        if now.saturating_sub(u.busy) >= 4_000 || u.done == 0 {
            for (i, p) in crew.iter().enumerate() {
                let side = (from - flame) * (6.0 / from.distance(flame).max(6.0));
                let _ = p.go_to(flame + side + Vec3::new(i as f32, 0.0, 0.0), Gait::Run);
            }
        }
        let _ = g.extinguish_fires_in_range(flame, 3.0);
        u.done += 1;
        u.busy = now;
        return false;
    }
    if now.saturating_sub(u.busy) < LOOK_MS / 2 {
        return false;
    }
    let _ = g.notify(if u.done > 0 { "The fire is out." } else { "The fire crew found no fire." });
    true
}

fn police(g: &Game<'_>, u: &mut Unit, crew: &[Ped<'_>], me: &viper::Player<'_>, now: u64) -> bool {
    if let Some(bad) = threat(g, u, crew, me, now) {
        if u.done == 0 {
            let _ = g.notify("Police spotted a suspect.");
        }
        u.done += 1;
        u.busy = now;
        for p in crew {
            if !p.task_of(TaskKind::FIGHT).is_ok_and(|t| t.status(g).is_active()) {
                let _ = p.fight(&bad);
            }
        }
        return false;
    }
    if u.done == 0 && u.at_it.is_none() {
        // Come over and look around.
        u.at_it = Some(now);
        for (i, p) in crew.iter().enumerate() {
            let _ = p.go_to(u.goal + Vec3::new(3.0 - 6.0 * i as f32, 3.0, 0.0), Gait::Run);
        }
    }
    if now.saturating_sub(u.busy) < LOOK_MS || me.wanted_level().unwrap_or(0) > 0 {
        return false;
    }
    let _ = g.notify(if u.done > 0 { "Police cleared the area." } else { "Police found nothing and are leaving." });
    true
}

const RELATIONSHIP_BETWEEN_PEDS: u64 = 0xF150_8EDE_145A_52C5;
const IS_PED_HUMAN: u64 = 0x566D_8862_467F_F9E2;
const HATE: u32 = 5;

fn feels(g: &Game<'_>, a: &Ped<'_>, b: &Ped<'_>) -> Option<u32> {
    let mut args = Args::new();
    args.handle(a.handle().ok()?).handle(b.handle().ok()?);
    // SAFETY: (ped, ped) -> u32, as VIper's Call 911 example uses it.
    unsafe { g.call_by_hash(RELATIONSHIP_BETWEEN_PEDS, &args, 1) }.map(|r| r.u32())
}

/// The nearest person who is attacking someone, or armed and shooting: never the player, the crew
/// or anyone the police are friends with.
fn threat<'g>(g: &'g Game<'_>, u: &Unit, crew: &[Ped<'_>], me: &viper::Player<'_>, now: u64) -> Option<Ped<'g>> {
    let mut best: Option<(f32, Ped<'g>)> = None;
    for p in g.peds() {
        let Ok(d) = p.position().map(|x| x.distance(u.goal)) else { continue };
        if d > 40.0 || best.as_ref().is_some_and(|b| d >= b.0) || !up(&p) || p.address() == me.address() {
            continue;
        }
        if p.handle().is_ok_and(|h| u.crew.contains(&h)) {
            continue;
        }
        let human = p.handle().ok().is_some_and(|h| {
            let mut a = Args::new();
            a.handle(h);
            // SAFETY: (ped) -> bool, as VIper's Call 911 example uses it.
            unsafe { g.call_by_hash(IS_PED_HUMAN, &a, 1) }.is_some_and(|r| r.bool())
        });
        // 0 to 2: companion, respect, like.
        if !human || crew.first().and_then(|c| feels(g, c, &p)).is_some_and(|r| r <= 2) {
            continue;
        }
        let fired = p.last_fired_ms().unwrap_or(0);
        let shooting = fired != 0 && (now as u32).wrapping_sub(fired) < 30_000;
        let fighting = p.task_of(TaskKind::FIGHT).is_ok_and(|t| t.status(g).is_active());
        if shooting || fighting || (p.is_armed().unwrap_or(false) && feels(g, &p, me) == Some(HATE)) {
            best = Some((d, p));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::is_police_car;

    #[test]
    fn police_cars_by_name() {
        for n in ["Vapid Police Cruiser", "Sheriff SUV", "Bravado Police Interceptor"] {
            assert!(is_police_car(n), "{n}");
        }
        for n in ["Police Predator", "Police Maverick", "Police Bike", "Police Transporter", "Banshee", ""] {
            assert!(!is_police_car(n), "{n}");
        }
    }
}
