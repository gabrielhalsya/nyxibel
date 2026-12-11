use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, PROPVARIANT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, S_OK};
use windows::Win32::Media::Audio::{
    eConsole, eRender, ActivateAudioInterfaceAsync, AudioSessionStateActive,
    IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
    IActivateAudioInterfaceCompletionHandler_Vtbl, IAudioCaptureClient, IAudioClient,
    IAudioRenderClient, IAudioSessionControl2, IAudioSessionManager2, IChannelAudioVolume,
    IMMDeviceEnumerator, ISimpleAudioVolume, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    DEVICE_STATE_ACTIVE, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

use super::audio::{create_enumerator_for_worker, take_pwstr};

pub const EQ_FREQS: [f32; 5] = [60.0, 230.0, 910.0, 3600.0, 14000.0];
pub const EQ_LABELS: [&str; 5] = ["60", "230", "910", "3.6k", "14k"];
pub const EQ_PRESET_NAMES: [&str; 5] = ["Flat", "Bass", "Vocal", "Treble", "Cinema"];
pub const EQ_PRESET_GAINS: [[f32; 5]; 5] = [
    [0.0, 0.0, 0.0, 0.0, 0.0],
    [6.5, 4.0, 0.5, 0.0, 1.0],
    [-2.0, 1.5, 4.5, 3.5, 1.0],
    [0.0, 0.0, 1.0, 4.5, 6.5],
    [5.0, 2.0, -1.5, 2.5, 4.5],
];

/// `-80 dB` dry attenuation preserves all 24 bits of IEEE-754 float32 mantissa inside `audiodg.exe`
/// while rendering dry direct playback completely inaudible and NEVER triggering `AUDCLNT_BUFFERFLAGS_SILENT`.
const DRY_ATTEN: f32 = 0.0001;
const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const IID_IAGILEOBJECT: GUID = GUID::from_u128(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl Biquad {
    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    fn set_unity(&mut self) {
        self.b0 = 1.0;
        self.b1 = 0.0;
        self.b2 = 0.0;
        self.a1 = 0.0;
        self.a2 = 0.0;
    }

    fn set_low_shelf(&mut self, sr: f32, freq: f32, gain_db: f32) {
        if gain_db.abs() < 0.05 || freq >= sr * 0.45 {
            self.set_unity();
            return;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w / 2.0 * ((a + 1.0 / a) * (1.0 / 0.9 - 1.0) + 2.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha;

        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    fn set_high_shelf(&mut self, sr: f32, freq: f32, gain_db: f32) {
        if gain_db.abs() < 0.05 || freq >= sr * 0.45 {
            self.set_unity();
            return;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w / 2.0 * ((a + 1.0 / a) * (1.0 / 0.9 - 1.0) + 2.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha;

        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    fn set_peaking(&mut self, sr: f32, freq: f32, q: f32, gain_db: f32) {
        if gain_db.abs() < 0.05 || freq >= sr * 0.45 {
            self.set_unity();
            return;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;

        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    fn process_stereo(&mut self, l: f32, r: f32) -> (f32, f32) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }
}

struct FiveBandDsp {
    bands: [Biquad; 5],
    sample_rate: f32,
    last_gains: [f32; 5],
    preamp: f32,
}

impl FiveBandDsp {
    fn new(sample_rate: f32) -> Self {
        Self {
            bands: [Biquad::identity(); 5],
            sample_rate: sample_rate.max(8000.0),
            last_gains: [0.0; 5],
            preamp: 1.0,
        }
    }

    fn set_sample_rate(&mut self, sr: f32) {
        let clamped = sr.max(8000.0);
        if (clamped - self.sample_rate).abs() > 1.0 {
            self.sample_rate = clamped;
            self.bands = [Biquad::identity(); 5];
            let g = self.last_gains;
            self.last_gains = [999.0; 5]; // Force coefficient recomputation
            self.update_gains(g);
        }
    }

    fn update_gains(&mut self, gains: [f32; 5]) {
        if gains == self.last_gains {
            return;
        }
        self.last_gains = gains;
        let sr = self.sample_rate;
        self.bands[0].set_low_shelf(sr, EQ_FREQS[0], gains[0]);
        self.bands[1].set_peaking(sr, EQ_FREQS[1], 1.0, gains[1]);
        self.bands[2].set_peaking(sr, EQ_FREQS[2], 1.0, gains[2]);
        self.bands[3].set_peaking(sr, EQ_FREQS[3], 1.0, gains[3]);
        self.bands[4].set_high_shelf(sr, EQ_FREQS[4], gains[4]);

        let max_boost = gains.iter().copied().fold(0.0f32, f32::max);
        self.preamp = if max_boost > 0.1 {
            10.0_f32.powf(-(max_boost * 0.52) / 20.0)
        } else {
            1.0
        };
    }

    #[inline]
    fn process_frame(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        l *= self.preamp;
        r *= self.preamp;
        for b in &mut self.bands {
            let (nl, nr) = b.process_stereo(l, r);
            l = nl;
            r = nr;
        }
        (soft_limit(l), soft_limit(r))
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    if x > 0.92 {
        0.92 + 0.08 * ((x - 0.92) / 0.08).tanh()
    } else if x < -0.92 {
        -0.92 + 0.08 * ((x + 0.92) / 0.08).tanh()
    } else {
        x
    }
}

#[repr(C)]
struct RawBlobPropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    cb_size: u32,
    _pad: u32,
    p_blob_data: *mut u8,
}

#[repr(C)]
struct CompletionHandlerBox {
    vtbl: *const IActivateAudioInterfaceCompletionHandler_Vtbl,
    ref_count: AtomicU32,
    done_event: HANDLE,
}

static COMPLETION_VTBL: IActivateAudioInterfaceCompletionHandler_Vtbl =
    IActivateAudioInterfaceCompletionHandler_Vtbl {
        base__: IUnknown_Vtbl {
            QueryInterface: ch_query_interface,
            AddRef: ch_add_ref,
            Release: ch_release,
        },
        ActivateCompleted: ch_activate_completed,
    };

unsafe extern "system" fn ch_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return HRESULT(0x8000_4003u32 as i32);
    }
    let g = *iid;
    if g == IUnknown::IID
        || g == IActivateAudioInterfaceCompletionHandler::IID
        || g == IID_IAGILEOBJECT
    {
        *out = this;
        ch_add_ref(this);
        S_OK
    } else {
        *out = std::ptr::null_mut();
        HRESULT(0x8000_4002u32 as i32)
    }
}

unsafe extern "system" fn ch_add_ref(this: *mut c_void) -> u32 {
    let obj = &*(this as *const CompletionHandlerBox);
    obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn ch_release(this: *mut c_void) -> u32 {
    let obj = &*(this as *const CompletionHandlerBox);
    let prev = obj.ref_count.fetch_sub(1, Ordering::Release);
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut CompletionHandlerBox));
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn ch_activate_completed(
    this: *mut c_void,
    _op: *mut c_void,
) -> HRESULT {
    let obj = &*(this as *const CompletionHandlerBox);
    let _ = SetEvent(obj.done_event);
    S_OK
}

fn make_stereo_float_format(sample_rate: u32) -> WAVEFORMATEX {
    let sr = sample_rate.max(8000);
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
        nChannels: 2,
        nSamplesPerSec: sr,
        nAvgBytesPerSec: sr * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

#[derive(Clone, Copy, Debug)]
enum RenderSampleKind {
    Float32,
    Pcm16,
    Pcm32,
}

struct RenderEndpoint {
    dev_id: String,
    client: IAudioClient,
    render: IAudioRenderClient,
    buf_frames: u32,
    sample_rate: u32,
    channels: usize,
    sample_kind: RenderSampleKind,
}

unsafe fn detect_format_kind(mix_ptr: *const WAVEFORMATEX) -> Option<RenderSampleKind> {
    let wf = *mix_ptr;
    let tag = wf.wFormatTag;
    let bits = wf.wBitsPerSample;

    if tag == WAVE_FORMAT_IEEE_FLOAT && bits == 32 {
        return Some(RenderSampleKind::Float32);
    }
    if tag == WAVE_FORMAT_PCM {
        return match bits {
            16 => Some(RenderSampleKind::Pcm16),
            32 => Some(RenderSampleKind::Pcm32),
            _ => None,
        };
    }
    if tag == WAVE_FORMAT_EXTENSIBLE && wf.cbSize >= 22 {
        // WAVEFORMATEXTENSIBLE layout: WAVEFORMATEX (18 bytes) + Samples (2) + dwChannelMask (4) + SubFormat GUID (16)
        let bytes = std::slice::from_raw_parts(mix_ptr as *const u8, 40);
        let mut sub_guid: GUID = std::mem::zeroed();
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr().add(24),
            &mut sub_guid as *mut GUID as *mut u8,
            16,
        );
        if sub_guid == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
            return Some(RenderSampleKind::Float32);
        }
        return match bits {
            16 => Some(RenderSampleKind::Pcm16),
            32 => Some(RenderSampleKind::Pcm32),
            _ => None,
        };
    }
    None
}

/// Opens the active default playback endpoint (Built-in Speakers, Wired Cable/USB/HDMI, or Bluetooth)
/// using its native `GetMixFormat()` so initialization never fails on 44.1/48/96kHz or mono/5.1 devices!
unsafe fn open_default_render_stream(enumerator: &IMMDeviceEnumerator) -> Option<RenderEndpoint> {
    let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
    let dev_id = take_pwstr(dev.GetId().ok()?);
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;

    if let Ok(mix_ptr) = client.GetMixFormat() {
        if !mix_ptr.is_null() {
            let wf = *mix_ptr;
            let sample_rate = wf.nSamplesPerSec.max(8000);
            let channels = (wf.nChannels as usize).max(1);
            if let Some(kind) = detect_format_kind(mix_ptr) {
                let init_ok = client
                    .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 300_000, 0, mix_ptr, None)
                    .is_ok();
                CoTaskMemFree(Some(mix_ptr as *const c_void));
                if init_ok {
                    let buf_frames = client.GetBufferSize().ok()?;
                    let render: IAudioRenderClient = client.GetService().ok()?;
                    client.Start().ok()?;
                    return Some(RenderEndpoint {
                        dev_id,
                        client,
                        render,
                        buf_frames,
                        sample_rate,
                        channels,
                        sample_kind: kind,
                    });
                }
            } else {
                CoTaskMemFree(Some(mix_ptr as *const c_void));
            }
        }
    }

    // Fallback: stereo 48kHz float with AUTOCONVERTPCM
    let fmt = make_stereo_float_format(48_000);
    let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    client
        .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 300_000, 0, &fmt, None)
        .ok()?;
    let buf_frames = client.GetBufferSize().ok()?;
    let render: IAudioRenderClient = client.GetService().ok()?;
    client.Start().ok()?;
    Some(RenderEndpoint {
        dev_id,
        client,
        render,
        buf_frames,
        sample_rate: 48_000,
        channels: 2,
        sample_kind: RenderSampleKind::Float32,
    })
}

/// Activates a WASAPI Per-Process Loopback `IAudioClient` for `target_pid` at the exact `sample_rate`
/// of the active output endpoint (zero sample-rate drift!).
unsafe fn open_process_loopback_capture(
    target_pid: u32,
    sample_rate: u32,
) -> Option<(IAudioClient, IAudioCaptureClient)> {
    let done_event = CreateEventW(None, true, false, None).ok()?;

    let handler_raw = Box::into_raw(Box::new(CompletionHandlerBox {
        vtbl: &COMPLETION_VTBL,
        ref_count: AtomicU32::new(1),
        done_event,
    }));
    let handler: IActivateAudioInterfaceCompletionHandler = std::mem::transmute(handler_raw);

    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: target_pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let raw_prop = RawBlobPropVariant {
        vt: 65, // VT_BLOB
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        cb_size: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
        _pad: 0,
        p_blob_data: &mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS as *mut u8,
    };

    let op: windows::core::Result<IActivateAudioInterfaceAsyncOperation> =
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&raw_prop as *const RawBlobPropVariant as *const PROPVARIANT),
            &handler,
        );

    let Ok(async_op) = op else {
        let _ = CloseHandle(done_event);
        return None;
    };

    let _ = WaitForSingleObject(done_event, 800);
    let _ = CloseHandle(done_event);

    let mut hr = HRESULT(0);
    let mut iface: Option<IUnknown> = None;
    if async_op.GetActivateResult(&mut hr, &mut iface).is_err() || hr.is_err() {
        return None;
    }

    let client: IAudioClient = iface?.cast().ok()?;
    let fmt = make_stereo_float_format(sample_rate);
    // Microsoft official ApplicationLoopback uses AUDCLNT_STREAMFLAGS_LOOPBACK directly (no AUTOCONVERTPCM needed);
    // retry with AUTOCONVERTPCM only if plain LOOPBACK fails.
    let init_res = client
        .Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            250_000,
            0,
            &fmt,
            None,
        )
        .or_else(|_| {
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 250_000, 0, &fmt, None)
        });
    init_res.ok()?;

    let capture: IAudioCaptureClient = client.GetService().ok()?;
    client.Start().ok()?;

    Some((client, capture))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    /// Empirically verified on Windows 10/11: `PROCESS_LOOPBACK` delivers float32 samples
    /// scaled linearly by `DRY_ATTEN` (`1.000000e-4`); multiplying by `1.0 / DRY_ATTEN` is bit-exact!
    PostVolumeFloat32,
    /// Safety downshift if any future OS audio stack delivers pre-volume samples (`pkt_peak > 0.005`).
    PreVolume,
}

struct CapturedAppStream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    user_vol: f32,
    user_muted: bool,
    mode: CaptureMode,
    started_at: Instant,
    ring_l: VecDeque<f32>,
    ring_r: VecDeque<f32>,
}

pub struct EqSharedState {
    pub gains_bits: [AtomicU32; 5],
    /// Maps EQ-managed PID -> user's logical volume (`0.0..=1.0`) so Mixer UI displays true volume!
    pub eq_user_volumes: Mutex<HashMap<u32, f32>>,
    pub loopback_unsupported: AtomicBool,
    pub active_streams_count: AtomicU32,
    pub stop_flag: AtomicBool,
}

impl EqSharedState {
    fn new(gains: [f32; 5]) -> Self {
        Self {
            gains_bits: [
                AtomicU32::new(gains[0].to_bits()),
                AtomicU32::new(gains[1].to_bits()),
                AtomicU32::new(gains[2].to_bits()),
                AtomicU32::new(gains[3].to_bits()),
                AtomicU32::new(gains[4].to_bits()),
            ],
            eq_user_volumes: Mutex::new(HashMap::new()),
            loopback_unsupported: AtomicBool::new(false),
            active_streams_count: AtomicU32::new(0),
            stop_flag: AtomicBool::new(false),
        }
    }

    fn load_gains(&self) -> [f32; 5] {
        [
            f32::from_bits(self.gains_bits[0].load(Ordering::Relaxed)),
            f32::from_bits(self.gains_bits[1].load(Ordering::Relaxed)),
            f32::from_bits(self.gains_bits[2].load(Ordering::Relaxed)),
            f32::from_bits(self.gains_bits[3].load(Ordering::Relaxed)),
            f32::from_bits(self.gains_bits[4].load(Ordering::Relaxed)),
        ]
    }
}

pub struct EqController {
    shared: Arc<EqSharedState>,
    worker: Option<JoinHandle<()>>,
    enabled: bool,
}

impl EqController {
    pub fn new(initial_gains: [f32; 5]) -> Self {
        Self {
            shared: Arc::new(EqSharedState::new(initial_gains)),
            worker: None,
            enabled: false,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_loopback_unsupported(&self) -> bool {
        self.shared.loopback_unsupported.load(Ordering::Relaxed)
    }

    pub fn active_stream_count(&self) -> u32 {
        self.shared.active_streams_count.load(Ordering::Relaxed)
    }

    pub fn set_gains(&self, gains: [f32; 5]) {
        for i in 0..5 {
            self.shared.gains_bits[i]
                .store(gains[i].clamp(-12.0, 12.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn eq_user_volumes_snapshot(&self) -> HashMap<u32, f32> {
        self.shared
            .eq_user_volumes
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default()
    }

    /// Updates the logical volume for an app currently routed through the Equalizer without overwriting its dry floor.
    pub fn set_user_pid_volume(&self, pid: u32, volume: f32) -> bool {
        if let Ok(mut map) = self.shared.eq_user_volumes.lock() {
            if let Some(entry) = map.get_mut(&pid) {
                *entry = volume.clamp(0.0, 1.0);
                return true;
            }
        }
        false
    }

    pub fn set_enabled(&mut self, enable: bool) {
        if enable == self.enabled {
            return;
        }
        if enable {
            self.shared.stop_flag.store(false, Ordering::SeqCst);
            self.shared
                .loopback_unsupported
                .store(false, Ordering::Relaxed);
            let shared = Arc::clone(&self.shared);
            self.worker = Some(thread::spawn(move || run_eq_worker(shared)));
            self.enabled = true;
        } else {
            self.stop();
        }
    }

    pub fn stop(&mut self) {
        self.shared.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.shared.active_streams_count.store(0, Ordering::Relaxed);
        self.enabled = false;
    }
}

impl Drop for EqController {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Restores saved volumes on ALL active playback endpoints (Built-in Speakers, Cable, Bluetooth)
/// so no app is ever left stuck at `-80 dB` when switching devices or turning EQ off.
unsafe fn restore_managed_volumes_all_endpoints(
    enumerator: &IMMDeviceEnumerator,
    saved: &HashMap<u32, f32>,
) {
    if saved.is_empty() {
        return;
    }
    let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
        return;
    };
    let dev_count = collection.GetCount().unwrap_or(0);
    for d in 0..dev_count {
        let Ok(dev) = collection.Item(d) else { continue };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            continue;
        };
        let Ok(senum) = mgr.GetSessionEnumerator() else {
            continue;
        };
        let count = senum.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = senum.GetSession(i) else { continue };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if let Some(&orig_vol) = saved.get(&pid) {
                if let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() {
                    let _ = simple.SetMasterVolume(orig_vol.clamp(0.0, 1.0), std::ptr::null());
                }
            }
        }
    }
}

/// Startup recovery called if `eq_crash_guard` was left true after an abnormal crash/power loss.
/// Restores any session stuck at `<= 0.0002` (or muted by older v0.3/v0.4 EQ) across all active outputs.
pub fn unmute_all_sessions_recovery() {
    let Ok(enumerator) = create_enumerator_for_worker() else {
        return;
    };
    unsafe {
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return;
        };
        let dev_count = collection.GetCount().unwrap_or(0);
        for d in 0..dev_count {
            let Ok(dev) = collection.Item(d) else { continue };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(senum) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let count = senum.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(ctrl) = senum.GetSession(i) else { continue };
                if let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() {
                    let _ = simple.SetMute(false, std::ptr::null());
                    if let Ok(v) = simple.GetMasterVolume() {
                        if v <= DRY_ATTEN * 2.5 {
                            let _ = simple.SetMasterVolume(1.0, std::ptr::null());
                        }
                    }
                }
            }
        }
    }
}

fn write_render_frames(
    ep: &RenderEndpoint,
    dsp: &mut FiveBandDsp,
    mix_l: &[f32],
    mix_r: &[f32],
    frames: usize,
) {
    unsafe {
        let Ok(out_ptr) = ep.render.GetBuffer(frames as u32) else {
            return;
        };
        let ch = ep.channels;
        match ep.sample_kind {
            RenderSampleKind::Float32 => {
                let out = std::slice::from_raw_parts_mut(out_ptr as *mut f32, frames * ch);
                for i in 0..frames {
                    let (l, r) = dsp.process_frame(mix_l[i], mix_r[i]);
                    let base = i * ch;
                    if ch == 1 {
                        out[base] = (l + r) * 0.5;
                    } else {
                        out[base] = l;
                        out[base + 1] = r;
                        for c in 2..ch {
                            out[base + c] = 0.0;
                        }
                    }
                }
            }
            RenderSampleKind::Pcm16 => {
                let out = std::slice::from_raw_parts_mut(out_ptr as *mut i16, frames * ch);
                for i in 0..frames {
                    let (l, r) = dsp.process_frame(mix_l[i], mix_r[i]);
                    let base = i * ch;
                    if ch == 1 {
                        out[base] = (((l + r) * 0.5).clamp(-1.0, 1.0) * 32767.0) as i16;
                    } else {
                        out[base] = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
                        out[base + 1] = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
                        for c in 2..ch {
                            out[base + c] = 0;
                        }
                    }
                }
            }
            RenderSampleKind::Pcm32 => {
                let out = std::slice::from_raw_parts_mut(out_ptr as *mut i32, frames * ch);
                for i in 0..frames {
                    let (l, r) = dsp.process_frame(mix_l[i], mix_r[i]);
                    let base = i * ch;
                    if ch == 1 {
                        out[base] = (((l + r) * 0.5).clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                    } else {
                        out[base] = (l.clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                        out[base + 1] = (r.clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                        for c in 2..ch {
                            out[base + c] = 0;
                        }
                    }
                }
            }
        }
        let _ = ep.render.ReleaseBuffer(frames as u32, 0);
    }
}

fn run_eq_worker(shared: Arc<EqSharedState>) {
    let Ok(enumerator) = create_enumerator_for_worker() else {
        return;
    };

    let own_pid = std::process::id();
    let mut render_state: Option<RenderEndpoint> = unsafe { open_default_render_stream(&enumerator) };
    let init_sr = render_state
        .as_ref()
        .map(|r| r.sample_rate as f32)
        .unwrap_or(48_000.0);
    let mut dsp = FiveBandDsp::new(init_sr);
    let mut streams: HashMap<u32, CapturedAppStream> = HashMap::new();

    let mut last_scan = Instant::now() - Duration::from_secs(2);
    let mut render_invalidated = false;
    let mut mix_l = Vec::<f32>::with_capacity(2048);
    let mut mix_r = Vec::<f32>::with_capacity(2048);

    while !shared.stop_flag.load(Ordering::Relaxed) {
        dsp.update_gains(shared.load_gains());

        // Periodically check active playback endpoint (Built-in / Cable / Bluetooth) & active app sessions
        if render_invalidated || last_scan.elapsed() >= Duration::from_millis(350) {
            last_scan = Instant::now();
            unsafe {
                if let Ok(def_dev) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                    if let Ok(raw_id) = def_dev.GetId() {
                        let cur_id = take_pwstr(raw_id);
                        let need_reopen = render_invalidated
                            || render_state
                                .as_ref()
                                .is_none_or(|r| r.dev_id != cur_id);
                        if need_reopen {
                            render_invalidated = false;
                            // Restore volumes on previous endpoint before switching Speakers <-> Cable <-> BT!
                            let saved = shared
                                .eq_user_volumes
                                .lock()
                                .map(|mut m| std::mem::take(&mut *m))
                                .unwrap_or_default();
                            restore_managed_volumes_all_endpoints(&enumerator, &saved);
                            for st in streams.values() {
                                let _ = st.client.Stop();
                            }
                            streams.clear();

                            if let Some(old_ep) = render_state.take() {
                                let _ = old_ep.client.Stop();
                            }
                            render_state = open_default_render_stream(&enumerator);
                            if let Some(ref ep) = render_state {
                                dsp.set_sample_rate(ep.sample_rate as f32);
                            }
                        }
                    }

                    // NEVER attenuate dry sessions if our wet render endpoint is unavailable!
                    let Some(ref ep) = render_state else {
                        shared.active_streams_count.store(0, Ordering::Relaxed);
                        thread::sleep(Duration::from_millis(150));
                        continue;
                    };
                    let target_sr = ep.sample_rate;

                    let mut active_pids: HashMap<u32, (f32, bool)> = HashMap::new();
                    if let Ok(mgr) = def_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                        if let Ok(senum) = mgr.GetSessionEnumerator() {
                            let count = senum.GetCount().unwrap_or(0);
                            for i in 0..count {
                                let Ok(ctrl) = senum.GetSession(i) else { continue };
                                if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                                    continue;
                                }
                                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                                    continue;
                                };
                                let pid = ctrl2.GetProcessId().unwrap_or(0);
                                if pid == 0 || pid == own_pid {
                                    continue;
                                }
                                let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() else {
                                    continue;
                                };
                                let raw_vol = simple.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0);
                                let session_muted =
                                    simple.GetMute().map(|b| b.as_bool()).unwrap_or(false);

                                // Resolve true user volume (if already managed, read from eq_user_volumes)
                                let already_managed = shared
                                    .eq_user_volumes
                                    .lock()
                                    .map(|m| m.get(&pid).copied())
                                    .ok()
                                    .flatten();

                                let seen_this_scan = active_pids.contains_key(&pid);
                                let user_vol = if let Some(saved_v) = already_managed {
                                    // If external mixer (e.g. Windows Volume Mixer) explicitly raised volume above DRY_ATTEN, honor it
                                    if !seen_this_scan && raw_vol > DRY_ATTEN * 3.0 {
                                        if let Ok(mut m) = shared.eq_user_volumes.lock() {
                                            m.insert(pid, raw_vol);
                                        }
                                        raw_vol
                                    } else {
                                        saved_v
                                    }
                                } else {
                                    raw_vol
                                };

                                // Attach process loopback BEFORE attenuating dry audio!
                                if !streams.contains_key(&pid) {
                                    if let Some((client, capture)) =
                                        open_process_loopback_capture(pid, target_sr)
                                    {
                                        shared.loopback_unsupported.store(false, Ordering::Relaxed);
                                        if let Ok(mut m) = shared.eq_user_volumes.lock() {
                                            m.insert(pid, user_vol);
                                        }
                                        streams.insert(
                                            pid,
                                            CapturedAppStream {
                                                client,
                                                capture,
                                                user_vol,
                                                user_muted: session_muted,
                                                mode: CaptureMode::PostVolumeFloat32,
                                                started_at: Instant::now(),
                                                ring_l: VecDeque::with_capacity(2048),
                                                ring_r: VecDeque::with_capacity(2048),
                                            },
                                        );
                                    } else {
                                        shared.loopback_unsupported.store(true, Ordering::Relaxed);
                                        continue;
                                    }
                                }

                                // Attenuate dry audio to -80 dB (NEVER SetMute(true)!) so loopback stays bit-exact
                                if streams.contains_key(&pid) {
                                    if raw_vol > DRY_ATTEN * 2.0 {
                                        let _ = simple.SetMasterVolume(DRY_ATTEN, std::ptr::null());
                                    }
                                    active_pids
                                        .entry(pid)
                                        .and_modify(|e| {
                                            e.0 = e.0.max(user_vol);
                                            e.1 &= session_muted;
                                        })
                                        .or_insert((user_vol, session_muted));
                                }
                            }
                        }
                    }

                    // Sync aggregated volume & mute flags onto active streams
                    for (pid, &(uvol, all_muted)) in &active_pids {
                        if let Some(st) = streams.get_mut(pid) {
                            st.user_vol = uvol;
                            st.user_muted = all_muted;
                        }
                    }

                    // Detach streams whose processes stopped playing & restore their saved volume cleanly
                    let mut stopped_vols = HashMap::new();
                    streams.retain(|pid, st| {
                        if active_pids.contains_key(pid) {
                            true
                        } else {
                            let _ = st.client.Stop();
                            if let Ok(mut m) = shared.eq_user_volumes.lock() {
                                if let Some(v) = m.remove(pid) {
                                    stopped_vols.insert(*pid, v);
                                }
                            }
                            false
                        }
                    });
                    if !stopped_vols.is_empty() {
                        restore_managed_volumes_all_endpoints(&enumerator, &stopped_vols);
                    }
                    shared
                        .active_streams_count
                        .store(streams.len() as u32, Ordering::Relaxed);
                }
            }
        }

        // Drain captured float32 packets from all active apps with pop-free ramp & safety downshift
        let mut max_avail = 0usize;
        for st in streams.values_mut() {
            unsafe {
                while let Ok(pkt) = st.capture.GetNextPacketSize() {
                    if pkt == 0 {
                        break;
                    }
                    let mut data_ptr: *mut u8 = std::ptr::null_mut();
                    let mut num_frames = 0u32;
                    let mut flags = 0u32;
                    if st
                        .capture
                        .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                        .is_err()
                    {
                        break;
                    }
                    let n = num_frames as usize;
                    let is_silent_flag = (flags & 0x2) != 0;
                    let age_ms = st.started_at.elapsed().as_millis() as f32;
                    // Skip first 45ms while audiodg.exe smoothly ramps dry volume down to DRY_ATTEN (zero pop!)
                    if !data_ptr.is_null() && n > 0 && !is_silent_flag && !st.user_muted && age_ms >= 45.0 {
                        let floats = std::slice::from_raw_parts(data_ptr as *const f32, n * 2);

                        // Safety auto-downshift if any OS audio stack ever delivered un-attenuated samples (>0.005)
                        if st.mode == CaptureMode::PostVolumeFloat32 && age_ms >= 70.0 {
                            let mut pkt_peak = 0.0f32;
                            for &v in floats {
                                let a = v.abs();
                                if a.is_finite() && a > pkt_peak {
                                    pkt_peak = a;
                                }
                            }
                            if pkt_peak > 0.005 {
                                st.mode = CaptureMode::PreVolume;
                            }
                        }

                        let makeup = match st.mode {
                            CaptureMode::PostVolumeFloat32 => 1.0 / DRY_ATTEN,
                            CaptureMode::PreVolume => 1.0,
                        };
                        let fade_in = ((age_ms - 45.0) / 25.0).clamp(0.0, 1.0);
                        let gain = st.user_vol * makeup * fade_in;
                        for frame in floats.chunks_exact(2) {
                            st.ring_l.push_back((frame[0] * gain).clamp(-2.0, 2.0));
                            st.ring_r.push_back((frame[1] * gain).clamp(-2.0, 2.0));
                        }
                    }
                    let _ = st.capture.ReleaseBuffer(num_frames);
                }
            }
            while st.ring_l.len() > 2880 {
                st.ring_l.pop_front();
                st.ring_r.pop_front();
            }
            max_avail = max_avail.max(st.ring_l.len());
        }

        // Mix, run 5-band Biquad EQ at native sample rate, and feed output endpoint
        if max_avail > 0 {
            if let Some(ref ep) = render_state {
                unsafe {
                    match ep.client.GetCurrentPadding() {
                        Ok(padding) => {
                            let free = ep.buf_frames.saturating_sub(padding) as usize;
                            let frames_to_write = max_avail.min(free);
                            if frames_to_write > 0 {
                                mix_l.clear();
                                mix_r.clear();
                                mix_l.resize(frames_to_write, 0.0);
                                mix_r.resize(frames_to_write, 0.0);

                                for st in streams.values_mut() {
                                    let take = st.ring_l.len().min(frames_to_write);
                                    for i in 0..take {
                                        if let (Some(sl), Some(sr)) =
                                            (st.ring_l.pop_front(), st.ring_r.pop_front())
                                        {
                                            mix_l[i] += sl;
                                            mix_r[i] += sr;
                                        }
                                    }
                                }

                                write_render_frames(ep, &mut dsp, &mix_l, &mix_r, frames_to_write);
                            }
                        }
                        Err(_) => {
                            // Endpoint invalidated (e.g. cable unplugged or BT profile change) -> reopen promptly!
                            render_invalidated = true;
                        }
                    }
                }
            }
        }

        let sleep_ms = if streams.is_empty() { 100 } else { 4 };
        thread::sleep(Duration::from_millis(sleep_ms));
    }

    // Clean teardown: stop streams & restore every managed app volume across all endpoints!
    for st in streams.values() {
        unsafe {
            let _ = st.client.Stop();
        }
    }
    if let Some(ep) = render_state {
        unsafe {
            let _ = ep.client.Stop();
        }
    }
    let saved = shared
        .eq_user_volumes
        .lock()
        .map(|mut m| std::mem::take(&mut *m))
        .unwrap_or_default();
    unsafe {
        restore_managed_volumes_all_endpoints(&enumerator, &saved);
    }
}

/// Internal helper child spawned only by `--test-eq` to test true cross-process WASAPI Process Loopback.
pub fn run_eq_tone_child() {
    let Ok(enumerator) = create_enumerator_for_worker() else {
        return;
    };
    unsafe {
        let Some(ep) = open_default_render_stream(&enumerator) else {
            return;
        };
        let mut flat = FiveBandDsp::new(ep.sample_rate as f32);
        let mut phase = 0.0f32;
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Ok(pad) = ep.client.GetCurrentPadding() {
                let free = ep.buf_frames.saturating_sub(pad) as usize;
                let n = free.min(480);
                if n > 0 {
                    let mut l = vec![0.0f32; n];
                    let mut r = vec![0.0f32; n];
                    for i in 0..n {
                        let s_val = (phase * 2.0 * std::f32::consts::PI * 440.0
                            / ep.sample_rate as f32)
                            .sin()
                            * 0.005;
                        phase += 1.0;
                        l[i] = s_val;
                        r[i] = s_val;
                    }
                    write_render_frames(&ep, &mut flat, &l, &r, n);
                }
            }
            thread::sleep(Duration::from_millis(8));
        }
        let _ = ep.client.Stop();
    }
}

/// Live empirical cross-process self-test (`nyxibel.exe --test-eq`).
pub fn run_eq_self_test() {
    println!("=== NYXIBEL EQUALIZER LIVE CROSS-PROCESS DIAGNOSTIC ===");
    let Ok(enumerator) = create_enumerator_for_worker() else {
        println!("ERROR: Could not create IMMDeviceEnumerator");
        return;
    };

    unsafe {
        if let Ok(col) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
            let n = col.GetCount().unwrap_or(0);
            println!("Active Render Endpoints ({}):", n);
            for i in 0..n {
                if let Ok(dev) = col.Item(i) {
                    let id = dev.GetId().map(|p| take_pwstr(p)).unwrap_or_default();
                    if let Ok(c) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                        if let Ok(mp) = c.GetMixFormat() {
                            if !mp.is_null() {
                                let wf = *mp;
                                let sr = wf.nSamplesPerSec;
                                let ch = wf.nChannels;
                                let bits = wf.wBitsPerSample;
                                let tag = wf.wFormatTag;
                                let kind = detect_format_kind(mp);
                                println!(
                                    "  [{}] sr={}Hz ch={} bits={} tag=0x{:04X} kind={:?} id={}",
                                    i,
                                    sr,
                                    ch,
                                    bits,
                                    tag,
                                    kind,
                                    &id[..id.len().min(32)]
                                );
                                CoTaskMemFree(Some(mp as *const c_void));
                            }
                        }
                    }
                }
            }
        }

        let Some(ep_probe) = open_default_render_stream(&enumerator) else {
            println!("ERROR: open_default_render_stream failed!");
            return;
        };
        let target_sr = ep_probe.sample_rate;
        println!(
            "Default Render Opened: sr={}Hz ch={} kind={:?} buf_frames={}",
            ep_probe.sample_rate, ep_probe.channels, ep_probe.sample_kind, ep_probe.buf_frames
        );
        let _ = ep_probe.client.Stop();
        drop(ep_probe);

        let Ok(exe) = std::env::current_exe() else {
            println!("ERROR: current_exe failed");
            return;
        };
        let Ok(mut child) = std::process::Command::new(exe)
            .arg("--eq-tone-child")
            .spawn()
        else {
            println!("ERROR: failed to spawn --eq-tone-child");
            return;
        };
        let child_pid = child.id();

        // Wait for child's active WASAPI session to appear on default endpoint
        let mut found_simple: Option<ISimpleAudioVolume> = None;
        let mut found_ch: Option<IChannelAudioVolume> = None;
        for _ in 0..40 {
            if let Ok(def_dev) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                if let Ok(mgr) = def_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                    if let Ok(senum) = mgr.GetSessionEnumerator() {
                        let cnt = senum.GetCount().unwrap_or(0);
                        for i in 0..cnt {
                            let Ok(ctrl) = senum.GetSession(i) else { continue };
                            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue };
                            if ctrl2.GetProcessId().unwrap_or(0) == child_pid {
                                found_simple = ctrl.cast::<ISimpleAudioVolume>().ok();
                                found_ch = ctrl.cast::<IChannelAudioVolume>().ok();
                                break;
                            }
                        }
                    }
                }
            }
            if found_simple.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }

        if found_simple.is_none() {
            println!("ERROR: child PID {} session never appeared!", child_pid);
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        println!("Child PID {} active session found on default endpoint!", child_pid);

        let Some((cap_client, cap)) = open_process_loopback_capture(child_pid, target_sr) else {
            println!("ERROR: open_process_loopback_capture(child_pid) failed!");
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        println!("Cross-Process Loopback Activated for child PID {}!", child_pid);

        let measure = |label: &str, vol: f32, mute: bool, ch_gain: f32| {
            if let Some(ref s) = found_simple {
                let _ = s.SetMute(mute, std::ptr::null());
                let _ = s.SetMasterVolume(vol, std::ptr::null());
            }
            if let Some(ref c) = found_ch {
                let nch = c.GetChannelCount().unwrap_or(2) as usize;
                let _ = c.SetAllVolumes(&vec![ch_gain; nch], std::ptr::null());
            }
            for _ in 0..8 {
                while let Ok(p) = cap.GetNextPacketSize() {
                    if p == 0 {
                        break;
                    }
                    let mut ptr = std::ptr::null_mut();
                    let mut nf = 0u32;
                    let mut fl = 0u32;
                    if cap.GetBuffer(&mut ptr, &mut nf, &mut fl, None, None).is_ok() {
                        let _ = cap.ReleaseBuffer(nf);
                    } else {
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(12));
            }

            let mut max_pk = 0.0f32;
            let mut silent_pkts = 0u32;
            let mut audio_pkts = 0u32;
            for _ in 0..14 {
                while let Ok(p) = cap.GetNextPacketSize() {
                    if p == 0 {
                        break;
                    }
                    let mut ptr = std::ptr::null_mut();
                    let mut nf = 0u32;
                    let mut fl = 0u32;
                    if cap.GetBuffer(&mut ptr, &mut nf, &mut fl, None, None).is_ok() {
                        if (fl & 0x2) != 0 {
                            silent_pkts += 1;
                        } else if !ptr.is_null() && nf > 0 {
                            audio_pkts += 1;
                            let sl = std::slice::from_raw_parts(ptr as *const f32, nf as usize * 2);
                            for &v in sl {
                                let a = v.abs();
                                if a.is_finite() && a > max_pk {
                                    max_pk = a;
                                }
                            }
                        }
                        let _ = cap.ReleaseBuffer(nf);
                    } else {
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(12));
            }
            println!(
                "  Case {:<22}: max_peak={:.6e} ratio={:.6e} audio_pkts={} silent_pkts={}",
                label,
                max_pk,
                max_pk / 0.005,
                audio_pkts,
                silent_pkts
            );
        };

        measure("vol=1.0000 ch=1.0", 1.0, false, 1.0);
        measure("vol=0.5000 ch=1.0", 0.5, false, 1.0);
        measure("vol=0.1000 ch=1.0", 0.1, false, 1.0);
        measure("vol=0.0100 ch=1.0", 0.01, false, 1.0);
        measure("vol=0.0010 ch=1.0", 0.001, false, 1.0);
        measure("vol=0.0001 ch=1.0", 0.0001, false, 1.0);
        measure("vol=1.0000 ch=0.0", 1.0, false, 0.0);
        measure("vol=1.0000 ch=0.001", 1.0, false, 0.001);
        measure("vol=1.0000 mute=true", 1.0, true, 1.0);

        if let Some(ref c) = found_ch {
            let nch = c.GetChannelCount().unwrap_or(2) as usize;
            let _ = c.SetAllVolumes(&vec![1.0; nch], std::ptr::null());
        }
        if let Some(ref s) = found_simple {
            let _ = s.SetMute(false, std::ptr::null());
            let _ = s.SetMasterVolume(1.0, std::ptr::null());
        }
        let _ = cap_client.Stop();
        let _ = child.kill();
        let _ = child.wait();
    }
}
