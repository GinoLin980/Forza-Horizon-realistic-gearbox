//! Every word the user reads, in both languages.
//!
//! `Words` holds what never changes. Whatever contains a number, a name or a
//! reason is a method of [`Lang`].

use fhrg_runtime::{
    BackendKind, DriveMode, Drivetrain, EngineKind, Finding, FindingKind, Fix, FixError,
    ForeignSender, ForwardError, Gate, GearboxChoice, GearboxKind, Health, KeySlot, Language,
    LinkState, NoticeKind, OutputError, PadButton, PortProblem, ProcessInfo, REFLECT_IP, Reason,
    ReflectError, Snapshot, Title,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Zh,
}

impl Lang {
    pub fn of(choice: Language) -> Self {
        match choice {
            Language::English => Self::En,
            Language::TraditionalChinese => Self::Zh,
            Language::System => {
                let system = sys_locale::get_locale().unwrap_or_default();
                if system.to_lowercase().starts_with("zh") { Self::Zh } else { Self::En }
            }
        }
    }

    pub fn words(self) -> &'static Words {
        match self {
            Self::En => &EN,
            Self::Zh => &ZH,
        }
    }

    fn pick<T>(self, en: T, zh: T) -> T {
        match self {
            Self::En => en,
            Self::Zh => zh,
        }
    }
}

macro_rules! words {
    ($($name:ident: $en:literal, $zh:literal;)*) => {
        #[derive(Debug)]
        pub struct Words { $(pub $name: &'static str,)* }
        static EN: Words = Words { $($name: $en,)* };
        static ZH: Words = Words { $($name: $zh,)* };
        #[cfg(test)]
        static ALL: &[(&str, &str, &str)] = &[$((stringify!($name), $en, $zh),)*];
    };
}

words! {
    app_name: "Realistic Gearbox", "擬真變速箱";
    // Pages
    drive: "Drive", "行車";
    shift_points: "Shift points", "換檔點";
    engine: "Engine", "引擎";
    connection: "Connection", "連線";
    shift_output: "Shift output", "換檔輸出";
    simulator: "Simulator", "模擬器";
    settings: "Settings", "設定";

    // Shell
    shift_for_me: "Shift for me", "自動換檔";
    only_watching: "Only watching", "僅觀察，不換檔";
    open_output: "Open shift output", "前往換檔輸出";
    open_connection: "Open connection", "前往連線頁";
    dismiss: "Dismiss", "關閉";
    end_simulation: "End simulation", "結束模擬";
    download: "Download", "下載";

    // Drive
    throttle: "Throttle", "油門";
    brake: "Brake", "煞車";
    driving_style: "Driving style", "駕駛風格";
    calm: "Calm", "平順";
    sporty: "Sporty", "積極";
    recent_shifts: "Recent shifts", "最近換檔";
    no_shifts: "Gear changes appear here as you drive.", "開始行駛後，換檔紀錄會顯示在這裡。";
    by_hand: "By hand", "手動";
    limiter: "Limiter", "斷油轉速";
    gear_chart: "Engine speed in every gear", "各檔位的引擎轉速";
    gear_chart_empty: "Drive a few metres. Each gear appears here once it has been measured.",
        "行駛一小段路後，測得的每個檔位都會畫在這裡。";
    legend_plan: "Shift plan at this throttle", "目前油門下的換檔計畫";
    legend_gear: "Gears, dashed until measured", "各檔位，虛線表示尚未測得";
    legend_now: "Now", "目前";

    welcome: "Connect the game", "連接遊戲";
    welcome_open: "In Forza Horizon, open Settings, then HUD and gameplay, and scroll to the bottom.",
        "在 Forza Horizon 中開啟「設定 > HUD 與遊戲玩法」，捲動到最下方。";
    welcome_enter: "Enter these values.", "輸入以下數值。";
    welcome_manual: "In the difficulty settings, set the transmission to Manual. Then drive a few metres, and this page shows your car.",
        "在難度設定中將變速箱設為「手動」，然後行駛一小段路，這個頁面就會顯示你的車。";
    welcome_trouble: "Nothing arrives?", "收不到資料？";
    try_simulator: "Try the simulator", "試用模擬器";

    // Shift points
    map_title: "When it shifts", "何時換檔";
    map_empty: "Drive through at least two gears to see when the car will shift.",
        "至少使用過兩個檔位後，才能顯示換檔時機。";
    legend_up: "Upshift", "升檔";
    legend_down: "Downshift", "降檔";
    driving_mode: "Driving mode", "駕駛模式";
    gearbox: "Gearbox", "變速箱";
    gearbox_help: "Sets how eagerly gears are changed and whether some are skipped.",
        "決定換檔的積極程度，以及是否允許跳檔。";
    shift_bias: "Shift earlier or later", "提早或延後換檔";
    earlier: "Earlier", "提早";
    later: "Later", "延後";
    manual_hold: "Respect my own shifts for", "手動換檔後維持";
    hold_corners: "Keep the gear in corners", "過彎時不換檔";
    engine_braking: "Use engine braking downhill", "下坡時使用引擎煞車";
    relearn: "Learn this car again", "重新學習這輛車";
    relearn_help: "Use this after changing the engine or the gearing, if the shifts feel wrong.",
        "更換引擎或齒比後，若換檔感覺不對，可以重新學習。";

    // Engine
    torque: "Torque", "扭力";
    power: "Power", "馬力";
    assumed: "Assumed", "推估";
    measured: "Measured", "實測";
    engine_empty: "Accelerate at full throttle once and the curves are measured on the way.",
        "全油門加速一次，就會在途中測得曲線。";
    idle: "Idle", "怠速";
    peak_power: "Peak power", "最大馬力";
    mass: "Estimated weight", "估計車重";
    response: "Shift response", "換檔反應時間";
    kind: "Type", "類型";
    curve_measured: "Curve measured", "曲線完成度";
    gear: "Gear", "檔位";
    not_measured: "Not measured yet", "尚未測得";
    estimated: "Estimated", "推估";

    // Connection
    in_the_game: "Enter this in the game", "在遊戲中輸入";
    in_the_game_where: "Settings, HUD and gameplay, at the very bottom.",
        "設定 > HUD 與遊戲玩法，頁面最下方。";
    data_out: "Data Out", "資料輸出";
    on: "On", "開啟";
    ip_address: "Data Out IP address", "資料輸出 IP 位址";
    ip_port: "Data Out IP port", "資料輸出 IP 連接埠";
    also_xbox: "From an Xbox or another PC, use this address instead:",
        "若遊戲在 Xbox 或另一台電腦上，請改用這個位址：";
    findings: "Diagnosis", "診斷";
    check_again: "Check again", "重新檢查";
    port: "Port", "連接埠";
    port_help: "Must be the same here and in the game. Avoid 5200 to 5300, the game uses those itself.",
        "此處與遊戲內必須相同。請避開 5200 到 5300，遊戲本身會使用。";
    apply: "Apply", "套用";
    forward: "Forward to other programs", "轉送給其他程式";
    forward_help: "The game sends to one program only. Enter addresses like 127.0.0.1:9999, separated by spaces, and they get a copy.",
        "遊戲只能送給一個程式。輸入 127.0.0.1:9999 這類位址並以空格分隔，它們就會收到副本。";
    invalid_port: "Enter a number from 1024 to 49151, except 5200 to 5300.",
        "請輸入 1024 到 49151 之間的數字，5200 到 5300 除外。";
    invalid_targets: "Write each address as IP:port, for example 127.0.0.1:9999.",
        "每個位址請寫成 IP:連接埠，例如 127.0.0.1:9999。";
    recording: "Recording", "錄製";
    recording_help: "Saves the raw telemetry. Attach the file to a bug report and the problem can be replayed.",
        "儲存原始遙測資料。回報問題時附上檔案，就能重現當時的狀況。";
    record: "Start recording", "開始錄製";
    stop_recording: "Stop recording", "停止錄製";
    reflecting: "The reflect helper is returning packets to this PC.",
        "反射工具正在將封包送回這台電腦。";
    stop: "Stop", "停止";

    // Output
    how_to_shift: "How shifts reach the game", "如何將換檔送進遊戲";
    keyboard: "Keyboard", "鍵盤";
    keyboard_help: "Works everywhere and needs nothing else. On a wheel or gamepad, force feedback can cut out for a moment with every shift, because the game switches to the keyboard as its active device.",
        "隨處可用，不需要安裝任何東西。但使用方向盤或手把時，每次換檔都可能短暫失去力回饋，因為遊戲會將鍵盤當成目前的輸入裝置。";
    vjoy: "Virtual joystick", "虛擬搖桿";
    vjoy_help: "For steering wheels. Shifts arrive as joystick buttons, which is meant to keep force feedback alive. Experimental: it needs the vJoy driver, and your wheel has to stay device 1.",
        "適合方向盤。換檔以搖桿按鈕送出，用意是維持力回饋不中斷。此為實驗功能：需要 vJoy 驅動程式，且方向盤必須維持為裝置 1。";
    proxy: "Virtual gamepad", "虛擬手把";
    proxy_help: "For Xbox gamepads. The game sees a copy of your pad with the shifts mixed in, which is meant to keep rumble on. Experimental: it needs ViGEmBus and HidHide, and the triggers lose their own vibration.",
        "適合 Xbox 手把。遊戲看到的是混入換檔訊號的手把副本，用意是維持震動不中斷。此為實驗功能：需要 ViGEmBus 與 HidHide，且扳機將失去獨立震動。";
    get_vjoy: "Get vJoy", "取得 vJoy";
    get_vigem: "Get ViGEmBus", "取得 ViGEmBus";
    get_hidhide: "Get HidHide", "取得 HidHide";
    shift_up: "Shift up", "升檔";
    shift_down: "Shift down", "降檔";
    press_a_key: "Press a key", "請按下按鍵";
    keys_help: "Must match the keys for shifting in the game. Set the game's transmission to Manual, not to Manual with clutch.",
        "必須與遊戲內的換檔按鍵相同。遊戲的變速箱請設為「手動」，而非「手動（含離合器）」。";
    pad_help: "Must match the buttons for shifting in the game. B and X are its default.",
        "必須與遊戲內的換檔按鈕相同。遊戲預設為 B 與 X。";
    hold_time: "Hold the button for", "按住時間";
    test: "Test", "測試";
    test_help: "Press a button, then switch to the game within three seconds. The game must be in front.",
        "按下按鈕後，三秒內切換到遊戲。遊戲必須在最前方。";
    bind_help: "To bind it, open the controls in the game, choose the action, and use the test buttons. They press three seconds later.",
        "要綁定時，請在遊戲的控制設定中選擇動作，再使用測試按鈕，三秒後會自動按下。";
    device: "Device", "裝置";
    buttons: "Buttons", "按鈕";
    layout_sequential: "Up and down", "升檔與降檔";
    layout_direct: "One button per gear", "每個檔位一個按鈕";
    clear_rumble: "Stop rumble that hangs after a shift", "停止換檔後殘留的震動";
    state: "State", "狀態";

    // Simulator
    sim_intro: "Tries the shift logic without the game. Your settings apply, and nothing is sent to the game or saved.",
        "不開遊戲也能試驗換檔邏輯。會套用你的設定，但不會送出按鍵，也不會儲存。";
    vehicle: "Vehicle", "車輛";
    scenario: "Situation", "情境";
    start: "Start", "開始";
    sim_ends: "Starting the game ends the simulation.", "啟動遊戲後，模擬會自動結束。";

    // Settings
    language: "Language", "語言";
    system: "System", "系統";
    units: "Units", "單位";
    metric: "Metric", "公制";
    imperial: "Imperial", "英制";
    always_on_top: "Keep the window on top of others", "視窗保持在最上層";
    updates: "Look for a new version at every start", "每次啟動時檢查新版本";
    check_now: "Check now", "立即檢查";
    hotkeys: "Keys while driving", "行車時的按鍵";
    hotkeys_help: "They only work while the game is in front.", "只有遊戲在最前方時才有效。";
    toggle: "Shift for me, on and off", "開關自動換檔";
    none: "None", "無";
    remove: "Remove", "移除";
    game_exe: "Program to accept as the game", "視為遊戲的程式";
    game_exe_help: "Only needed if the game is running but not found. Enter the file name from the Task Manager.",
        "只有遊戲執行中卻找不到時才需要。請輸入工作管理員中的檔案名稱。";
    about: "About", "關於";
    report_problem: "Report a problem", "回報問題";
    license: "Free software under the GPL 3.0. Not affiliated with Microsoft, Playground Games or Turn 10.",
        "以 GPL 3.0 授權的自由軟體。與 Microsoft、Playground Games 或 Turn 10 無關。";
}

impl Lang {
    pub fn mode(self, mode: DriveMode) -> &'static str {
        match mode {
            DriveMode::Normal => self.pick("Normal", "一般"),
            DriveMode::Sport => self.pick("Sport", "運動"),
            DriveMode::Eco => self.pick("Eco", "節能"),
            DriveMode::Manual => self.pick("Manual", "手動"),
        }
    }

    pub fn mode_help(self, mode: DriveMode) -> &'static str {
        match mode {
            DriveMode::Normal => self.pick(
                "Follows how you drive: early shifts when you cruise, late ones when you push.",
                "依你的開法調整：巡航時提早升檔，激烈駕駛時延後升檔。",
            ),
            DriveMode::Sport => self.pick(
                "Keeps the engine where it is strong and shifts down early for corners.",
                "讓引擎維持在有力的轉速，並在入彎前提早降檔。",
            ),
            DriveMode::Eco => self.pick(
                "Keeps the revs as low as the engine can take, until you really need power.",
                "在引擎能承受的範圍內盡量保持低轉速，直到真正需要馬力。",
            ),
            DriveMode::Manual => self.pick(
                "Never shifts, but keeps learning the car.",
                "不會自動換檔，但會持續學習車輛特性。",
            ),
        }
    }

    pub fn at_throttle(self, pedal: f32) -> String {
        let percent = pedal * 100.0;
        self.pick(format!("At {percent:.0} % throttle"), format!("油門 {percent:.0}% 時"))
    }

    pub fn key_slot(self, slot: KeySlot) -> &'static str {
        match slot {
            KeySlot::ShiftUp => self.words().shift_up,
            KeySlot::ShiftDown => self.words().shift_down,
            KeySlot::Toggle => self.words().toggle,
            KeySlot::Mode(mode) => self.mode(mode),
        }
    }

    pub fn gearbox_kind(self, kind: GearboxKind) -> &'static str {
        match kind {
            GearboxKind::TorqueConverter => self.pick("Automatic", "自排"),
            GearboxKind::DualClutch => self.pick("Dual clutch", "雙離合器"),
            GearboxKind::Sequential => self.pick("Sequential", "序列式"),
            GearboxKind::HeavyTruck => self.pick("Heavy truck", "重型卡車"),
        }
    }

    pub fn gearbox_choice(self, choice: GearboxChoice) -> &'static str {
        match choice {
            GearboxChoice::Auto => self.pick("Suits the car", "依車輛選擇"),
            GearboxChoice::Fixed(kind) => self.gearbox_kind(kind),
        }
    }

    pub fn engine_kind(self, kind: EngineKind) -> &'static str {
        match kind {
            EngineKind::NaturallyAspirated => self.pick("Naturally aspirated", "自然進氣"),
            EngineKind::Turbo => self.pick("Turbocharged", "渦輪增壓"),
            EngineKind::LowRev => self.pick("Low-revving", "低轉速大扭力"),
            EngineKind::HeavyDiesel => self.pick("Heavy diesel", "重型柴油"),
            EngineKind::Electric => self.pick("Electric", "電動"),
        }
    }

    /// Short, for a list of shifts.
    pub fn reason(self, reason: Reason) -> &'static str {
        match reason {
            Reason::Steady => self.pick("No reason to shift", "檔位適當"),
            Reason::Economy => self.pick("Lower revs are enough", "低轉速已足夠"),
            Reason::MorePowerAbove => self.pick("More power in the next gear", "下一檔馬力更大"),
            Reason::Limiter => self.pick("Near the limiter", "接近斷油轉速"),
            Reason::Kickdown => self.pick("More power needed", "需要更大馬力"),
            Reason::Lugging => self.pick("Revs too low", "轉速過低"),
            Reason::Braking => self.pick("Slowing down", "減速中"),
            Reason::Descent => self.pick("Engine braking downhill", "下坡引擎煞車"),
            Reason::Launch => self.pick("Ready to pull away", "準備起步"),
            Reason::Cornering => self.pick("Cornering", "過彎中"),
            Reason::Coasting => self.pick("Off the throttle", "放開油門"),
            Reason::WheelSlip => self.pick("Wheels spinning", "輪胎打滑"),
            Reason::Airborne => self.pick("In the air", "騰空中"),
            Reason::Handbrake => self.pick("Handbrake", "手煞車"),
            Reason::Settling => self.pick("Just shifted", "剛換檔"),
            Reason::ManualHold => self.pick("You shifted by hand", "你剛手動換檔"),
        }
    }

    /// What the gearbox is up to, as a sentence.
    pub fn thought(self, gear: u8, target: u8, reason: Reason) -> String {
        let why = self.reason(reason);
        if reason.is_hold() {
            match self {
                Self::En => format!("Staying in {gear}. {why}."),
                Self::Zh => format!("維持 {gear} 檔：{why}"),
            }
        } else if target != gear {
            match self {
                Self::En => format!("Going to {target}. {why}."),
                Self::Zh => format!("換至 {target} 檔：{why}"),
            }
        } else {
            why.to_owned()
        }
    }

    pub fn link(self, s: &Snapshot) -> String {
        let port = s.link.port;
        match &s.link.state {
            LinkState::Waiting => {
                self.pick(format!("Waiting on port {port}"), format!("等待連接埠 {port} 的資料"))
            }
            LinkState::Live => {
                let rate = s.link.rate.round();
                self.pick(
                    format!("Receiving, {rate} per second"),
                    format!("接收中，每秒 {rate} 筆"),
                )
            }
            LinkState::NotDriving => self.pick("In a menu", "在選單中").to_owned(),
            LinkState::Silent => self.pick("The game is paused", "遊戲已暫停").to_owned(),
            LinkState::WrongFormat(_) => self.pick("Wrong data format", "資料格式不符").to_owned(),
            LinkState::PortError(_) => self
                .pick(format!("Port {port} is not available"), format!("連接埠 {port} 無法使用")),
            LinkState::Demo => self.pick("Simulation", "模擬中").to_owned(),
        }
    }

    pub fn gate(self, gate: Gate) -> Option<&'static str> {
        Some(match gate {
            Gate::Open => return None,
            Gate::GameNotRunning => self.pick("The game is not running", "遊戲未執行"),
            Gate::NotForeground => {
                self.pick("Paused while another window is in front", "其他視窗在前方，暫停換檔")
            }
            Gate::NeedsElevation => {
                self.pick("The game runs as administrator", "遊戲以系統管理員身分執行")
            }
        })
    }

    pub fn health(self, health: &Health) -> String {
        match health {
            Health::Starting => self.pick("Starting", "啟動中").into(),
            Health::Ready => self.pick("Ready", "就緒").into(),
            Health::DriverMissing => self.pick("Driver not installed", "尚未安裝驅動程式").into(),
            Health::DeviceMissing => self.pick("Device not found", "找不到裝置").into(),
            Health::PadVisible { .. } => self
                .pick("Works, but the game sees two gamepads", "可用，但遊戲會看到兩個手把")
                .into(),
            Health::DeviceBusy { owner } => {
                let who = self.process(owner.as_ref());
                self.pick(format!("In use by {who}"), format!("{who}正在使用"))
            }
            Health::NotEnoughButtons { have, need } => self.pick(
                format!("The device has {have} buttons and needs {need}"),
                format!("裝置有 {have} 個按鈕，需要 {need} 個"),
            ),
            Health::Unsupported => {
                self.pick("Only available on Windows", "僅適用於 Windows").into()
            }
            Health::Error(e) => e.clone(),
        }
    }

    /// What to do about it.
    pub fn health_help(self, health: &Health, kind: BackendKind) -> Option<&'static str> {
        let is_pad = kind == BackendKind::GamepadProxy;
        Some(match health {
            Health::DriverMissing if is_pad => self.pick(
                "Install ViGEmBus, and HidHide so that the game sees one gamepad only. Restart the PC afterwards.",
                "請安裝 ViGEmBus，並安裝 HidHide 讓遊戲只看到一個手把，完成後重新啟動電腦。",
            ),
            Health::DriverMissing => self.pick(
                "Install vJoy and restart the PC.",
                "請安裝 vJoy 並重新啟動電腦。",
            ),
            Health::DeviceMissing if is_pad => {
                self.pick("Connect an Xbox gamepad, or switch it on.", "請連接或開啟 Xbox 手把。")
            }
            Health::DeviceMissing => self.pick(
                "Switch this device on in Configure vJoy, or choose another one.",
                "請在 Configure vJoy 中啟用這個裝置，或選擇其他裝置。",
            ),
            Health::DeviceBusy { .. } => self.pick(
                "Close that program, or choose another device.",
                "請關閉該程式，或選擇其他裝置。",
            ),
            Health::NotEnoughButtons { .. } => self.pick(
                "Give the device more buttons in Configure vJoy.",
                "請在 Configure vJoy 中增加這個裝置的按鈕數。",
            ),
            Health::PadVisible { installed: false } => self.pick(
                "The game may listen to both and act twice on every button. HidHide hides the real one. Restart the PC after installing it.",
                "遊戲可能同時接收兩者，使每個按鈕作用兩次。HidHide 可以隱藏實體手把，安裝後請重新啟動電腦。",
            ),
            Health::PadVisible { installed: true } => self.pick(
                "The game may listen to both and act twice on every button. HidHide does not answer: close its configuration window. If the game ran already, reconnect the gamepad.",
                "遊戲可能同時接收兩者，使每個按鈕作用兩次。HidHide 沒有回應：請關閉它的設定視窗。若遊戲已在執行，請重新連接手把。",
            ),
            Health::Starting | Health::Ready | Health::Unsupported | Health::Error(_) => {
                return None;
            }
        })
    }

    pub fn pad_button(self, button: PadButton) -> &'static str {
        match button {
            PadButton::A => "A",
            PadButton::B => "B",
            PadButton::X => "X",
            PadButton::Y => "Y",
            PadButton::LeftBumper => self.pick("Left bumper", "左肩鍵"),
            PadButton::RightBumper => self.pick("Right bumper", "右肩鍵"),
            PadButton::LeftStick => self.pick("Left stick", "左搖桿"),
            PadButton::RightStick => self.pick("Right stick", "右搖桿"),
            PadButton::DpadUp => self.pick("D-pad up", "方向鍵上"),
            PadButton::DpadDown => self.pick("D-pad down", "方向鍵下"),
            PadButton::DpadLeft => self.pick("D-pad left", "方向鍵左"),
            PadButton::DpadRight => self.pick("D-pad right", "方向鍵右"),
            PadButton::Menu => self.pick("Menu", "功能表"),
            PadButton::View => self.pick("View", "檢視"),
        }
    }

    pub fn forward_error(self, e: &ForwardError) -> String {
        match e {
            ForwardError::OurOwnAddress(addr) => self.pick(
                format!(
                    "This program listens on {addr} itself. Use the port of the other program."
                ),
                format!("{addr} 是本程式自己的位址，請改用另一個程式的連接埠。"),
            ),
            ForwardError::BadTarget(addr) => self.pick(
                format!("Nothing can be sent to {addr}. Use the port of the other program."),
                format!("無法傳送到 {addr}，請改用另一個程式的連接埠。"),
            ),
            ForwardError::System(e) => self
                .pick(format!("Windows refuses to forward: {e}"), format!("Windows 拒絕轉送：{e}")),
        }
    }

    fn output_error(self, e: &OutputError) -> String {
        match e {
            OutputError::NotReady(health) => self.health(health),
            OutputError::NoSuchGear(gear) => self.pick(
                format!("no button is assigned to gear {gear}"),
                format!("{gear} 檔沒有對應的按鈕"),
            ),
            OutputError::System(e) => e.clone(),
        }
    }

    fn process(self, p: Option<&ProcessInfo>) -> String {
        match p {
            Some(p) if !p.name.is_empty() => self.pick(
                format!("{} (process {})", p.name, p.pid),
                format!("{}（PID {}）", p.name, p.pid),
            ),
            Some(p) => self.pick(format!("process {}", p.pid), format!("PID {}", p.pid)),
            None => self.pick("another program", "其他程式").into(),
        }
    }

    pub fn title(self, title: Title) -> &'static str {
        match title {
            Title::Fh4 => "Forza Horizon 4",
            Title::Fh5 => "Forza Horizon 5",
            Title::Fh6 => "Forza Horizon 6",
        }
    }

    fn port_problem(self, p: PortProblem) -> &'static str {
        match p {
            PortProblem::Reserved => self
                .pick("The game uses ports 5200 to 5300 itself.", "5200 到 5300 由遊戲本身使用。"),
            PortProblem::Privileged => {
                self.pick("Ports below 1024 belong to the system.", "1024 以下保留給系統。")
            }
            PortProblem::Ephemeral => self.pick(
                "Windows hands out ports from 49152 to any program.",
                "49152 以上由 Windows 隨機分配。",
            ),
        }
    }

    /// Headline and explanation.
    pub fn finding(self, f: &Finding) -> (String, String) {
        use FindingKind as K;
        let p = |en: (&str, &str), zh: (&str, &str)| {
            let (a, b) = self.pick(en, zh);
            (a.to_owned(), b.to_owned())
        };
        match &f.kind {
            K::PortUnusable(problem) => (
                self.pick("This port cannot be used", "無法使用這個連接埠").into(),
                self.port_problem(*problem).into(),
            ),
            K::PortInUse { owner } => {
                let who = self.process(owner.as_ref());
                self.pick(
                    ("The port is taken".into(), format!("It is used by {who}. Close it, or use another port here and in the game. That program can also get a copy, see forwarding below.")),
                    ("連接埠已被占用".into(), format!("{who}正在使用。請關閉它，或在此處與遊戲內改用其他連接埠。也可以透過下方的轉送功能讓該程式取得副本。")),
                )
            }
            K::PortForbidden { excluded_range: true, .. } => p(
                ("Windows keeps this port for itself", "Hyper-V, WSL or Docker have reserved it. Use another port here and in the game."),
                ("Windows 保留了這個連接埠", "Hyper-V、WSL 或 Docker 已將其保留。請在此處與遊戲內改用其他連接埠。"),
            ),
            K::PortForbidden { owner, .. } => {
                let who = self.process(owner.as_ref());
                self.pick(
                    ("The port cannot be shared".into(), format!("Access was denied, probably because of {who}. Use another port here and in the game.")),
                    ("連接埠無法共用".into(), format!("存取遭拒，可能是因為{who}。請在此處與遊戲內改用其他連接埠。")),
                )
            }
            K::BindFailed(e) => {
                (self.pick("Cannot listen on this port", "無法監聽這個連接埠").into(), e.clone())
            }
            K::PortShared { owners } => {
                let who = owners.iter().map(|o| self.process(Some(o))).collect::<Vec<_>>();
                let who = who.join(self.pick(", ", "、"));
                self.pick(
                    ("Another program listens on the same port".into(), format!("{who} may receive the packets instead. Close it, or use another port and forward a copy to it.")),
                    ("另一個程式也在監聽同一個連接埠".into(), format!("封包可能被{who}收走。請關閉它，或改用其他連接埠並將副本轉送給它。")),
                )
            }
            K::SelfTestFailed => p(
                ("Packets on this PC do not get through", "A test packet did not arrive. Security software may be blocking this program, or another program has taken over the port."),
                ("本機封包無法送達", "測試封包沒有收到。可能是防毒軟體封鎖了本程式，或連接埠被其他程式接管。"),
            ),
            K::Receiving => p(
                ("Telemetry arrives", "Everything works as it should."),
                ("已收到遙測資料", "一切正常。"),
            ),
            K::NotDriving => p(
                ("Connected", "The game is in a menu or loading. Shifting resumes when you drive."),
                ("已連線", "遊戲在選單或載入中，開始行駛後就會恢復換檔。"),
            ),
            K::StreamPaused => p(
                ("Nothing arrives at the moment", "That is normal in menus, while paused, or while the game is not in front."),
                ("目前沒有收到資料", "在選單、暫停中，或遊戲不在最前方時，這是正常的。"),
            ),
            K::WrongFormat { size, sender } => match sender {
                ForeignSender::MotorsportSled => p(
                    ("Forza Motorsport sends too little", "Its packet format is set to Sled, which lacks the gear and the pedals. This program is made for Forza Horizon."),
                    ("Forza Motorsport 傳送的資料不足", "它的封包格式設為 Sled，不含檔位與踏板資料。本程式是為 Forza Horizon 設計的。"),
                ),
                ForeignSender::MotorsportDash => p(
                    ("This is Forza Motorsport", "Its telemetry can be read, but this program is made for Forza Horizon."),
                    ("這是 Forza Motorsport", "可以讀取它的遙測資料，但本程式是為 Forza Horizon 設計的。"),
                ),
                ForeignSender::Unknown => self.pick(
                    ("Something else sends to this port".into(), format!("Packets of {size} bytes arrive, which is not Forza telemetry. Another port avoids the mix-up.")),
                    ("有其他程式送資料到這個連接埠".into(), format!("收到 {size} 位元組的封包，並非 Forza 遙測資料。改用其他連接埠可避免混淆。")),
                ),
            },
            K::GameNotRunning => p(
                ("The game is not running here", "Start Forza Horizon. If you play on an Xbox or another PC, enter this PC's address there."),
                ("遊戲未在這台電腦上執行", "請啟動 Forza Horizon。若在 Xbox 或另一台電腦上遊玩，請在那裡輸入這台電腦的位址。"),
            ),
            K::WaitingForPackets => p(
                ("Waiting for the game", "Drive a few metres. The game sends nothing in menus."),
                ("等待遊戲傳送資料", "請行駛一小段路。遊戲在選單中不會傳送資料。"),
            ),
            K::LoopbackBlocked { .. } => p(
                ("Windows keeps the game from talking to this PC", "The Store version of this game runs in a sandbox. One exemption solves it, and Windows will ask for your permission."),
                ("Windows 阻擋了遊戲與這台電腦通訊", "此遊戲的商店版在沙箱中執行。加入一項豁免即可解決，Windows 會請你確認。"),
            ),
            K::ExemptionNeedsRestart => p(
                ("The sandbox exemption is set", "Restart the game if there is still no data."),
                ("已加入沙箱豁免", "若仍未收到資料，請重新啟動遊戲。"),
            ),
            K::TryExemption { .. } => p(
                ("Worth a try: the sandbox exemption", "This game should not need it, but it costs nothing. Restart the game afterwards. Windows will ask for your permission."),
                ("可以試試：沙箱豁免", "此遊戲理應不需要，但試試無妨。完成後請重新啟動遊戲。Windows 會請你確認。"),
            ),
            K::ListeningLocallyOnly => p(
                ("Only this PC can send telemetry", "Packets from an Xbox, another PC or the reflect helper are ignored with this setting."),
                ("僅接受這台電腦的遙測資料", "在此設定下，來自 Xbox、其他電腦或反射工具的封包都會被忽略。"),
            ),
            K::CheckDataOut { port } => self.pick(
                ("Compare the settings in the game".into(), format!("Data Out must be on, the address 127.0.0.1, and the port {port}. Then drive a few metres.")),
                ("請核對遊戲內的設定".into(), format!("資料輸出必須開啟，位址為 127.0.0.1，連接埠為 {port}。然後行駛一小段路。")),
            ),
            K::VpnActive { adapters } => {
                let names = adapters.join(", ");
                self.pick(
                    ("A VPN is active".into(), format!("{names} may redirect the packets. Switch it off to try.")),
                    ("VPN 使用中".into(), format!("{names} 可能會轉走封包，請關閉後再試。")),
                )
            }
            K::FirewallBlocks => p(
                ("Windows Firewall blocks this program", "This matters for an Xbox or another PC. Windows will ask for your permission to change it."),
                ("Windows 防火牆封鎖了本程式", "這會影響 Xbox 或另一台電腦。變更時 Windows 會請你確認。"),
            ),
            K::OtherDeviceNeedsRule => p(
                ("Other devices cannot reach this PC yet", "A firewall rule lets an Xbox or another PC send telemetry. You do not need it for a game on this PC."),
                ("其他裝置尚無法連到這台電腦", "加入防火牆規則後，Xbox 或另一台電腦才能傳送遙測資料。遊戲在本機執行則不需要。"),
            ),
            K::TryReflect => self.pick(
                ("One more way for sandboxed games".into(), format!("The game can send to {REFLECT_IP} and the reflect helper returns the packets. It needs WinDivert, a driver you download yourself, and it may upset anti-cheat software.")),
                ("沙箱遊戲的最後手段".into(), format!("讓遊戲送往 {REFLECT_IP}，再由反射工具將封包送回。需要自行下載 WinDivert 驅動程式，且可能觸發反作弊軟體。")),
            ),
            K::ReflectSeesNothing => self.pick(
                ("The reflect helper sees no packets".into(), format!("Enter {REFLECT_IP} as the Data Out address in the game.")),
                ("反射工具沒有看到封包".into(), format!("請在遊戲中將資料輸出位址設為 {REFLECT_IP}。")),
            ),
            K::ReflectInjectionFailed => p(
                ("Windows refuses the returned packets", "The game does send, but the reflect helper cannot hand the packets over. Stop it and use a normal address again."),
                ("Windows 拒絕送回的封包", "遊戲確實有傳送，但反射工具無法將封包送回。請停止它，並改回一般位址。"),
            ),
            K::ReflectedPacketsLost => p(
                ("Returned packets do not arrive", "The firewall probably stops them. Allow this program there."),
                ("送回的封包沒有收到", "很可能被防火牆攔下，請在防火牆中允許本程式。"),
            ),
            K::PadVisible { installed } => {
                let health = Health::PadVisible { installed: *installed };
                let help = self.health_help(&health, BackendKind::GamepadProxy);
                (
                    self.pick("The game sees two gamepads", "遊戲會看到兩個手把").into(),
                    help.unwrap_or_default().into(),
                )
            }
            K::OutputNotReady(health) => (
                self.pick("Shifts cannot be sent", "無法送出換檔").into(),
                self.health(health),
            ),
            K::GameIsElevated => p(
                ("The game runs as administrator", "Windows discards key presses from ordinary programs then. Start the game normally, or this program as administrator."),
                ("遊戲以系統管理員身分執行", "此時 Windows 會忽略一般程式送出的按鍵。請以一般方式啟動遊戲，或以系統管理員身分執行本程式。"),
            ),
            K::ShiftsIgnored => p(
                ("The game does not react to shifts", "Set the transmission to Manual in the difficulty settings and compare the shift keys."),
                ("遊戲對換檔沒有反應", "請在難度設定中將變速箱設為「手動」，並核對換檔按鍵。"),
            ),
            K::ShiftsSwapped => p(
                ("Up and down are swapped", "The game shifts the other way. Nothing is shifted until you swap the two keys here."),
                ("升檔與降檔相反", "遊戲的換檔方向相反。請在此處對調兩個按鍵，在此之前不會換檔。"),
            ),
            K::VJoyHasForceFeedback => p(
                ("vJoy claims to have force feedback", "The game may send its effects there instead of to your wheel. Switch all effects off in Configure vJoy."),
                ("vJoy 宣稱支援力回饋", "遊戲可能會將力回饋送往 vJoy 而非方向盤。請在 Configure vJoy 中關閉所有效果。"),
            ),
        }
    }

    pub fn fix(self, fix: &Fix) -> String {
        match fix {
            Fix::AllowLoopback { .. } => self.pick("Allow the connection", "允許連線").into(),
            Fix::AddFirewallRule { .. } => {
                self.pick("Allow in the firewall", "在防火牆中允許").into()
            }
            Fix::RunAsAdmin => {
                self.pick("Restart as administrator", "以系統管理員身分重新啟動").into()
            }
            Fix::UsePort(port) => {
                self.pick(format!("Use port {port}"), format!("改用連接埠 {port}"))
            }
            Fix::ListenOnAll => self.pick("Accept other devices", "接受其他裝置").into(),
            Fix::StartReflect => self.pick("Start the reflect helper", "啟動反射工具").into(),
            Fix::RestartGame => self.pick("I restarted the game", "已重新啟動遊戲").into(),
            Fix::SwapShiftKeys => self.pick("Swap the keys", "對調按鍵").into(),
        }
    }

    fn fixed(self, fix: &Fix) -> String {
        match fix {
            Fix::AllowLoopback { .. } => self
                .pick("Connection allowed. Restart the game.", "已允許連線，請重新啟動遊戲。")
                .into(),
            Fix::AddFirewallRule { .. } => {
                self.pick("Allowed in the firewall.", "已在防火牆中允許。").into()
            }
            Fix::UsePort(port) => self.pick(
                format!("Port changed. Enter {port} in the game as well."),
                format!("已變更連接埠，請在遊戲中也輸入 {port}。"),
            ),
            Fix::ListenOnAll => {
                self.pick("Other devices are accepted now.", "現在會接受其他裝置。").into()
            }
            Fix::StartReflect => self.pick(
                format!("Reflect helper started. Enter {REFLECT_IP} in the game."),
                format!("反射工具已啟動，請在遊戲中輸入 {REFLECT_IP}。"),
            ),
            Fix::SwapShiftKeys => self.pick("Keys swapped.", "已對調按鍵。").into(),
            Fix::RunAsAdmin | Fix::RestartGame => self.pick("Done.", "完成。").into(),
        }
    }

    fn fix_error(self, e: &FixError) -> String {
        match e {
            FixError::Cancelled => self.pick("You cancelled it.", "已取消。").into(),
            FixError::Unsupported => self.pick("Only possible on Windows.", "僅適用於 Windows。").into(),
            FixError::Timeout => self.pick("It took too long. Try again.", "逾時，請再試一次。").into(),
            FixError::NotApplied => self.pick(
                "Windows accepted it, but nothing changed. Security software may have undone it.",
                "Windows 已接受，但沒有生效，可能被防毒軟體還原。",
            ).into(),
            FixError::NotAutomatic | FixError::Invalid => {
                self.pick("This has to be done by hand.", "需要手動處理。").into()
            }
            FixError::HelperFailed(code) => {
                self.pick(format!("Windows reported error {code}."), format!("Windows 回報錯誤 {code}。"))
            }
            FixError::Reflect(e) => self.reflect_error(e),
            FixError::System(e) => e.clone(),
        }
    }

    fn reflect_error(self, e: &ReflectError) -> String {
        match e {
            ReflectError::FilesMissing => self.pick(
                "Put WinDivert.dll and WinDivert64.sys of WinDivert 2.2.2 (x64) next to this program.",
                "請將 WinDivert 2.2.2（x64）的 WinDivert.dll 與 WinDivert64.sys 放在本程式旁邊。",
            ).into(),
            ReflectError::FilesUnknown => self.pick(
                "The WinDivert files are not the original ones of version 2.2.2 (x64). Download them again.",
                "WinDivert 檔案並非 2.2.2（x64）的原始檔案，請重新下載。",
            ).into(),
            ReflectError::NotAdmin => {
                self.pick("It needs administrator rights.", "需要系統管理員權限。").into()
            }
            ReflectError::SignatureRejected => self.pick(
                "Windows does not accept the driver's signature.",
                "Windows 不接受驅動程式的簽章。",
            ).into(),
            ReflectError::OtherVersionLoaded => self.pick(
                "Another program uses a different version of WinDivert. Restart the PC and try again.",
                "其他程式正在使用不同版本的 WinDivert，請重新啟動電腦後再試。",
            ).into(),
            ReflectError::Blocked => self.pick(
                "Security software blocks the driver.",
                "驅動程式被防毒軟體封鎖。",
            ).into(),
            ReflectError::FilteringEngineOff => self.pick(
                "The Windows service Base Filtering Engine is not running.",
                "Windows 服務「Base Filtering Engine」未執行。",
            ).into(),
            ReflectError::HelperFailed => {
                self.pick("The reflect helper has stopped.", "反射工具已停止。").into()
            }
            ReflectError::Os(code) => self.pick(
                format!("Windows reported error {code}."),
                format!("Windows 回報錯誤 {code}。"),
            ),
        }
    }

    pub fn notice(self, kind: &NoticeKind) -> String {
        match kind {
            NoticeKind::Fixed(fix) => self.fixed(fix),
            NoticeKind::FixFailed(fix, e) => {
                let (what, why) = (self.fix(fix), self.fix_error(e));
                self.pick(format!("“{what}” did not work. {why}"), format!("「{what}」失敗。{why}"))
            }
            NoticeKind::FilesSetAside(paths) => {
                let paths: Vec<_> = paths.iter().map(|p| p.display().to_string()).collect();
                let paths = paths.join(self.pick(" and ", " 與 "));
                self.pick(
                    format!("Some settings could not be read. They were kept as {paths}, and defaults are used."),
                    format!("部分設定無法讀取，已另存為 {paths}，並改用預設值。"),
                )
            }
            NoticeKind::SaveFailed(e) => {
                self.pick(format!("Settings could not be saved: {e}"), format!("設定無法儲存：{e}"))
            }
            NoticeKind::RecordingSaved(path) => {
                let path = path.display();
                self.pick(format!("Recording saved to {path}"), format!("錄製已儲存至 {path}"))
            }
            NoticeKind::RecordingFailed(e) => {
                self.pick(format!("Recording failed: {e}"), format!("錄製失敗：{e}"))
            }
            NoticeKind::TestSent => self.pick("Button pressed.", "已按下按鈕。").into(),
            NoticeKind::TestBlocked(gate) => match gate {
                Gate::GameNotRunning => self.pick(
                    "Not pressed, because the game is not running.",
                    "遊戲未執行，因此沒有按下。",
                ),
                Gate::NeedsElevation => self.pick(
                    "Not pressed, because the game runs as administrator and this program does not.",
                    "遊戲以系統管理員身分執行而本程式不是，因此沒有按下。",
                ),
                Gate::Open | Gate::NotForeground => self.pick(
                    "Not pressed, because the game was not in front.",
                    "遊戲不在最前方，因此沒有按下。",
                ),
            }
            .into(),
            NoticeKind::TestDropped => self.pick(
                "Not pressed, because the output has changed. Try again.",
                "換檔輸出已變更，因此沒有按下，請再試一次。",
            ).into(),
            NoticeKind::TestFailed(e) => {
                let e = self.output_error(e);
                self.pick(format!("Not pressed: {e}"), format!("沒有按下：{e}"))
            }
            NoticeKind::ReflectStopped => self.pick(
                "The reflect helper was stopped because the port has changed. Start it again.",
                "連接埠已變更，反射工具已停止，請重新啟動它。",
            ).into(),
            NoticeKind::UpToDate => {
                self.pick("You have the latest version.", "已是最新版本。").into()
            }
            NoticeKind::UpdateCheckFailed => self
                .pick(
                    "Could not look for a new version. Check the internet connection.",
                    "無法檢查新版本，請確認網路連線。",
                )
                .into(),
        }
    }

    pub fn update(self, version: &str) -> String {
        self.pick(format!("Version {version} is available."), format!("有新版本 {version}。"))
    }

    pub fn simulating(self, vehicle: &str) -> String {
        self.pick(format!("Simulating: {vehicle}"), format!("模擬中：{vehicle}"))
    }

    /// The next gear, where the engine speed says so.
    pub fn up_to(self, gear: u8) -> String {
        self.pick(format!("Up to {gear}"), format!("升 {gear} 檔"))
    }

    pub fn down_to(self, gear: u8) -> String {
        self.pick(format!("Down to {gear}"), format!("降 {gear} 檔"))
    }

    /// Why there is no window.
    pub fn no_window(self, e: &str) -> String {
        self.pick(
            format!("The window cannot be opened. Updating the graphics driver may help.\n\n{e}"),
            format!("無法開啟視窗，更新顯示卡驅動程式可能有幫助。\n\n{e}"),
        )
    }

    pub fn already_running(self) -> String {
        self.pick(
            "The program is already running. If there is no window, end it in the Task Manager.",
            "程式已在執行。若看不到視窗，請在工作管理員中結束它。",
        )
        .into()
    }

    pub fn no_start(self, e: &str) -> String {
        self.pick(format!("The gearbox cannot start.\n\n{e}"), format!("變速箱無法啟動。\n\n{e}"))
    }

    pub fn pressing_in(self, seconds: u32) -> String {
        self.pick(format!("Pressing in {seconds}"), format!("{seconds} 秒後按下"))
    }

    /// The gears a curve on the shift chart stands between.
    pub fn between(self, low: usize, up: &str, down: &str) -> String {
        let high = low + 1;
        self.pick(
            format!("{low} to {high} at {up}, back at {down}"),
            format!("{low} 升 {high}：{up}，降回：{down}"),
        )
    }

    pub fn gear_at(self, gear: usize, rpm: &str) -> String {
        self.pick(format!("Gear {gear}: {rpm} rpm"), format!("{gear} 檔：{rpm} rpm"))
    }

    pub fn rpm_at(self, speed: &str) -> String {
        self.pick(format!("Engine speed at {speed}"), format!("{speed} 時的轉速"))
    }

    pub fn drivetrain(self, d: Drivetrain) -> &'static str {
        match d {
            Drivetrain::Fwd => self.pick("front-wheel drive", "前輪驅動"),
            Drivetrain::Rwd => self.pick("rear-wheel drive", "後輪驅動"),
            Drivetrain::Awd => self.pick("all-wheel drive", "四輪驅動"),
        }
    }

    pub fn seconds(self, s: f32) -> String {
        if s <= 0.0 {
            return self.pick("Not at all", "不維持").into();
        }
        let unit = if s.round() == 1.0 { "second" } else { "seconds" };
        self.pick(format!("{s:.0} {unit}"), format!("{s:.0} 秒"))
    }

    pub fn cars_known(self, n: usize) -> String {
        match (self, n) {
            (Self::En, 1) => "1 car learned so far.".into(),
            (Self::En, n) => format!("{n} cars learned so far."),
            (Self::Zh, n) => format!("目前已學習 {n} 輛車。"),
        }
    }

    /// The game does not send names of cars, only numbers.
    pub fn car(self, ordinal: i32, class: &str, performance: i32, drive: &str) -> String {
        self.pick(
            format!("Car {ordinal}, {class} {performance}, {drive}"),
            format!("車輛 {ordinal}，{class} {performance}，{drive}"),
        )
    }

    pub fn backend(self, kind: BackendKind) -> &'static str {
        let w = self.words();
        match kind {
            BackendKind::Keyboard => w.keyboard,
            BackendKind::VJoy => w.vjoy,
            BackendKind::GamepadProxy => w.proxy,
            BackendKind::Null => w.none,
        }
    }

    pub fn device(self, n: u8) -> String {
        self.pick(format!("Device {n}"), format!("裝置 {n}"))
    }

    pub fn button(self, n: u8) -> String {
        self.pick(format!("Button {n}"), format!("按鈕 {n}"))
    }

    pub fn first_button(self, n: u8) -> String {
        self.pick(format!("Gear 1 is button {n}"), format!("1 檔為按鈕 {n}"))
    }

    pub fn test_gear(self, n: u8) -> String {
        self.pick(format!("Gear {n}"), format!("{n} 檔"))
    }

    pub fn vehicle(self, id: &str, english: &str) -> String {
        if self == Self::En {
            return english.to_owned();
        }
        match id {
            "city" => "都會小車，1.0 自然進氣，5 速",
            "sedan" => "家用轎車，2.0 渦輪，8 速自排",
            "hothatch" => "鋼砲，2.0 渦輪，6 速，前驅",
            "roadster" => "經典敞篷車，1.6 自然進氣，4 速",
            "muscle" => "肌肉車，7.0 V8，3 速自排",
            "sports" => "跑車，4.0 水平對臥六缸，7 速雙離合",
            "supercar" => "超跑，6.5 V12，7 速單離合",
            "hypercar" => "極速超跑，8.0 四渦輪 W16，7 速",
            "racer" => "賽道車，3.5 自然進氣，6 速序列式",
            "tuned" => "大馬力改裝車，大型單渦輪，10 速",
            "pickup" => "皮卡，6.7 柴油，6 速自排",
            "truck" => "重型卡車，13.0 柴油，10 速",
            "roadtrain" => "滿載卡車，36 噸，10 速",
            "buggy" => "越野賽車，2.0 渦輪，5 速",
            "ev" => "電動轎車，單速",
            "ev2" => "電動跑車，2 速",
            _ => english,
        }
        .to_owned()
    }

    pub fn scenario(self, id: &str, english: &str) -> String {
        if self == Self::En {
            return english.to_owned();
        }
        match id {
            "launch" => "全油門起步加速",
            "city" => "市區走走停停",
            "cruise" => "平路定速行駛",
            "hills" => "丘陵路定速行駛",
            "kickdown" => "定速巡航中超車",
            "climb" => "長陡坡上坡",
            "descent" => "放開油門的長下坡",
            "stop" => "緊急煞停後再起步",
            "coast" => "滑行至停止",
            "track" => "賽道：直線、重煞、彎道",
            "bends" => "鄉間彎道，入彎收油",
            "jumps" => "越野跳躍",
            "ice" => "雪地全油門起步",
            "handbrake" => "手煞車甩尾",
            "nervous" => "油門反覆不定",
            "interrupted" => "暫停選單、倒轉與遺失的按鍵",
            "paddles" => "駕駛偶爾手動換檔",
            _ => english,
        }
        .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_chinese(s: &str) -> bool {
        s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }

    #[test]
    fn every_word_is_translated() {
        for (name, en, zh) in ALL {
            assert!(!en.is_empty() && !has_chinese(en), "{name}: {en}");
            assert!(has_chinese(zh), "{name}: {zh}");
        }
    }

    #[test]
    fn every_simulation_is_translated() {
        for (id, name) in fhrg_runtime::demo_vehicles() {
            assert!(has_chinese(&Lang::Zh.vehicle(id, name)), "{id}");
        }
        for (id, name) in fhrg_runtime::demo_scenarios() {
            assert!(has_chinese(&Lang::Zh.scenario(id, name)), "{id}");
        }
    }
}
