//! Command line front end of the test bench.

use fhrg_core::{Config, Controller, DriveMode, GearboxChoice, GearboxKind, Request};
use fhrg_sim::run::{Game, Simulation, familiarise, perfect_launch, simulate};
use fhrg_sim::{fleet, recording, report, scenario};
use fhrg_telemetry::Frame;
use std::error::Error;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

const USAGE: &str = "\
Test bench for the shift logic

  fhrg-bench list
      Show the cars and scenarios.
  fhrg-bench run <car> <scenario> [options]
      Drive one scenario and print every gear change.
  fhrg-bench matrix [options]
      Drive every car through every scenario. Fails if one does what no car may.
  fhrg-bench udp <car> <scenario> [--to 127.0.0.1:8000] [options]
      Send the drive as Forza telemetry in real time, to try the app without the
      game. The simulated car shifts with its own controller.
  fhrg-bench replay <file.fhrec.gz> [options]
      Feed a recording to the controller and print what it would do. It starts
      with the settings and the learned cars of the app that made it.

Options
  --mode normal|sport|eco|manual   shift program (default normal)
  --gearbox auto|converter|dct|sequential|truck
  --bias <-1..1>                   shift earlier or later
  --cold                           do not let the controller learn the car first
  --rate <hz>                      telemetry rate (default 60)
  --delay <ms>                     input delay (default 30)
  --loss <percent>                 lost packets (default 0)
  --no-neutral                     never report neutral, like FH4
  --csv <file>                     write the trace of `run` or `replay`
";

struct Options {
    cfg: Config,
    /// The options on the command line. A default value may be meant, too.
    given: Vec<String>,
    game: Game,
    cold: bool,
    csv: Option<String>,
    to: String,
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() {
    if let Err(e) = real_main() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let mut words = Vec::new();
    let mut o = Options {
        cfg: Config::default(),
        given: Vec::new(),
        game: Game::default(),
        cold: false,
        csv: None,
        to: "127.0.0.1:8000".into(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        o.given.push(a.clone());
        let mut value = || args.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--mode" => {
                o.cfg.mode = match value()?.as_str() {
                    "normal" => DriveMode::Normal,
                    "sport" => DriveMode::Sport,
                    "eco" => DriveMode::Eco,
                    "manual" => DriveMode::Manual,
                    m => return Err(format!("unknown mode {m}").into()),
                }
            }
            "--gearbox" => {
                let fixed = GearboxChoice::Fixed;
                o.cfg.gearbox = match value()?.as_str() {
                    "auto" => GearboxChoice::Auto,
                    "converter" => fixed(GearboxKind::TorqueConverter),
                    "dct" => fixed(GearboxKind::DualClutch),
                    "sequential" => fixed(GearboxKind::Sequential),
                    "truck" => fixed(GearboxKind::HeavyTruck),
                    g => return Err(format!("unknown gearbox {g}").into()),
                }
            }
            "--bias" => o.cfg.shift_bias = value()?.parse()?,
            "--cold" => o.cold = true,
            "--rate" => o.game.rate = value()?.parse::<f32>()?.clamp(5.0, 500.0),
            "--delay" => o.game.input_delay = value()?.parse::<f32>()?.max(0.0) / 1000.0,
            "--loss" => o.game.loss = value()?.parse::<f32>()?.clamp(0.0, 100.0) / 100.0,
            "--no-neutral" => o.game.show_neutral = false,
            "--csv" => o.csv = Some(value()?),
            "--to" => o.to = value()?,
            "-h" | "--help" => words.push("help".to_owned()),
            f if f.starts_with('-') => return Err(format!("unknown option {f}").into()),
            _ => words.push(a),
        }
    }
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => list(),
        ["run", car, scenario] => run(car, scenario, &o)?,
        ["matrix"] => matrix(&o)?,
        ["udp", car, scenario] => udp(car, scenario, &o)?,
        ["replay", file] => replay(file, &o)?,
        [] | ["help"] => print!("{USAGE}"),
        _ => return Err(format!("unknown command\n\n{USAGE}").into()),
    }
    Ok(())
}

fn list() {
    println!("Cars");
    for v in fleet() {
        println!("  {:<12} {}", v.id, v.name);
    }
    println!("\nScenarios");
    for s in scenario::scenarios() {
        println!("  {:<12} {} ({:.0} s)", s.id, s.name, s.duration);
    }
}

fn lookup(car: &str, scenario: &str) -> Result<(fhrg_sim::Vehicle, scenario::Scenario)> {
    Ok((
        fleet::find(car).ok_or_else(|| format!("no car {car}, see `list`"))?,
        scenario::find(scenario).ok_or_else(|| format!("no scenario {scenario}, see `list`"))?,
    ))
}

fn run(car: &str, id: &str, o: &Options) -> Result<()> {
    let (v, s) = lookup(car, id)?;
    let known = if o.cold { None } else { familiarise(&v, o.game, o.cfg) };
    println!("{}: {}", v.name, s.name);
    let duration = s.duration;
    let out = simulate(&v, s, o.game, o.cfg, known);
    for s in &out.shifts {
        println!("{}", report::shift_line(s));
    }
    println!("\n{}\n{}", report::MATRIX_HEADER, report::matrix_row(v.id, id, &out));
    println!(
        "distance {:.0} m, top speed {:.0} km/h",
        out.metrics.distance,
        out.metrics.top_speed * 3.6
    );
    if id == "launch" {
        let best = perfect_launch(&v, duration);
        println!("{:.1} % of a perfectly shifted run", 100.0 * out.metrics.distance / best);
    }
    if let Some(p) = &out.profile {
        println!(
            "learned: limiter {:?} (real {}), top gear {:?} (real {})",
            p.limiter,
            v.limiter,
            p.top_gear,
            v.top()
        );
    }
    if let Some(path) = &o.csv {
        std::fs::write(path, report::csv(&out.samples))?;
    }
    Ok(())
}

fn matrix(o: &Options) -> Result<()> {
    println!("{}", report::MATRIX_HEADER);
    // One thread per car; joined in order, so the report stays sorted.
    let complaints: u32 = std::thread::scope(|scope| {
        let jobs: Vec<_> = fleet()
            .into_iter()
            .map(|v| scope.spawn(move || matrix_of(&v, o.game, o.cfg, o.cold)))
            .collect();
        let print = |job: std::thread::ScopedJoinHandle<'_, (String, u32)>| {
            let (text, complaints) =
                job.join().unwrap_or_else(|_| ("a simulation crashed\n".into(), 1));
            print!("{text}");
            complaints
        };
        jobs.into_iter().map(print).sum()
    });
    match complaints {
        0 => Ok(()),
        n => Err(format!("{n} of these drives went wrong, look for \"<--\"").into()),
    }
}

fn matrix_of(v: &fhrg_sim::Vehicle, game: Game, cfg: Config, cold: bool) -> (String, u32) {
    let known = if cold { None } else { familiarise(v, game, cfg) };
    let (mut out, mut complaints) = (String::new(), 0);
    for s in scenario::scenarios() {
        let (id, duration) = (s.id, s.duration);
        let result = simulate(v, s, game, cfg, known.clone());
        out += &report::matrix_row(v.id, id, &result);
        if id == "launch" {
            let score = 100.0 * result.metrics.distance / perfect_launch(v, duration);
            out += &format!("  {score:.1} % of perfect");
        }
        if let Some(complaint) = result.metrics.complaint(id) {
            out += &format!("  <-- {complaint}");
            complaints += 1;
        }
        out.push('\n');
    }
    (out, complaints)
}

fn udp(car: &str, id: &str, o: &Options) -> Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect(&o.to)?;
    println!("Sending to {}. Press Ctrl+C to stop.", o.to);
    let (v, _) = lookup(car, id)?;
    let mut controller = Controller::new(o.cfg);
    controller.import_profiles(familiarise(&v, o.game, o.cfg));
    // The controller's clock must not jump back when the drive starts over.
    let mut base = 0.0;
    loop {
        let (v, s) = lookup(car, id)?;
        let mut sim = Simulation::new(&v, s, o.game);
        let start = Instant::now();
        while !sim.is_over() {
            sim.advance();
            while let Some(packet) = sim.receive() {
                // Nobody listening is not an error.
                let _ = socket.send(&packet);
                if let Ok(f) = Frame::parse(&packet)
                    && let Some(r) = controller.step(&f, base + sim.clock())
                {
                    sim.press(r == Request::Up);
                }
            }
            let ahead = sim.clock() - start.elapsed().as_secs_f64();
            if ahead > 0.002 {
                std::thread::sleep(Duration::from_secs_f64(ahead));
            }
        }
        base += sim.clock() + 1.0;
    }
}

fn replay(file: &str, o: &Options) -> Result<()> {
    let (mut notes, records) = recording::open(file.as_ref())?;
    if o.cold {
        notes.cars.clear();
    }
    // What the command line asks for wins.
    let is_given = |option: &str| o.given.iter().any(|g| g == option);
    if is_given("--mode") {
        notes.shifting.mode = o.cfg.mode;
    }
    if is_given("--gearbox") {
        notes.shifting.gearbox = o.cfg.gearbox;
    }
    if is_given("--bias") {
        notes.shifting.shift_bias = o.cfg.shift_bias;
    }
    if !notes.version.is_empty() {
        println!("Recorded by version {} with {:?}", notes.version, notes.shifting);
    }
    let mut controller = notes.controller();
    let mut csv = String::from("time,speed_kmh,rpm,gear,target,throttle,brake,reason\n");
    let mut gear = None;
    let mut last_request = f64::NEG_INFINITY;
    for record in records {
        // The end is missing if the app was killed. The rest is still good.
        let (ms, packet) = match record {
            Ok(record) => record,
            Err(e) => {
                println!("The recording breaks off: {e}");
                break;
            }
        };
        let now = f64::from(ms) / 1000.0;
        let f = match Frame::parse(&packet) {
            Ok(f) => f,
            Err(e) => {
                println!("{now:8.2} s  unreadable packet: {e}");
                continue;
            }
        };
        let request = controller.step(&f, now);
        let s = *controller.status();
        if f.is_race_on && gear != Some(f.gear) {
            println!(
                "{now:8.2} s  gear {}  {:5.1} km/h  {:5.0} rpm",
                f.gear,
                f.speed * 3.6,
                f.engine_rpm
            );
            gear = Some(f.gear);
        }
        if let Some(r) = request {
            // The recording cannot react.
            controller.cancel();
            if now - last_request < 1.0 {
                continue;
            }
            last_request = now;
            println!(
                "{now:8.2} s    would shift {r:?} ({:?})  {:5.1} km/h  {:5.0} rpm  throttle {:3.0} %",
                s.reason,
                f.speed * 3.6,
                f.engine_rpm,
                f.throttle * 100.0
            );
        }
        if o.csv.is_some() {
            use std::fmt::Write as _;
            let _ = writeln!(
                csv,
                "{now:.3},{:.2},{:.0},{},{},{:.3},{:.3},{:?}",
                f.speed * 3.6,
                f.engine_rpm,
                f.gear,
                s.target,
                f.throttle,
                f.brake,
                s.reason
            );
        }
    }
    println!("\nLearned");
    let (engine, ratios) = (controller.engine(), controller.ratios());
    println!(
        "  engine   {:?}, limiter {:.0} rpm{}",
        engine.kind(),
        engine.limit(),
        if engine.limit_known() { "" } else { " (guess)" }
    );
    for g in 1..=10 {
        if ratios.is_known(g)
            && let Some(k) = ratios.ratio(g)
        {
            println!("  gear {g:>2}  {:.3} rpm per wheel rpm", k * std::f32::consts::TAU / 60.0);
        }
    }
    if let Some(path) = &o.csv {
        std::fs::write(path, csv)?;
    }
    Ok(())
}
