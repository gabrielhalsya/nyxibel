use std::ffi::c_void;
use windows::core::{IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, ERole};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

/// CLSID for `CPolicyConfigClient` in `AudioSes.dll` (Windows 10 & Windows 11)
pub const CLSID_POLICY_CONFIG_CLIENT: GUID =
    GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[repr(transparent)]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IPolicyConfig(IUnknown);

#[repr(C)]
#[allow(non_snake_case)]
pub struct IPolicyConfig_Vtbl {
    pub base__: IUnknown_Vtbl,
    pub GetMixFormat: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> HRESULT,
    pub GetDeviceFormat:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut c_void) -> HRESULT,
    pub ResetDeviceFormat: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
    pub SetDeviceFormat:
        unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void, *const c_void) -> HRESULT,
    pub GetProcessingPeriod:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64, *mut i64) -> HRESULT,
    pub SetProcessingPeriod: unsafe extern "system" fn(*mut c_void, PCWSTR, *const i64) -> HRESULT,
    pub GetShareMode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
    pub SetShareMode: unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void) -> HRESULT,
    pub GetPropertyValue:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const c_void, *mut c_void) -> HRESULT,
    pub SetPropertyValue:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const c_void, *const c_void) -> HRESULT,
    pub SetDefaultEndpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
    pub SetEndpointVisibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
}

unsafe impl Interface for IPolicyConfig {
    type Vtable = IPolicyConfig_Vtbl;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}

impl IPolicyConfig {
    pub unsafe fn set_default_endpoint(
        &self,
        device_id: PCWSTR,
        role: ERole,
    ) -> windows::core::Result<()> {
        ((*self.vtable()).SetDefaultEndpoint)(self.as_raw(), device_id, role).ok()
    }
}

/// Switches Windows 10 / 11 default audio endpoint (both playback Output and recording Input)
/// across Console, Multimedia, and Communications roles at standard user level (non-admin).
pub fn set_default_endpoint_all_roles(device_id: &str) -> windows::core::Result<()> {
    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    let pcwstr = PCWSTR(wide.as_ptr());

    unsafe {
        let policy: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        policy.set_default_endpoint(pcwstr, eConsole)?;
        let _ = policy.set_default_endpoint(pcwstr, eMultimedia);
        let _ = policy.set_default_endpoint(pcwstr, eCommunications);
    }
    Ok(())
}

pub fn set_default_output_device(device_id: &str) -> windows::core::Result<()> {
    set_default_endpoint_all_roles(device_id)
}

pub fn set_default_input_device(device_id: &str) -> windows::core::Result<()> {
    set_default_endpoint_all_roles(device_id)
}
