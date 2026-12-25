# Realistic Gearbox for Forza Horizon

An automatic transmission that shifts like a real one, for Forza Horizon 4, 5 and
6. It reads the game's telemetry, works out what every gear could deliver at this
moment, and presses the shift buttons for you.

[Website](https://ginolin980.github.io/Forza-Horizon-realistic-gearbox/) |
[Downloads](https://github.com/GinoLin980/Forza-Horizon-realistic-gearbox/releases) |
[Nexus Mods](https://www.nexusmods.com/forzahorizon5/mods/258/?tab=description) |
[Discord](https://discord.com/invite/Ch9vdu4mT4) |
[Video of an earlier version](https://youtu.be/d2Cw0pS0UbA)

![The Drive page during a simulated lap: the current gear, and the engine speed of every gear over road speed](docs/images/drive.png)

> **Version 3 is a beta.** It is a complete rewrite in Rust. The shift logic is
> tested against simulated cars, and the rest with automated tests, but it has not
> been driven in the game with every car, wheel and gamepad. Please
> [report](https://github.com/GinoLin980/Forza-Horizon-realistic-gearbox/issues)
> what goes wrong.

## What it does

* **Shifts any car.** City cars, supercars, diesels, 36-tonne trucks, three gears
  or ten, electric or not. There is nothing to set up per car: ratios, torque
  curve and rev limiter are learned while you drive, and remembered.
* **Follows your driving.** Early shifts when you cruise, kickdown when you floor
  it, downshifts under braking, no gear change in the middle of a corner, engine
  braking downhill.
* **Normal, Sport, Eco and Manual**, switched with a key while driving. If you
  shift by hand, it leaves you that gear for a while.
* **Says why.** Every shift comes with its reason, and the charts show when the
  next one is due.
* **Finds connection problems** and repairs the common ones with one click.
* **English and Traditional Chinese.**

![The Shift points page: up and down shift lines over speed and throttle](docs/images/shift-points.png)

## Getting started

1. Download the app from the
   [release page](https://github.com/GinoLin980/Forza-Horizon-realistic-gearbox/releases)
   unpack it and start `forza-gearbox.exe`. Version 3 needs 64-bit Windows 10 or 11.
2. In the game, open *Settings*, then *HUD and gameplay*. At the very bottom:
   * Data Out: `On`
   * Data Out IP address: `127.0.0.1`
   * Data Out IP port: `8000`
3. In the difficulty settings, set the transmission to **Manual** (not *Manual with
   clutch*).
4. Shift up must be `E` and shift down `Q`, or change the keys in the app.
5. Drive. The first acceleration teaches it the car.

No telemetry? A Store version that refuses to connect? The app's *Connection* page
tells you what is wrong, and [Troubleshooting](docs/troubleshooting.md) has the
details.

### Wheels and gamepads

The game stops force feedback for a moment whenever a key is pressed, because it
switches to the keyboard as its active device. Two **experimental** outputs are
meant to avoid that: a virtual joystick for wheels and a virtual gamepad for Xbox
pads. Both need extra drivers, see
[Force feedback stops during a shift](docs/troubleshooting.md#force-feedback-stops-during-a-shift).

### Try it without the game

The *Simulator* page drives 16 different vehicles through 17 situations with the
same logic and your settings. `forza-gearbox --demo` starts with a simulated drive.

## How it works

```text
 game ──UDP──► fhrg-platform ──► fhrg-runtime ──► fhrg-ui
               sockets, keys,     gearbox thread    GPUI window
               diagnosis              │  ▲
                                      ▼  │
                                  fhrg-core          fhrg-sim
                                  the shift logic ◄── cars, roads, test bench
```

| Crate | Purpose |
|---|---|
| `fhrg-telemetry` | Reads the Data Out packets, records and replays them |
| `fhrg-core` | The shift logic. No clock, no sockets, no keys |
| `fhrg-sim` | Simulated cars and roads to test it |
| `fhrg-platform` | Windows: network, key presses, drivers, diagnosis |
| `fhrg-runtime` | Runs all of it on its own threads. Knows nothing of a window |
| `fhrg-ui` | The window. Receives snapshots, sends commands, decides nothing |

[How the gearbox decides](docs/shift-logic.md) explains the logic and where the
ideas come from.

## Building

You need [Rust](https://rustup.rs). On Windows also the Visual Studio build tools
with the Windows SDK, which GPUI uses to compile its shaders.

```sh
cargo build --release -p fhrg-ui          # target/release/forza-gearbox.exe
cargo test                                # the logic, on any system
cargo run -p fhrg-sim -- matrix           # every car in every situation
cargo run -p fhrg-ui -- --demo            # the window without the game
```

On Linux, GPUI needs the development packages of libxkbcommon, Wayland, XCB and
fontconfig. The app runs there as a preview only, it cannot reach the game.

The Python version is kept in [`legacy`](legacy). Its export of torque curves has
no counterpart in version 3 yet; the *Engine* page only shows them.

## Disclaimer

This program does not touch the game's memory or files. It reads the telemetry the
game offers and presses buttons. It may still violate the
[Forza Code of Conduct](https://support.forzamotorsport.net/hc/en-us/articles/360035563914-Forza-Code-of-Conduct).
In December 2026, Forza Horizon 6
[began to end sessions and suspend players](https://forza.net/news/forza-horizon-6-anti-cheat-update)
when it detects prohibited software. We know of no statement that allows or forbids
programs that press buttons, or the drivers mentioned above. **Use it at your own
risk.**

It is not affiliated with Microsoft, Playground Games or Turn 10.

## Support

Post an [issue](https://github.com/GinoLin980/Forza-Horizon-realistic-gearbox/issues),
join the [Discord server](https://discord.com/invite/Ch9vdu4mT4), or
[vote on the Forza forum](https://forums.forza.net/t/realistic-gearbox-in-forza-horizon/703463)
for a gearbox like this in the game itself.

<a href="https://www.buymeacoffee.com/GinoLin980"><img src="https://raw.githubusercontent.com/pachadotdev/buymeacoffee-badges/main/bmc-yellow.svg" alt="Buy me a coffee" width="200"></a>

## Thanks

Earlier versions were built on these projects, and this one learned from them:

* [Forza Horizon Data Out Python](https://github.com/nikidziuba/Forza_horizon_data_out_python)
* [Assetto Corsa Real Automatic Gearbox](https://github.com/AnnoyingTechnology/assetto-corsa-real-automatic-gearbox)
* [retroflect](https://github.com/twisteroidambassador/retroflect) and
  [its fork](https://github.com/GinoLin980/retroflect)
* [The video](https://www.youtube.com/watch?v=w_d0utwbM1M) that started it all

The app uses the [Barlow](https://github.com/jpt/barlow) typeface under the
[SIL Open Font License](crates/fhrg-ui/assets/fonts/OFL.txt). The code is licensed under
the [GPL 3.0](LICENSE).
