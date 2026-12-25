use crate::traits::GearboxKind;
use serde::{Deserialize, Serialize};

/// What the driver selected on the console.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveMode {
    #[default]
    Normal,
    Sport,
    Eco,
    /// The program never shifts, but keeps learning the car.
    Manual,
}

impl DriveMode {
    pub const ALL: [Self; 4] = [Self::Normal, Self::Sport, Self::Eco, Self::Manual];

    /// The letter on the gear selector.
    pub const fn letter(self) -> char {
        match self {
            Self::Normal => 'D',
            Self::Sport => 'S',
            Self::Eco => 'E',
            Self::Manual => 'M',
        }
    }
}

/// Which transmission the shift program should behave like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GearboxChoice {
    /// Pick one that suits the car.
    #[default]
    Auto,
    Fixed(GearboxKind),
}

/// Everything the player can tune.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: DriveMode,
    pub gearbox: GearboxChoice,
    /// -1 = shift earlier, 1 = hold gears longer.
    pub shift_bias: f32,
    /// How long a manual shift is respected before the program takes over
    /// again, in seconds. 0 disables the hold.
    pub manual_hold: f32,
    /// Hold the gear in corners.
    pub hold_in_corners: bool,
    /// Downshift on descents to keep the car from running away.
    pub engine_braking: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: DriveMode::Normal,
            gearbox: GearboxChoice::Auto,
            shift_bias: 0.0,
            manual_hold: 6.0,
            hold_in_corners: true,
            engine_braking: true,
        }
    }
}

impl Config {
    /// Clamps values that may come from a hand-edited file.
    pub fn sanitized(mut self) -> Self {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.shift_bias = finite(self.shift_bias, 0.0).clamp(-1.0, 1.0);
        self.manual_hold = finite(self.manual_hold, 6.0).clamp(0.0, 60.0);
        self
    }
}
