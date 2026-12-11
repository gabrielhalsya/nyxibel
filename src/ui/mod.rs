pub mod d2d;
pub mod icons;
pub mod renderer;
pub mod theme;
pub mod window;

use crate::core::system::PowerMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandStage {
    /// Collapsed Apple-style top-edge Notch displaying ONLY audio icon, time/date, and battery.
    Compact,
    /// Expanded 6-tab Windows System Control Center anchored flush to the top bezel.
    Expanded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveTab {
    Wifi,
    MixerEq,
    DevicesBluetooth,
    Hotspot,
    Calendar,
    BatteryPower,
}

impl ActiveTab {
    pub fn index(self) -> usize {
        match self {
            ActiveTab::Wifi => 0,
            ActiveTab::MixerEq => 1,
            ActiveTab::DevicesBluetooth => 2,
            ActiveTab::Hotspot => 3,
            ActiveTab::Calendar => 4,
            ActiveTab::BatteryPower => 5,
        }
    }

    pub fn from_index(idx: u8) -> Self {
        match idx {
            0 => ActiveTab::Wifi,
            1 => ActiveTab::MixerEq,
            2 => ActiveTab::DevicesBluetooth,
            3 => ActiveTab::Hotspot,
            4 => ActiveTab::Calendar,
            5 => ActiveTab::BatteryPower,
            _ => ActiveTab::MixerEq,
        }
    }

    pub fn all() -> [ActiveTab; 6] {
        [
            ActiveTab::Wifi,
            ActiveTab::MixerEq,
            ActiveTab::DevicesBluetooth,
            ActiveTab::Hotspot,
            ActiveTab::Calendar,
            ActiveTab::BatteryPower,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            ActiveTab::Wifi => "Wi-Fi",
            ActiveTab::MixerEq => "Mixer & EQ",
            ActiveTab::DevicesBluetooth => "Devices",
            ActiveTab::Hotspot => "Hotspot",
            ActiveTab::Calendar => "Calendar",
            ActiveTab::BatteryPower => "Battery",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldFocus {
    None,
    WifiPassword,
    HotspotSsid,
    HotspotPass,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LogicalRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn normalized_x(&self, px: f32) -> f32 {
        if self.w <= 1.0 {
            0.0
        } else {
            ((px - self.x) / self.w).clamp(0.0, 1.0)
        }
    }

    /// Vertical normalization where top = `1.0` (`+12 dB`) and bottom = `0.0` (`-12 dB`).
    pub fn normalized_y_up(&self, py: f32) -> f32 {
        if self.h <= 1.0 {
            0.5
        } else {
            (1.0 - (py - self.y) / self.h).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HitAction {
    // Notch & Shell
    CompactNotchBody,
    CompactTimeDateClick,
    IslandDragHeader,
    TogglePin,
    CollapseToCompact,
    SelectTab(ActiveTab),

    // Tab 1: Wi-Fi
    ToggleWifiRadio,
    RefreshWifi,
    SelectWifiNetwork(String),
    DisconnectWifi,
    FocusWifiPassword,
    ToggleShowWifiPass,
    ConnectWifiSubmit,
    CancelWifiConnect,
    OpenWinWifiSettings,
    OpenWinLocationSettings,

    // Tab 2: Mixer & EQ (+ Brightness quick strip)
    MasterMuteToggle,
    MasterSlider(LogicalRect),
    MicMuteToggle,
    MicSlider(LogicalRect),
    AppMuteToggle(String),
    AppSlider { key: String, track: LogicalRect },
    CycleNextOutput,
    ToggleEqDrawer,
    EqToggle,
    EqSelectPreset(usize),
    EqBandSlider { band: usize, track: LogicalRect },
    BrightnessSlider(LogicalRect),
    OpenWinSoundSettings,
    OpenWinVolumeMixer,

    // Tab 3: Devices & Bluetooth
    SelectOutput(String),
    SelectInput(String),
    ToggleBtRadio,
    ToggleBluetooth(String),
    StartOrStopBtScan,
    PairNewBtDevice(String),
    OpenWinQuickConnect,
    OpenWinDeviceSettings,

    // Tab 4: Hotspot
    ToggleHotspot,
    FocusHotspotSsid,
    FocusHotspotPass,
    ToggleShowHotspotPass,
    ApplyHotspotConfig,
    OpenWinHotspotSettings,

    // Tab 5: Time & Calendar
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarJumpToday,
    OpenWinTimeSettings,

    // Tab 6: Battery & Power
    ToggleBatterySaver,
    SelectPowerMode(PowerMode),
    OpenWinBatterySettings,
}

#[derive(Clone, Debug)]
pub struct HitZone {
    pub rect: LogicalRect,
    pub action: HitAction,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WheelTarget {
    MasterOutput,
    MasterMic,
    App(String),
    EqBand(usize),
    Brightness,
    ScrollList,
}

#[derive(Clone, Debug)]
pub struct WheelZone {
    pub rect: LogicalRect,
    pub target: WheelTarget,
}

#[derive(Default, Clone, Debug)]
pub struct FrameLayout {
    pub hits: Vec<HitZone>,
    pub wheels: Vec<WheelZone>,
}
