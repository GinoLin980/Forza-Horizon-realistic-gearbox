use std::fmt;

/// `Gear` value reported while driving backwards.
pub const GEAR_REVERSE: u8 = 0;
/// `Gear` value reported in neutral, and for the instant between two gears.
pub const GEAR_NEUTRAL: u8 = 11;

/// One value per wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wheels<T> {
    pub fl: T,
    pub fr: T,
    pub rl: T,
    pub rr: T,
}

impl<T: Copy> Wheels<T> {
    pub const fn all(v: T) -> Self {
        Self { fl: v, fr: v, rl: v, rr: v }
    }

    pub fn as_array(&self) -> [T; 4] {
        [self.fl, self.fr, self.rl, self.rr]
    }
}

impl Wheels<f32> {
    /// Mean over the wheels the engine turns.
    pub fn driven_mean(&self, d: Drivetrain) -> f32 {
        match d {
            Drivetrain::Fwd => 0.5 * (self.fl + self.fr),
            Drivetrain::Rwd => 0.5 * (self.rl + self.rr),
            Drivetrain::Awd => 0.25 * (self.fl + self.fr + self.rl + self.rr),
        }
    }

    /// Largest magnitude over the wheels the engine turns.
    pub fn driven_max_abs(&self, d: Drivetrain) -> f32 {
        let front = self.fl.abs().max(self.fr.abs());
        let rear = self.rl.abs().max(self.rr.abs());
        match d {
            Drivetrain::Fwd => front,
            Drivetrain::Rwd => rear,
            Drivetrain::Awd => front.max(rear),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Drivetrain {
    Fwd,
    #[default]
    Rwd,
    Awd,
}

impl Drivetrain {
    fn from_raw(v: i32) -> Self {
        match v {
            0 => Self::Fwd,
            1 => Self::Rwd,
            _ => Self::Awd,
        }
    }

    fn to_raw(self) -> i32 {
        match self {
            Self::Fwd => 0,
            Self::Rwd => 1,
            Self::Awd => 2,
        }
    }
}

/// Packet layout, identified by datagram length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// 232 bytes. No pedals and no gear, so it cannot drive a gearbox.
    Sled,
    /// 311 bytes.
    MotorsportDash,
    /// 324 bytes.
    Horizon,
    /// 331 bytes.
    Motorsport2023Dash,
}

impl Layout {
    pub const fn from_len(len: usize) -> Option<Self> {
        match len {
            232 => Some(Self::Sled),
            311 => Some(Self::MotorsportDash),
            // FH4 and FH5 send 324 bytes; the documented fields end at 323.
            323 | 324 => Some(Self::Horizon),
            331 => Some(Self::Motorsport2023Dash),
            _ => None,
        }
    }

    /// Offset of the "dash" block, `None` when the layout has none.
    const fn dash_offset(self) -> Option<usize> {
        match self {
            Self::Sled => None,
            Self::MotorsportDash | Self::Motorsport2023Dash => Some(232),
            Self::Horizon => Some(244),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The datagram length matches no known Forza layout.
    UnknownLength(usize),
    /// The game sends the "Sled" format, which carries neither pedals nor gear.
    SledOnly,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownLength(n) => write!(f, "{n}-byte datagram is not a Forza Data Out packet"),
            Self::SledOnly => {
                f.write_str("the game sends the Sled format; switch Data Out to \"Car Dash\"")
            }
        }
    }
}

impl std::error::Error for ParseError {}

/// A decoded packet. Units are the game's own: metres, seconds, rad/s, watts,
/// newton metres. Pedals are converted to `0.0..=1.0`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// `false` in menus, while paused, during loading and rewind.
    pub is_race_on: bool,
    /// Game clock in milliseconds; wraps to 0.
    pub timestamp_ms: u32,

    pub engine_max_rpm: f32,
    pub engine_idle_rpm: f32,
    pub engine_rpm: f32,

    /// Car space: x = right, y = up, z = forward (m/s²).
    pub acceleration: [f32; 3],
    /// Car space (m/s).
    pub velocity: [f32; 3],
    /// Car space (rad/s).
    pub angular_velocity: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,

    /// 0 = fully extended, 1 = fully compressed.
    pub suspension_travel: Wheels<f32>,
    /// 0 = full grip, |x| > 1 = grip lost.
    pub tire_slip_ratio: Wheels<f32>,
    /// rad/s
    pub wheel_speed: Wheels<f32>,
    pub rumble_strip: Wheels<i32>,
    pub puddle_depth: Wheels<f32>,
    pub surface_rumble: Wheels<f32>,
    /// 0 = full grip, |x| > 1 = grip lost.
    pub tire_slip_angle: Wheels<f32>,
    pub tire_combined_slip: Wheels<f32>,
    pub suspension_travel_m: Wheels<f32>,

    pub car_ordinal: i32,
    /// 0 = D … 6 = X (Horizon).
    pub car_class: i32,
    pub performance_index: i32,
    pub drivetrain: Drivetrain,
    /// 0 for electric cars.
    pub cylinders: i32,

    /// Horizon only.
    pub car_group: i32,
    /// Horizon only.
    pub smashable_vel_diff: f32,
    /// Horizon only.
    pub smashable_mass: f32,

    pub position: [f32; 3],
    /// m/s
    pub speed: f32,
    /// Watts; negative on engine braking.
    pub power: f32,
    /// Nm; negative on engine braking.
    pub torque: f32,
    pub tire_temp: Wheels<f32>,
    /// psi above atmosphere.
    pub boost: f32,
    pub fuel: f32,
    pub distance: f32,
    pub best_lap: f32,
    pub last_lap: f32,
    pub current_lap: f32,
    pub race_time: f32,
    pub lap: u16,
    pub race_position: u8,

    pub throttle: f32,
    pub brake: f32,
    pub clutch: f32,
    pub handbrake: f32,
    /// See [`GEAR_REVERSE`] and [`GEAR_NEUTRAL`].
    pub gear: u8,
    /// -1 = full left, 1 = full right.
    pub steer: f32,
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        // `Frame::parse` has already matched the length against a known layout.
        let out = self.buf[self.at..self.at + N].try_into().expect("slice length is N");
        self.at += N;
        out
    }
    fn f32(&mut self) -> f32 {
        let v = f32::from_le_bytes(self.take());
        // The game occasionally emits NaN while loading; it must never reach
        // the controller, where it would poison every filter it touches.
        if v.is_finite() { v } else { 0.0 }
    }
    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.take())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take())
    }
    fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }
    fn vec3(&mut self) -> [f32; 3] {
        [self.f32(), self.f32(), self.f32()]
    }
    fn wheels(&mut self) -> Wheels<f32> {
        Wheels { fl: self.f32(), fr: self.f32(), rl: self.f32(), rr: self.f32() }
    }
    fn wheels_i32(&mut self) -> Wheels<i32> {
        Wheels { fl: self.i32(), fr: self.i32(), rl: self.i32(), rr: self.i32() }
    }
    fn pedal(&mut self) -> f32 {
        f32::from(self.u8()) / 255.0
    }
}

impl Frame {
    /// Length of the packet [`Frame::encode_horizon`] produces.
    pub const HORIZON_LEN: usize = 324;

    /// `true` when `gear` names a forward gear.
    pub fn in_forward_gear(&self) -> bool {
        self.gear != GEAR_REVERSE && self.gear != GEAR_NEUTRAL
    }

    pub fn parse(buf: &[u8]) -> Result<Self, ParseError> {
        let layout = Layout::from_len(buf.len()).ok_or(ParseError::UnknownLength(buf.len()))?;
        let dash = layout.dash_offset().ok_or(ParseError::SledOnly)?;
        let mut r = Reader { buf, at: 0 };

        let mut f = Frame {
            is_race_on: r.i32() != 0,
            timestamp_ms: r.u32(),
            engine_max_rpm: r.f32(),
            engine_idle_rpm: r.f32(),
            engine_rpm: r.f32(),
            acceleration: r.vec3(),
            velocity: r.vec3(),
            angular_velocity: r.vec3(),
            yaw: r.f32(),
            pitch: r.f32(),
            roll: r.f32(),
            suspension_travel: r.wheels(),
            tire_slip_ratio: r.wheels(),
            wheel_speed: r.wheels(),
            rumble_strip: r.wheels_i32(),
            puddle_depth: r.wheels(),
            surface_rumble: r.wheels(),
            tire_slip_angle: r.wheels(),
            tire_combined_slip: r.wheels(),
            suspension_travel_m: r.wheels(),
            car_ordinal: r.i32(),
            car_class: r.i32(),
            performance_index: r.i32(),
            drivetrain: Drivetrain::from_raw(r.i32()),
            cylinders: r.i32(),
            ..Frame::default()
        };
        if layout == Layout::Horizon {
            f.car_group = r.i32();
            f.smashable_vel_diff = r.f32();
            f.smashable_mass = r.f32();
        }
        debug_assert_eq!(r.at, dash);

        f.position = r.vec3();
        f.speed = r.f32();
        f.power = r.f32();
        f.torque = r.f32();
        f.tire_temp = r.wheels();
        f.boost = r.f32();
        f.fuel = r.f32();
        f.distance = r.f32();
        f.best_lap = r.f32();
        f.last_lap = r.f32();
        f.current_lap = r.f32();
        f.race_time = r.f32();
        f.lap = r.u16();
        f.race_position = r.u8();
        f.throttle = r.pedal();
        f.brake = r.pedal();
        f.clutch = r.pedal();
        f.handbrake = r.pedal();
        f.gear = r.u8();
        f.steer = (f32::from(r.u8() as i8) / 127.0).max(-1.0);
        Ok(f)
    }

    /// Encodes the frame as a Forza Horizon packet. Used by the simulator and
    /// by tests, so the whole pipeline can run without the game.
    pub fn encode_horizon(&self) -> [u8; Self::HORIZON_LEN] {
        let mut w = Writer { buf: [0; Self::HORIZON_LEN], at: 0 };
        w.i32(i32::from(self.is_race_on));
        w.put(&self.timestamp_ms.to_le_bytes());
        w.f32s(&[self.engine_max_rpm, self.engine_idle_rpm, self.engine_rpm]);
        w.f32s(&self.acceleration);
        w.f32s(&self.velocity);
        w.f32s(&self.angular_velocity);
        w.f32s(&[self.yaw, self.pitch, self.roll]);
        w.f32s(&self.suspension_travel.as_array());
        w.f32s(&self.tire_slip_ratio.as_array());
        w.f32s(&self.wheel_speed.as_array());
        for v in self.rumble_strip.as_array() {
            w.i32(v);
        }
        w.f32s(&self.puddle_depth.as_array());
        w.f32s(&self.surface_rumble.as_array());
        w.f32s(&self.tire_slip_angle.as_array());
        w.f32s(&self.tire_combined_slip.as_array());
        w.f32s(&self.suspension_travel_m.as_array());
        for v in [
            self.car_ordinal,
            self.car_class,
            self.performance_index,
            self.drivetrain.to_raw(),
            self.cylinders,
            self.car_group,
        ] {
            w.i32(v);
        }
        w.f32s(&[self.smashable_vel_diff, self.smashable_mass]);
        w.f32s(&self.position);
        w.f32s(&[self.speed, self.power, self.torque]);
        w.f32s(&self.tire_temp.as_array());
        w.f32s(&[
            self.boost,
            self.fuel,
            self.distance,
            self.best_lap,
            self.last_lap,
            self.current_lap,
            self.race_time,
        ]);
        w.put(&self.lap.to_le_bytes());
        w.put(&[self.race_position]);
        for p in [self.throttle, self.brake, self.clutch, self.handbrake] {
            w.put(&[(p.clamp(0.0, 1.0) * 255.0).round() as u8]);
        }
        w.put(&[self.gear, ((self.steer.clamp(-1.0, 1.0) * 127.0).round() as i8) as u8]);
        w.buf
    }
}

struct Writer {
    buf: [u8; Frame::HORIZON_LEN],
    at: usize,
}

impl Writer {
    fn put(&mut self, b: &[u8]) {
        self.buf[self.at..self.at + b.len()].copy_from_slice(b);
        self.at += b.len();
    }
    fn i32(&mut self, v: i32) {
        self.put(&v.to_le_bytes());
    }
    fn f32s(&mut self, vs: &[f32]) {
        for v in vs {
            self.put(&v.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_f32(b: &mut [u8], at: usize, v: f32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// Offsets written out by hand from the published layout, so that an error
    /// shared by `parse` and `encode_horizon` cannot cancel itself out.
    #[test]
    fn horizon_offsets_match_the_published_layout() {
        let mut b = [0u8; 324];
        b[0] = 1;
        put_f32(&mut b, 8, 8500.0);
        put_f32(&mut b, 12, 900.0);
        put_f32(&mut b, 16, 4321.0);
        put_f32(&mut b, 28, 3.5); // acceleration z
        put_f32(&mut b, 60, 0.1); // pitch
        put_f32(&mut b, 100, 77.0); // wheel speed FL
        b[212..216].copy_from_slice(&2042i32.to_le_bytes());
        b[224..228].copy_from_slice(&2i32.to_le_bytes());
        b[228..232].copy_from_slice(&8i32.to_le_bytes());
        put_f32(&mut b, 256, 42.0);
        put_f32(&mut b, 260, 250_000.0);
        put_f32(&mut b, 264, 555.0);
        put_f32(&mut b, 284, 14.5);
        b[315] = 255;
        b[316] = 51;
        b[319] = 4;
        b[320] = (-127i8) as u8;

        let f = Frame::parse(&b).unwrap();
        assert!(f.is_race_on);
        assert_eq!((f.engine_max_rpm, f.engine_idle_rpm, f.engine_rpm), (8500.0, 900.0, 4321.0));
        assert_eq!(f.acceleration[2], 3.5);
        assert_eq!(f.pitch, 0.1);
        assert_eq!(f.wheel_speed.fl, 77.0);
        assert_eq!((f.car_ordinal, f.drivetrain, f.cylinders), (2042, Drivetrain::Awd, 8));
        assert_eq!((f.speed, f.power, f.torque, f.boost), (42.0, 250_000.0, 555.0, 14.5));
        assert_eq!((f.throttle, f.brake, f.gear, f.steer), (1.0, 0.2, 4, -1.0));
    }

    #[test]
    fn motorsport_dash_has_no_gap_after_the_sled() {
        for len in [311, 331] {
            let mut b = vec![0u8; len];
            put_f32(&mut b, 244, 12.5);
            b[307] = 3;
            let f = Frame::parse(&b).unwrap();
            assert_eq!((f.speed, f.gear), (12.5, 3));
        }
    }

    #[test]
    fn encode_then_parse_is_lossless() {
        let f = Frame {
            is_race_on: true,
            timestamp_ms: 123_456,
            engine_rpm: 5000.0,
            pitch: -0.2,
            drivetrain: Drivetrain::Fwd,
            car_group: 11,
            smashable_mass: 9.0,
            tire_temp: Wheels { fl: 1.0, fr: 2.0, rl: 3.0, rr: 4.0 },
            race_time: 9.5,
            lap: 3,
            race_position: 7,
            throttle: 1.0,
            clutch: 1.0,
            gear: 6,
            steer: 1.0,
            ..Frame::default()
        };
        assert_eq!(Frame::parse(&f.encode_horizon()), Ok(f));
    }

    #[test]
    fn rejects_foreign_datagrams() {
        assert_eq!(Frame::parse(&[0; 232]), Err(ParseError::SledOnly));
        for len in [0, 1, 231, 233, 312, 325, 1500] {
            assert_eq!(Frame::parse(&vec![0; len]), Err(ParseError::UnknownLength(len)));
        }
    }

    #[test]
    fn non_finite_values_become_zero() {
        let mut b = [0u8; 324];
        put_f32(&mut b, 16, f32::NAN);
        put_f32(&mut b, 256, f32::INFINITY);
        let f = Frame::parse(&b).unwrap();
        assert_eq!((f.engine_rpm, f.speed), (0.0, 0.0));
    }
}
