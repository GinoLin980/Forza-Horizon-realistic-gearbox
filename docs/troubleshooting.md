# When something does not work

Open the **Connection** page first. It lists what it has found, the most
important thing at the top, with a button where a repair is possible.

## No telemetry

In the game, open *Settings*, then *HUD and gameplay*, and scroll to the bottom:

| Setting | Value |
|---|---|
| Data Out | On |
| Data Out IP address | `127.0.0.1` |
| Data Out IP port | `8000`, or whatever the app shows |

Then drive a few metres. The game sends nothing useful in menus.

| The app says | What it means |
|---|---|
| The port is taken | It names the program where it can. Close that, or change the port here **and** in the game. |
| Another program listens on the same port | Only one of them gets the packets. Give the app its own port and enter the other program under *Forward to other programs*. |
| Windows keeps this port for itself | Hyper-V, WSL or Docker have reserved it. Use another port. |
| Windows keeps the game from talking to this PC | See below. |
| Packets on this PC do not get through | The app sent itself a packet and it did not arrive. Look at security software. |

Avoid ports 5200 to 5300. The game uses them itself.

### Forza Horizon 4 from the Microsoft Store

This version runs in a sandbox that may not talk to programs on the same PC. The
app offers **Allow the connection**, which adds the exemption Windows provides
for this. Windows asks for permission once. Restart the game afterwards.

The separate "Ping and Retroflect" program is no longer needed.

Forza Horizon 5 and 6 are not sandboxed this way, as far as we know. If nothing
else helps, the exemption can be tried there too.

If the exemption does not help either, there is a last resort: the game sends to
`192.0.2.1`, and a driver returns the packets. For this, download WinDivert
2.2.2-A from its [release page](https://github.com/basil00/WinDivert/releases) and put
`WinDivert.dll` and `WinDivert64.sys` from the `x64` folder next to the app. The
app accepts only these original files. Virus scanners often complain about this
driver, and we do not know how anti-cheat software reacts to it.

### Playing on an Xbox or another PC

Enter this PC's address, shown on the Connection page, instead of `127.0.0.1`,
and use **Allow in the firewall**. The app then shows the shift points, but it
cannot press buttons on another device.

## Force feedback stops during a shift

The game follows the device that was used last. When the app presses a key, the
keyboard is that device for a moment, and the wheel or gamepad goes numb. This
cannot be repaired from outside the game, only avoided by not using the keyboard.
The Shift output page has two ways to do that. **Both are experimental**, and
neither has been confirmed with every wheel or gamepad.

### Wheels: virtual joystick

1. Install [vJoy](https://github.com/BrunnerInnovation/vJoy/releases).
2. In *Configure vJoy*, give device 1 14 buttons or more and switch **all**
   force feedback effects off.
3. Choose *Virtual joystick* on the Shift output page.
4. In the game, create a custom wheel profile and bind shift up and shift down
   in it. Use the test buttons of the app: they press three seconds later, which
   leaves time to switch to the game.

Forza Horizon 6 may keep only the last button bound to an action, which would
cost you the paddles. In that case choose *One button per gear* in the app and
bind the single gears instead.

If force feedback is gone after saving the bindings, restart the game.

Forza Horizon 6 sends force feedback to the wheel registered as device 1. If
that is not your wheel any more, start the game with only the wheel plugged in,
check the force feedback, and then connect everything else one by one. An update
[announced for 21 January 2027](https://forza.net/news/forza-horizon-6-steering-wheel-peripherals)
lets the game prefer devices that have force feedback, which is another reason to
switch the effects of vJoy off.

### Xbox gamepads: virtual gamepad

The game sees one virtual pad: a copy of yours with the shift button mixed in.

1. Install [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) and
   [HidHide](https://github.com/nefarius/HidHide/releases), then restart the PC.
2. Choose *Virtual gamepad* on the Shift output page.
3. The two buttons there must be the ones that shift in the game: `B` and `X`
   unless you have changed them.
4. If the game ran already, reconnect the gamepad. Programs keep the gamepads
   they have opened, even if those are hidden afterwards.

If the app says that the game sees two gamepads, HidHide is missing or does not
answer. Close *HidHide Configuration Client*, it lets nobody else in while it is
open.

The rumble motors in the triggers do not work this way. While the app runs, the
real pad is hidden from the game. It is shown again when the app closes. If the
app was killed, start it once more, or remove the pad in *HidHide Configuration
Client*.

### Staying with the keyboard

If a rumble keeps going after a shift, *Stop rumble that hangs after a shift*
ends it. A shorter hold time can make the gap smaller.

## The car does not shift

* In the difficulty settings, set the transmission to **Manual**, not to *Manual
  with clutch*.
* The shift keys must be the same in the game and on the Shift output page.
* The game must be in front. The app does not type into other windows.
* If the game runs as administrator, the app must as well. It offers a restart.
* In *Manual* mode the app never shifts.

## It shifts at odd moments

The first kilometre with a car is guesswork, because the game does not send gear
ratios. One acceleration at full throttle through the gears is enough to learn
most of it. After changing parts, use *Learn this car again* on the Shift points
page.

If it still feels wrong, press *Start recording* on the Connection page, drive
until it happens, and attach the file to an
[issue](https://github.com/GinoLin980/Forza-Horizon-realistic-gearbox/issues). It contains
the telemetry, the shift settings and what was learned about your cars, nothing
about you or your PC. The situation can be replayed from it.

## Where are my settings?

`%APPDATA%\ForzaHorizonRealisticGearbox`. Delete the folder to start over.
