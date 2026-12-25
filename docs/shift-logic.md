# How the gearbox decides

Older versions compared the pedal with fixed rpm thresholds. That works for the
car it was tuned on. A truck that lives between 1,000 and 1,800 rpm, a car with
four gears, or an engine swap needed their own special case.

This version has no shift table. Many times a second it asks one question:

> Given what the driver wants right now, what would each gear deliver, and is
> any of them enough of an improvement to be worth a shift?

The idea is not new. Production controllers and research models moved from
fixed maps to predictions for the same reason, see [Sources](#sources).

## What the game tells us, and what it does not

Forza's Data Out contains engine speed, torque, power, boost, wheel speeds, tyre
slip, suspension travel, acceleration, pedals and the current gear. It does
**not** contain gear ratios, the number of gears, the torque curve, the rev
limiter or the car's name. So these are learned while driving:

| Learned | From | Until then |
|---|---|---|
| Ratio of each gear | Engine speed ÷ driven wheel speed while the driveline is locked | Typical steps between gears |
| Rolling radius | Road speed ÷ wheel speed without slip | A typical tyre |
| Torque curve | Torque at full throttle, in 48 steps | A typical curve for the engine type |
| Rev limiter | Where the engine stops revving | 88 % of the rev counter |
| Number of gears | An upshift that has no effect, twice. Now and then it is tried again, in case the key press got lost | 10 |
| Weight and drag | Least squares on force and acceleration, with the slope removed | 1.5 t |

What was learned is stored per car, performance index, cylinder count and rev
range, so a tuned car counts as a new one. If the ratios change
without that, they are measured again.

## The price of a gear

Every gear gets a price. The lowest one wins.

1. **Missing power.** How far the gear falls short of what the driver asks for.
   On a climb, or against the wind, at least what it takes to hold the speed.
2. **Revs.** Distance from the engine speed that suits the mood: low when
   cruising, higher when driving hard or braking hard. This fades out towards
   full throttle.
3. **Lugging.** A steep price below the range where the engine runs smoothly.
4. **Shifting.** Every change costs something, skipping gears a little more.

The usual rules follow from these four terms, without being programmed:

* At full throttle only power matters, so the car shifts where the next gear
  starts to pull harder. For most engines that is near the limiter, for a
  diesel or an electric motor well before.
* At light throttle the lowest engine speed that still covers the demand wins.
* Pressing the pedal down gives a kickdown, across several gears if needed.
* On a hill the higher gear is not chosen if it could not hold the speed. That
  is what stops a gearbox from hunting.

A gear is not considered at all if it would exceed the limiter. The prediction
looks ahead by the shift delay that was measured in the game.

## When it waits

The best gear is not always taken at once:

| Situation | What happens |
|---|---|
| Cornering | The gear is held, except when braking or when power is badly needed |
| Throttle closed after hard driving | No upshift for one to three seconds |
| Braking | No upshift, downshifts one after another as the car slows |
| Wheelspin | No upshift just because the wheels are fast, unless the engine stays on the limiter. No downshift that adds spin |
| In the air, handbrake | The gear is held. Parked with the handbrake on, it goes down to first |
| Long descent, throttle closed, gaining speed | Downshifts for engine braking, and an upshift when the engine reaches the limiter |
| The pedal is on its way down | No upshift, it would be taken back at once |
| The driver shifted by hand | That gear is kept for a few seconds, or until the pedal is floored |
| An upshift turned out to be a mistake | The next one has to offer more |

## Asking and answering

A shift is a request, and the game answers with the gear it reports. Only one
request can be under way. The next one waits for the answer or a timeout.

This is what prevents the car from ending up in reverse. The old program sent
the next downshift while the game still reported second gear, although the
shift into first was already coming. A downshift from first gear is never sent.
If the game hangs for a moment, the request stays open until it goes on.

If nothing happens several times, or the gear changes the wrong way, the app
says so: the shift keys are not bound, the transmission is not set to Manual,
or the two keys are swapped. With swapped keys it stops shifting until they are
changed, in the app or in the menu of the game.

## Engines and gearboxes

The type of engine only decides the assumptions before anything is learned, and
how low the revs may go: naturally aspirated, turbocharged, low-revving, heavy
diesel, electric.

The type of gearbox decides the character. `Suits the car` picks one from the
engine and the performance class, and you can choose another.

| | Automatic | Dual clutch | Sequential | Heavy truck |
|---|---|---|---|---|
| Price of a shift | medium | low | lowest | highest |
| Pause between upshifts | 0.8 s | 0.45 s | 0.3 s | 1.2 s |
| Skips gears going up | no | no | no | one |
| Gears down in one go | up to 4 | up to 4 | up to 5 | up to 3 |
| Pulls away in | 1st | 1st | 1st | 2nd |

Modes shift the balance. *Eco* accepts less power in reserve, *Sport* keeps more
and stays alert for longer, *Manual* never shifts but keeps learning.

## Trying it

The test bench drives simulated cars and talks to the logic with real Forza
packets, including delay, jitter and packet loss. It selects reverse when asked
to downshift from first, just like the game.

```sh
cargo run -p fhrg-sim -- list
cargo run -p fhrg-sim -- run truck climb
cargo run -p fhrg-sim -- run supercar track --mode sport --csv track.csv
cargo run -p fhrg-sim -- matrix                 # every car, every situation
cargo run -p fhrg-sim -- udp sedan city         # feeds the app without the game
cargo run -p fhrg-sim -- replay drive.fhrec.gz  # a recording from the app
```

`cargo test -p fhrg-sim` asserts the result for the whole fleet, from a
one-litre city car to a loaded 36-tonne truck: never into reverse, never over
the limiter through a downshift, no hunting, and acceleration close to that of a driver who knows the
ideal shift points. The simulator is a model, not the game. If a car behaves
badly, record the drive on the Connection page and attach the file to an issue.

To change the behaviour, start with `Behaviour` in
[`traits.rs`](../crates/fhrg-core/src/traits.rs) and `plan` in
[`planner.rs`](../crates/fhrg-core/src/planner.rs), then run `matrix`.

## Sources

* [EPA ALPHAshift, SAE 2015-01-1142](https://19january2021snapshot.epa.gov/sites/static/files/2016-10/documents/2015-01-1142.pdf):
  a cost per gear instead of a shift table, which carries over between engines
* [US5157609](https://patents.google.com/patent/US5157609A/en) (Porsche):
  recognising the driving style, holding gears in corners and after lifting off
* [US5172609](https://patents.google.com/patent/US5172609A/en) and
  [US5738605](https://patentimages.storage.googleapis.com/79/8d/25/3e5c9acb6f93cd/US5738605.pdf): predicting whether
  the next gear can hold the speed on a climb
* [Porsche on the PDK](https://newsroom.porsche.com/christophorus/en/2026/420/e-shift.html)
* [Detroit DT12 road test](https://www.truckinginfo.com/152502/test-drive-daimlers-dt12-automated-transmission):
  engine speeds and skipped gears of an automated truck gearbox
* [Forza Horizon 6 Data Out](https://support.forza.net/hc/en-us/articles/51744149102611-Forza-Horizon-6-Data-Out-Documentation)

These describe ideas. No code or calibration was taken from them.
