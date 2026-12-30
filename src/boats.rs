//! Boats, which can only be brought over water. The game keeps no record of a boat that isn't loaded,
//! as it does of the player's cars. So the boat itself comes if it is loaded, and otherwise one of
//! the same model.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

use viper::{Error, Game, Model, Result, Vec3, Vehicle};
use viper_rt::layout::game::archetype;
use viper_rt::link::game_addr;
use viper_rt::{engine, math};

/// `Archetype* (u64 model, u32* id, u8 0)`, and its first bytes.
const ARCHETYPE: (u32, [u8; 16]) =
    (0x000B_F810, [0x56, 0x57, 0x55, 0x53, 0x48, 0x85, 0xc9, 0x74, 0x4b, 0x44, 0x8b, 0x15, 0xb4, 0x64, 0x61, 0x07]);
/// In a vehicle's model: what sort it is (0 car, 1 plane, 5 helicopter, 7 motorbike, 8 bicycle...).
const SORT: usize = 0x1DC;
const BOAT: u32 = 9;
const KAYAK: u32 = 10;
/// The boat the player saved in, until they take another one out.
const FIRST: u64 = 0x56A1_339A_B42C_C155;
const KEY: &str = "boat";
const MOST: usize = 8;
pub const NO_WATER: &str = "There is no open water near you.";
/// Distances from the player a boat is put at, and the room and depth it needs.
const RINGS: [f32; 5] = [12.0, 18.0, 28.0, 42.0, 60.0];
const ROOM: f32 = 9.0;
const DEPTH: f32 = 1.5;

pub fn is_boat(model: u64) -> bool {
    if !engine::lookup_model(model).is_some_and(|m| m.kind == archetype::TYPE_VEHICLE) {
        return false;
    }
    // SAFETY: the function's first bytes are compared before it is called, and it only looks the
    // model up; a vehicle's model has the field.
    let sort = unsafe {
        if engine::rd::<[u8; 16]>(game_addr(ARCHETYPE.0)) != ARCHETYPE.1 {
            return false;
        }
        let f: extern "C" fn(u64, *mut u32, u8) -> usize = core::mem::transmute(game_addr(ARCHETYPE.0));
        let at = f(model, &mut 0, 0);
        if at == 0 {
            return false;
        }
        engine::rd::<u32>(at + SORT)
    };
    floats(sort)
}

fn floats(sort: u32) -> bool {
    matches!(sort, BOAT | KAYAK)
}

/// The models of the player's boats, the one they were in last first.
pub fn mine(g: &Game<'_>) -> Vec<Model> {
    let kept = g.store().get(KEY).unwrap_or_default();
    let mut all: Vec<u64> = kept.split_whitespace().filter_map(|s| u64::from_str_radix(s, 16).ok()).filter(|&m| is_boat(m)).collect();
    if all.is_empty() {
        all.push(FIRST);
    }
    all.into_iter().map(Model::from_hash).collect()
}

/// Remembers a boat the player is in, or picked.
pub fn remember(g: &Game<'_>, model: Model) {
    let all = mine(g);
    if all[0] == model && g.store().get(KEY).is_some() || !is_boat(model.hash()) {
        return;
    }
    let all: Vec<u64> = all.iter().map(|m| m.hash()).collect();
    let text: Vec<String> = to_front(&all, model.hash()).iter().map(|m| format!("{m:016x}")).collect();
    let r = g.store().set(KEY, &text.join(" "));
    viper::log!("boats: {model} is one of the player's: {r:?}");
}

fn to_front(all: &[u64], model: u64) -> Vec<u64> {
    core::iter::once(model).chain(all.iter().copied().filter(|&m| m != model)).take(MOST).collect()
}

/// Every boat and jet ski in the game, by name.
pub fn all(g: &Game<'_>) -> Vec<(Model, String)> {
    let known = g.vehicle_models().into_iter().filter(|m| !m.name.is_empty() && is_boat(m.model.hash()));
    let mut all: Vec<(Model, String)> = known.map(|m| (m.model, m.label())).collect();
    all.sort_by_key(|m| m.1.to_lowercase());
    all
}

/// The player's boat itself, if it is loaded and empty: the one they were in last, or one of its
/// model that isn't traffic.
pub fn loaded<'g>(g: &'g Game<'_>, model: Model, at: Vec3) -> Option<Vehicle<'g>> {
    let last = g.vehicle_from_handle(viper::commands::player_vehicle(g)).map(|v| v.address());
    let mut best: Option<(bool, f32, Vehicle<'g>)> = None;
    for v in g.vehicles() {
        let is_last = Some(v.address()) == last;
        if v.model() != Ok(model) || !(is_last || v.is_ambient() == Ok(false)) || !v.occupants().is_ok_and(|o| o.is_empty()) {
            continue;
        }
        let Ok(d) = v.position().map(|p| p.distance(at)) else { continue };
        if best.as_ref().is_none_or(|b| (!is_last, d) < (!b.0, b.1)) {
            best = Some((is_last, d, v));
        }
    }
    best.map(|b| b.2)
}

/// The boat's row in a list of the player's vehicles, and how far it is if it is loaded.
pub fn row(g: &Game<'_>, model: Model) -> (&'static str, String) {
    let at = g.player().and_then(|p| p.position()).unwrap_or(Vec3::ZERO);
    match loaded(g, model, at).and_then(|v| v.position().ok()) {
        Some(p) => ("It is brought to the water near you.", format!("{:.0} m", p.distance(at))),
        None => ("Yours isn't close enough, so one of the same model is put on the water near you.", "Boat".into()),
    }
}

/// Moves the player's own boat to them. `false` if it isn't loaded.
pub fn bring(g: &Game<'_>, model: Model) -> Result<bool> {
    let at = g.player()?.position()?;
    let Some(v) = loaded(g, model, at) else { return Ok(false) };
    let Some((to, heading)) = spot(g, at) else {
        g.notify(NO_WATER)?;
        return Ok(true);
    };
    let away = v.position()?.distance(at);
    v.entity().set_position(to)?;
    v.entity().set_heading(heading)?;
    viper::log!("boats: {model} itself came from {away:.0} m away, to {:.1} {:.1} {:.1}", to.x, to.y, to.z);
    g.notify("Your boat is on the water near you.")?;
    Ok(true)
}

/// Puts a boat of this model on the water near the player.
#[allow(dead_code)]
pub fn put(g: &Game<'_>, model: Model) -> Result<()> {
    let Some((to, heading)) = spot(g, g.player()?.position()?) else {
        return g.notify(NO_WATER);
    };
    let made = Rc::new(Cell::new(false));
    let made1 = made.clone();
    g.sequence("put_boat")
        .then(move |g| {
            if !g.request_model(model)? {
                return Err(Error::ModelStreaming);
            }
            let r = g.spawn_vehicle(model, to, heading).map(|_| ());
            viper::log!("boats: {model} at {:.1} {:.1} {:.1}: {r:?}", to.x, to.y, to.z);
            made1.set(r.is_ok());
            Ok(())
        })
        .wait(350)
        .then(move |g| {
            g.release_model(model);
            g.notify(if made.get() { "Your boat is on the water near you." } else { "Your boat can't be put here." })
        })
        .start();
    Ok(())
}

/// Open water near the player, also when they are diving, and which way a boat faces there.
pub fn spot(g: &Game<'_>, at: Vec3) -> Option<(Vec3, f32)> {
    let others: Vec<Vec3> = g.vehicles().iter().filter_map(|v| v.position().ok()).collect();
    RINGS.iter().flat_map(|&r| (0..12).map(move |i| (r, i as f32 * 0.5236))).find_map(|(r, turn)| {
        let p = at + math::forward(turn) * r;
        let w = g.water_height(p).ok().flatten()?;
        let p = Vec3::new(p.x, p.y, w + 0.5);
        let deep = engine::ground_z(p).is_none_or(|z| w - z > DEPTH);
        // Nothing above it either, like a pier.
        let open = engine::ground_z(p + Vec3::new(0.0, 0.0, 12.0)).is_none_or(|z| w - z > DEPTH);
        (deep && open && others.iter().all(|o| o.distance(p) > ROOM)).then_some((p, turn))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_boat_is_first_and_none_twice() {
        assert_eq!(to_front(&[1, 2, 3], 3), [3, 1, 2]);
        assert_eq!(to_front(&[1, 2], 9), [9, 1, 2]);
        assert_eq!(to_front(&(0..20).collect::<Vec<_>>(), 30).len(), MOST);
    }

    #[test]
    fn only_boats_float() {
        assert!(floats(BOAT) && floats(KAYAK));
        assert!([0, 1, 5, 7, 8].iter().all(|&s| !floats(s)));
    }
}
