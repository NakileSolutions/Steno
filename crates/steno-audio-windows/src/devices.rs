//! Audio endpoints on Windows: the `devices` lists, the default output's type (echo
//! cancellation), change notifications, and the audio sessions' meters (the silence fallback).

use std::collections::HashMap;

use crossbeam_channel::Sender;
use steno_audio_common::devices::cleaned;
use steno_protocol::AudioDevice;
use wasapi::{Device, DeviceEnumerator, DeviceEventCallbacks, DeviceEventRegistration, Direction, SessionState};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_EnumeratorName;
use windows::Win32::Media::Audio::{IMMDevice, PKEY_AudioEndpoint_FormFactor};
use windows::Win32::System::Com::STGM_READ;
use windows::core::BSTR;

use crate::endpoints;

/// The lists the protocol sends, and what the session needs to know about the default output.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DeviceSnapshot {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
    /// The default output is headphones or a headset (`None`: not known).
    pub default_output_headphones: Option<bool>,
}

/// What an endpoint's property store says about its hardware.
#[derive(Debug, Clone, Default)]
struct EndpointProps {
    form_factor: Option<u32>,
    enumerator: Option<String>,
}

/// Reads the endpoint's form factor and bus. Missing or unreadable properties are `None`.
#[expect(unsafe_code, reason = "IPropertyStore, which wasapi does not wrap for these keys, is only reachable through unsafe COM calls")]
fn endpoint_props(device: &IMMDevice) -> EndpointProps {
    // SAFETY: `device` is a live IMMDevice that wasapi created on this thread's apartment (the
    // multithreaded one), and STGM_READ asks for a read-only store; the call takes no raw pointer.
    let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else { return EndpointProps::default() };
    // SAFETY: `store` is the live property store opened above, and the key points to a static
    // PROPERTYKEY. The returned PROPVARIANT is owned here and cleared by its Drop.
    let form_factor = unsafe { store.GetValue(&PKEY_AudioEndpoint_FormFactor) }.ok().and_then(|v| u32::try_from(&v).ok());
    // SAFETY: as above, with another static key.
    let enumerator =
        unsafe { store.GetValue(&PKEY_Device_EnumeratorName) }.ok().and_then(|v| BSTR::try_from(&v).ok()).map(|b| b.to_string());
    EndpointProps { form_factor, enumerator: enumerator.filter(|e| !e.is_empty()) }
}

fn describe(device: &Device, default_id: Option<&str>) -> Option<(AudioDevice, Option<bool>)> {
    let id = device.get_id().ok()?;
    let name = device.get_friendlyname().unwrap_or_else(|_| id.clone());
    let props = endpoint_props(device.as_immdevice());
    let transport = endpoints::transport(props.enumerator.as_deref(), props.form_factor);
    let headphones = endpoints::is_headphones(props.form_factor, transport);
    let default = default_id == Some(id.as_str());
    Some((AudioDevice { id, name, default, transport: transport.into() }, headphones))
}

/// The active microphones and outputs, default first. COM must be initialised on this thread.
pub(crate) fn snapshot() -> anyhow::Result<DeviceSnapshot> {
    let enumerator = DeviceEnumerator::new()?;
    let mut out = DeviceSnapshot::default();
    for direction in [Direction::Capture, Direction::Render] {
        let default_id = enumerator.get_default_device(direction).and_then(|d| d.get_id()).ok();
        let mut list = Vec::new();
        for device in &enumerator.get_device_collection(direction)? {
            let Ok(device) = device else { continue };
            let Some((d, headphones)) = describe(&device, default_id.as_deref()) else { continue };
            if direction == Direction::Render && d.default {
                out.default_output_headphones = headphones;
            }
            list.push(d);
        }
        match direction {
            Direction::Capture => out.inputs = cleaned(list),
            Direction::Render => out.outputs = cleaned(list),
        }
    }
    Ok(out)
}

/// Something changed in the device lists (plugged, unplugged, enabled, new default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DevicesChanged;

/// Registers for device changes: each one sends [`DevicesChanged`] (the controller debounces
/// them). The registration ends when the returned value is dropped.
pub(crate) fn watch(tx: Sender<DevicesChanged>) -> anyhow::Result<DeviceEventRegistration> {
    let enumerator = DeviceEnumerator::new()?;
    let mut callbacks = DeviceEventCallbacks::new();
    let send = move || {
        let _ = tx.send(DevicesChanged);
    };
    let (a, r, s, d) = (send.clone(), send.clone(), send.clone(), send);
    callbacks.set_device_added_callback(move |_| a());
    callbacks.set_device_removed_callback(move |_| r());
    callbacks.set_device_state_callback(move |_, _| s());
    callbacks.set_default_device_callback(move |_, _, _| d());
    Ok(enumerator.register_notification_callback(callbacks)?)
}

/// One active audio session on an output: the process that plays, and how loud right now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SessionMeter {
    pub pid: u32,
    pub peak: f32,
    pub device_id: String,
}

/// The meters of every active playback session, and of every output (by endpoint id).
pub(crate) fn meters() -> anyhow::Result<(Vec<SessionMeter>, HashMap<String, f32>)> {
    let enumerator = DeviceEnumerator::new()?;
    let mut sessions = Vec::new();
    let mut devices = HashMap::new();
    for device in &enumerator.get_device_collection(Direction::Render)? {
        let Ok(device) = device else { continue };
        let Ok(id) = device.get_id() else { continue };
        if let Ok(peak) = device.get_audiometerinformation().and_then(|m| m.get_peak_value()) {
            devices.insert(id.clone(), peak);
        }
        let Ok(list) = device.get_iaudiosessionmanager().and_then(|m| m.get_audiosessionenumerator()) else { continue };
        for control in &list {
            let Ok(control) = control else { continue };
            if control.get_state().ok() != Some(SessionState::Active) {
                continue;
            }
            let (Ok(pid), Ok(peak)) = (control.get_process_id(), control.get_audiometerinformation().and_then(|m| m.get_peak_value()))
            else {
                continue;
            };
            sessions.push(SessionMeter { pid, peak, device_id: id.clone() });
        }
    }
    Ok((sessions, devices))
}

/// The default output's endpoint id.
pub(crate) fn default_output_id() -> Option<String> {
    DeviceEnumerator::new().and_then(|e| e.get_default_device(Direction::Render)).and_then(|d| d.get_id()).ok()
}

/// A process that records a microphone right now: an active audio session on a capture
/// endpoint (`IAudioSessionManager2`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordingSession {
    pub pid: u32,
    /// The microphone's name, for the diagnostics.
    pub device: String,
}

/// The active capture sessions of every active microphone. A session shared by several
/// processes has no single process id and is skipped. COM must be initialised on this thread.
pub(crate) fn recording_sessions() -> anyhow::Result<Vec<RecordingSession>> {
    let enumerator = DeviceEnumerator::new()?;
    let mut out = Vec::new();
    for device in &enumerator.get_device_collection(Direction::Capture)? {
        let Ok(device) = device else { continue };
        let Ok(list) = device.get_iaudiosessionmanager().and_then(|m| m.get_audiosessionenumerator()) else { continue };
        let mut name: Option<String> = None;
        for control in &list {
            let Ok(control) = control else { continue };
            if control.get_state().ok() != Some(SessionState::Active) {
                continue;
            }
            let Ok(pid) = control.get_process_id() else { continue };
            let device = name.get_or_insert_with(|| device.get_friendlyname().unwrap_or_default()).clone();
            out.push(RecordingSession { pid, device });
        }
    }
    Ok(out)
}
