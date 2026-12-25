use crate::config::{Config, DriveMode, GearboxChoice};
use fhrg_telemetry::Frame;
use serde::{Deserialize, Serialize};

/// Engine family. Only used as a prior until the real torque curve is learned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    #[default]
    NaturallyAspirated,
    Turbo,
    /// Low-revving: pickup diesels, big old V8s.
    LowRev,
    /// Truck and bus diesels.
    HeavyDiesel,
    Electric,
}

impl EngineKind {
    pub fn detect(f: &Frame, peak_boost: f32) -> Self {
        if f.cylinders == 0 {
            Self::Electric
        } else if f.engine_max_rpm < 3600.0 {
            Self::HeavyDiesel
        } else if f.engine_max_rpm < 5400.0 {
            Self::LowRev
        } else if peak_boost > 2.0 {
            Self::Turbo
        } else {
            Self::NaturallyAspirated
        }
    }

    /// Full-load torque relative to its peak at `x`, the position between idle
    /// (0) and the limiter (1).
    pub fn prior(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        let lerp = |pts: &[(f32, f32)]| {
            for w in pts.windows(2) {
                let ((x0, y0), (x1, y1)) = (w[0], w[1]);
                if x <= x1 {
                    return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
                }
            }
            pts[pts.len() - 1].1
        };
        match self {
            Self::NaturallyAspirated => {
                lerp(&[(0.0, 0.62), (0.3, 0.84), (0.6, 1.0), (0.8, 0.97), (1.0, 0.82)])
            }
            Self::Turbo => {
                lerp(&[(0.0, 0.42), (0.18, 0.75), (0.35, 1.0), (0.7, 0.98), (1.0, 0.76)])
            }
            Self::LowRev => {
                lerp(&[(0.0, 0.7), (0.25, 0.97), (0.45, 1.0), (0.75, 0.88), (1.0, 0.66)])
            }
            Self::HeavyDiesel => lerp(&[
                (0.0, 0.55),
                (0.2, 0.92),
                (0.35, 1.0),
                (0.55, 0.98),
                (0.8, 0.8),
                (1.0, 0.55),
            ]),
            Self::Electric => lerp(&[(0.0, 1.0), (0.4, 1.0), (0.7, 0.58), (1.0, 0.4)]),
        }
    }

    /// Lowest comfortable load point, as a position between idle and limiter.
    pub const fn lug(self) -> f32 {
        match self {
            Self::NaturallyAspirated | Self::Turbo => 0.115,
            Self::LowRev => 0.16,
            Self::HeavyDiesel => 0.27,
            Self::Electric => 0.0,
        }
    }
}

/// How the gearbox behaves: how fast, how often and how far it may shift.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GearboxKind {
    /// Planetary automatic with converter, e.g. ZF 8HP.
    #[default]
    TorqueConverter,
    /// Dual clutch, e.g. PDK or DCT.
    DualClutch,
    /// Racing sequential or single-clutch supercar gearbox.
    Sequential,
    /// Automated truck gearbox, e.g. I-Shift or TraXon.
    HeavyTruck,
}

impl GearboxKind {
    pub const ALL: [Self; 4] =
        [Self::TorqueConverter, Self::DualClutch, Self::Sequential, Self::HeavyTruck];

    /// Chooses a transmission the car could plausibly have.
    pub fn suited_to(f: &Frame, engine: EngineKind) -> Self {
        // Horizon classes: D C B A S1 S2 X.
        match (engine, f.car_class) {
            (EngineKind::HeavyDiesel, _) => Self::HeavyTruck,
            (EngineKind::Electric, _) => Self::DualClutch,
            (_, 6..) => Self::Sequential,
            (_, 3..=5) if f.engine_max_rpm >= 6500.0 => Self::DualClutch,
            _ => Self::TorqueConverter,
        }
    }
}

/// Calibration derived from drive mode × gearbox × engine. Positions on the rev
/// range are fractions between idle (0) and limiter (1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Behaviour {
    /// Pedal → demanded share of peak power is `pedal ^ gamma`.
    pub gamma: f32,
    /// Added to `gamma` for downshifts.
    pub kick: f32,
    /// Extra power the next gear must offer before an upshift.
    pub reserve: f32,
    /// Shortfall tolerated in the current gear before a downshift.
    pub tolerance: f32,
    pub lug: f32,
    /// Preferred position for calm / spirited driving.
    pub rev_calm: f32,
    pub rev_sport: f32,
    /// Position aimed for under full braking.
    pub rev_brake: f32,
    /// Price of a gear change in the planner's cost units.
    pub shift_cost: f32,
    /// Minimum seconds between gear changes, by direction of (last, next).
    pub up_up: f32,
    pub down_up: f32,
    pub up_down: f32,
    pub down_down: f32,
    pub brake_down: f32,
    pub skip_up: u8,
    pub skip_down: u8,
    pub launch_gear: u8,
    pub sport_floor: f32,
    pub sport_attack: f32,
    pub sport_decay: f32,
}

impl Behaviour {
    pub fn new(cfg: &Config, gearbox: GearboxKind, engine: EngineKind) -> Self {
        let mut b = match gearbox {
            GearboxKind::TorqueConverter => Self {
                shift_cost: 0.035,
                up_up: 0.8,
                down_up: 1.6,
                up_down: 1.4,
                down_down: 0.7,
                brake_down: 0.45,
                skip_up: 1,
                skip_down: 4,
                ..Self::BASE
            },
            GearboxKind::DualClutch => Self {
                shift_cost: 0.025,
                up_up: 0.45,
                down_up: 1.2,
                up_down: 0.9,
                down_down: 0.4,
                brake_down: 0.3,
                skip_up: 1,
                skip_down: 4,
                ..Self::BASE
            },
            GearboxKind::Sequential => Self {
                shift_cost: 0.02,
                up_up: 0.3,
                down_up: 0.9,
                up_down: 0.7,
                down_down: 0.25,
                brake_down: 0.22,
                skip_up: 1,
                skip_down: 5,
                rev_calm: 0.16,
                ..Self::BASE
            },
            GearboxKind::HeavyTruck => Self {
                shift_cost: 0.05,
                up_up: 1.2,
                down_up: 2.6,
                up_down: 2.2,
                down_down: 1.0,
                brake_down: 0.8,
                skip_up: 2,
                skip_down: 3,
                launch_gear: 2,
                ..Self::BASE
            },
        };
        match cfg.mode {
            DriveMode::Normal | DriveMode::Manual => {}
            DriveMode::Eco => {
                b.gamma = 1.45;
                b.kick = 1.3;
                b.reserve = 0.05;
                b.tolerance = 0.07;
                b.rev_calm = 0.08;
                b.sport_attack = 2.5;
                b.sport_decay = 3.0;
            }
            DriveMode::Sport => {
                b.gamma = 0.85;
                b.kick = 0.5;
                b.reserve = 0.3;
                b.tolerance = 0.03;
                b.rev_calm = 0.26;
                b.rev_brake = 0.68;
                b.sport_floor = 0.35;
                b.sport_attack = 0.4;
                b.sport_decay = 16.0;
                b.up_up *= 0.8;
                b.launch_gear = 1;
            }
        }
        b.lug = engine.lug();
        if engine == EngineKind::HeavyDiesel {
            // A truck engine works in a narrow band just above its lug limit.
            b.rev_calm = b.rev_calm.max(0.30);
            b.rev_sport = 0.55;
        }
        let bias = cfg.shift_bias.clamp(-1.0, 1.0);
        b.rev_calm = (b.rev_calm + 0.10 * bias).max(0.04);
        b.rev_sport = (b.rev_sport + 0.10 * bias).clamp(0.2, 0.75);
        b.reserve = (b.reserve + 0.15 * bias).max(0.0);
        b.gamma *= 1.0 - 0.25 * bias;
        b
    }

    const BASE: Self = Self {
        gamma: 1.15,
        kick: 0.9,
        reserve: 0.12,
        tolerance: 0.05,
        lug: 0.115,
        rev_calm: 0.12,
        rev_sport: 0.5,
        rev_brake: 0.58,
        shift_cost: 0.035,
        up_up: 0.8,
        down_up: 1.6,
        up_down: 1.4,
        down_down: 0.7,
        brake_down: 0.45,
        skip_up: 1,
        skip_down: 3,
        launch_gear: 1,
        sport_floor: 0.0,
        sport_attack: 1.1,
        sport_decay: 7.0,
    };
}

pub(crate) fn resolve_gearbox(choice: GearboxChoice, f: &Frame, engine: EngineKind) -> GearboxKind {
    match choice {
        GearboxChoice::Auto => GearboxKind::suited_to(f, engine),
        GearboxChoice::Fixed(k) => k,
    }
}
