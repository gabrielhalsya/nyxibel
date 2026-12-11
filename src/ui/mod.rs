pub mod d2d;
pub mod icons;
pub mod renderer;
pub mod theme;
pub mod window;

use crate::core::system::PowerMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandStage {
    /// Stage 0: Flush top-edge Compact Notch (volume + BT + clock + battery; translucent over fullscreen apps)
    Compact,
    /// Stage 1: On hover -> quick Master + Per-App Mixer dropdown from Notch
    HoverMixer,
    /// Stage 2: On tap -> wide Expanded Notch Long-Mode (Mixer, Devices, EQ, Bluetooth, Calendar, System)
    LongFull,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveTab {
    Mixer,
    Devices,
    Equalizer,
    Bluetooth,
    Calendar,
    System,
}

impl ActiveTab {
    pub fn index(self) -> usize {
        match self {
            ActiveTab::Mixer => 0,
            ActiveTab::Devices => 1,
            ActiveTab::Equalizer => 2,
            ActiveTab::Bluetooth => 3,
            ActiveTab::Calendar => 4,
            ActiveTab::System => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldFocus {
    None,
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
    CompactPillBody,
    IslandDragHeader,
    ExpandToLongMode,
    TogglePin,
    CollapseToCompact,
    MasterMuteToggle,
    MasterSlider(LogicalRect),
    MicMuteToggle,
    MicSlider(LogicalRect),
    SelectTab(ActiveTab),
    AppMuteToggle(String),
    AppSlider { key: String, track: LogicalRect },
    SelectOutput(String),
    SelectInput(String),
    EqToggle,
    EqSelectPreset(usize),
    EqBandSlider { band: usize, track: LogicalRect },
    ToggleBtRadio,
    ToggleBluetooth(String),
    StartOrStopBtScan,
    PairNewBtDevice(String),
    OpenWinQuickConnect,
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarJumpToday,
    ToggleBatterySaver,
    SelectPowerMode(PowerMode),
    ToggleHotspot,
    FocusHotspotSsid,
    FocusHotspotPass,
    ToggleShowHotspotPass,
    ApplyHotspotConfig,
    OpenWinHotspotSettings,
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
