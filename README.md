# Phone Dialer VI

## A dial pad on the game's own phone, in GTA VI

![The dial pad, a call, the contacts, the 911 operator and an answer](screens.png)

Take out your phone, press **Y** and dial. Call **911** and an operator asks whether you need the police, the fire
department or an ambulance. Then they really come.

The voice on the line is real: recordings of voice actor Allison Smith, made for the open-source phone system Asterisk.

A free, open-source [VIper](https://gitlab.com/viper-mods-group/viper) mod for story mode, game build 1.0.2.1.

## Who you can call

- **Police:** go for whoever is shooting or fighting near you.
- **Ambulance:** the paramedics heal you.
- **Fire Department:** the crew puts out fires within 45 m.
- **Mechanic (555-0110):** fixes your car, or the one nearest to you.
- **Contacts:** call each of them directly, or send everyone home.
- **Your vehicles:** in the mod menu, Call Your Vehicles lists the ones you own, boats too. A driver brings the one you pick.
  If it is far away, one of the same model is put near you.

## Controls

| | Controller | Keyboard |
|---|---|---|
| Dial pad, with the phone out | Y / Triangle | Tab |
| Dial pad, in the phone's Contacts app | RB / R1 | E |
| Move and press | D-pad and A / Cross | |
| Contacts, on the dial pad | RB / R1 | |
| Back | B / Circle | |

Everyone can be called from the mod menu too.

## Install on LMB

This is the setup the mod was tested on.

1. Download `Phone-Dialer-VI-v0.3.9.zip` from this page's **Releases** and extract it.
2. Close the game.
3. Copy `viper_phone_dialer.dll` into `%LOCALAPPDATA%\VIper\mods`. Create the folder if it isn't there.
4. Copy `LMB\lmb_throw_loader.dll` into the `mods` folder of your LMB folder, the one with `larp.exe`. It is
   the same file in all my mods. **Replace it if you have one from before 31 December 2026**: older ones don't start
   this mod.
5. Optional: copy `LMB\viper.toml` next to `larp.exe` for the R3 + D-pad down menu. Without it, the menu is View +
   D-pad down. If you already have that file, copy the lines over instead.
6. Start the game.

To uninstall, close the game and delete `viper_phone_dialer.dll`. Delete `lmb_throw_loader.dll` too if you don't use any of my
other mods.

**Other runtimes** (Darner, VIctory, LARP and so on) are untested. Install VIper, copy the mod into
`%LOCALAPPDATA%\VIper\mods`, and leave `lmb_throw_loader.dll` out.

**Nothing happens?** Look for `lmb_throw_loader.log` and `viper-phone-dialer.log` in LMB's `mods` folder. If they aren't there, check
steps 3 and 4. When you report a problem, attach both.

Windows' Smart App Control can block mods like this one, because the files aren't signed. If it does, the mod doesn't
start. Windows then shows a notification, or you can look in Windows Security under App & browser control.

## Known limits

- This is an early version.
- Everyone on the phone has the same voice.
- No sirens, and the fire crew wears paramedic uniforms.
- Someone you call can get stuck in traffic. You are told when they can't get to you.
- The one of the same model that is put near you when your own is far away doesn't have its paint, parts or belongings.
  [Call Vehicle VI](https://github.com/Anonymize242/call-vehicle-vi) remembers the paint and parts.

## More of my mods

- [Headhunter VI](https://github.com/Anonymize242/headhunter-vi): Hitman's melee throw: snap to the head and throw
- [Drop Pin Saves QoL](https://github.com/Anonymize242/drop-pin-saves): save anywhere and load right where you were
- [Outfit Swap VI](https://github.com/Anonymize242/outfit-swap-vi): take the clothes of someone who is down, and change on the fly
- [Call Vehicle VI](https://github.com/Anonymize242/call-vehicle-vi): have your vehicles brought to you, or put any vehicle next to you

## Building

    rustup target add x86_64-pc-windows-msvc
    cargo build --release --locked

Tests: `cargo test --lib --target <your host target>`. The source of the LMB loader is in
[Headhunter VI](https://github.com/Anonymize242/headhunter-vi/tree/main/lmb-loader).

## Credits and licence

GPL-3.0-or-later. Built with [VIper](https://gitlab.com/viper-mods-group/viper). Part of the police logic is adapted from
its "Call 911" example. The Dial Pad button beside Contacts (`src/button.gfx`) is the wardrobe screen of VIper's
appearance menu, unchanged. The font is Barlow (SIL Open Font License, `src/font-OFL.txt`).

The voice is [Allison Smith](http://www.theivrvoice.com)'s, from the
[Asterisk sound packs](https://downloads.asterisk.org/pub/telephony/sounds/releases/), recorded with contributions by
Digium, Inc. and licensed under Creative Commons Attribution-ShareAlike 3.0 (`src/voice/LICENSE.txt`). The recordings were cut
and joined for this mod, which neither of them endorses.

No game files are included. Not affiliated with Rockstar Games or Take-Two Interactive.
