//! Audio inputs and outputs of the PC, and news of any change among them.

use crate::levels::friendly_name;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{PCWSTR, Result, implement};

/// `OnChange` runs on a Windows audio thread: calling the audio API from there can deadlock.
#[implement(IMMNotificationClient)]
struct Callback<F: Fn() + Send + Sync + 'static>(F);

impl<F: Fn() + Send + Sync + 'static> IMMNotificationClient_Impl for Callback_Impl<F> {
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        (self.0)();
        Ok(())
    }
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        (self.0)();
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        (self.0)();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        (self.0)();
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub struct Devices {
    pub all: IMMDeviceEnumerator,
    callback: IMMNotificationClient,
}

impl Devices {
    /// Needs COM on the thread. `changed` may only pass the news on, to another thread.
    pub fn watch(changed: impl Fn() + Send + Sync + 'static) -> Result<Devices> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let callback: IMMNotificationClient = Callback(changed).into();
            all.RegisterEndpointNotificationCallback(&callback)?;
            Ok(Devices { all, callback })
        }
    }

    /// Those plugged in and turned on.
    pub fn active(&self, flow: EDataFlow) -> Result<Vec<IMMDevice>> {
        unsafe {
            let found = self.all.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            (0..found.GetCount()?).map(|i| found.Item(i)).collect()
        }
    }

    pub fn default_id(&self, flow: EDataFlow) -> Option<String> {
        id(&unsafe { self.all.GetDefaultAudioEndpoint(flow, eConsole) }.ok()?).ok()
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        let _ = unsafe {
            self.all
                .UnregisterEndpointNotificationCallback(&self.callback)
        };
    }
}

pub fn id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(id)
    }
}

pub fn name(device: &IMMDevice) -> String {
    friendly_name(device).unwrap_or_default()
}
