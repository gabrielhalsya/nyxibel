pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod equalizer;
pub mod policy_config;
pub mod system;
pub mod wifi;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Speakers,
    Headphones,
    Bluetooth,
    DisplayAudio,
    Microphone,
}

#[derive(Clone, Debug)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub adapter: String,
    pub is_default: bool,
    pub kind: DeviceKind,
}

#[derive(Clone, Debug)]
pub struct AudioInputDevice {
    pub id: String,
    pub name: String,
    pub adapter: String,
    pub is_default: bool,
}

#[derive(Clone, Debug)]
pub struct AppAudioSession {
    pub key: String,
    pub display_name: String,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
    pub is_active: bool,
    pub pid: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
}

#[derive(Clone, Debug)]
pub struct BluetoothAudioDevice {
    pub container_id: String,
    pub name: String,
    pub state: BtConnectionState,
    pub battery: Option<u8>,
    pub endpoint_ids: Vec<String>,
    pub primary_render_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtPeripheralKind {
    Mouse,
    Keyboard,
    Gamepad,
    Wearable,
    Other,
}

#[derive(Clone, Debug)]
pub struct BluetoothPeripheral {
    #[allow(dead_code)]
    pub id: String,
    pub name: String,
    pub kind: BtPeripheralKind,
    pub connected: bool,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct DiscoveredBtDevice {
    pub id: String,
    pub name: String,
    pub pairing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WiredPeripheralKind {
    Mouse,
    Keyboard,
    Gamepad,
    #[allow(dead_code)]
    UsbDevice,
}

#[derive(Clone, Debug)]
pub struct WiredPeripheral {
    #[allow(dead_code)]
    pub id: String,
    pub name: String,
    pub kind: WiredPeripheralKind,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct SystemAudioSnapshot {
    pub master_volume: f32,
    pub master_muted: bool,
    pub master_peak: f32,
    pub active_output_name: String,
    pub active_output_kind: DeviceKind,

    pub mic_present: bool,
    pub mic_volume: f32,
    pub mic_muted: bool,
    pub mic_peak: f32,
    pub active_input_name: String,

    pub outputs: Vec<AudioOutputDevice>,
    pub inputs: Vec<AudioInputDevice>,
    pub apps: Vec<AppAudioSession>,

    pub bt_radio_present: bool,
    pub bt_radio_on: bool,
    pub bt_radio_busy: bool,
    pub bluetooth_devices: Vec<BluetoothAudioDevice>,
    pub bluetooth_peripherals: Vec<BluetoothPeripheral>,
    pub wired_peripherals: Vec<WiredPeripheral>,
}

impl Default for SystemAudioSnapshot {
    fn default() -> Self {
        Self {
            master_volume: 0.5,
            master_muted: false,
            master_peak: 0.0,
            active_output_name: String::from("No Output"),
            active_output_kind: DeviceKind::Speakers,
            mic_present: false,
            mic_volume: 1.0,
            mic_muted: false,
            mic_peak: 0.0,
            active_input_name: String::from("No Mic"),
            outputs: Vec::new(),
            inputs: Vec::new(),
            apps: Vec::new(),
            bt_radio_present: false,
            bt_radio_on: false,
            bt_radio_busy: false,
            bluetooth_devices: Vec::new(),
            bluetooth_peripherals: Vec::new(),
            wired_peripherals: Vec::new(),
        }
    }
}
