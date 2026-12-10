//! Audio endpoints, the part that does not call Windows: the protocol's `transport` from the
//! endpoint's bus and form factor, whether an output is a headset (echo cancellation is then
//! off), and which microphone a selection opens.
//!
//! `id` is the endpoint id (`{0.0.1.00000000}.{…}`), stable from one plug-in to the next, as
//! the Core Audio UID on macOS.

use steno_protocol::AudioDevice;

/// `EndpointFormFactor` values (`PKEY_AudioEndpoint_FormFactor`).
pub mod form_factor {
    pub const REMOTE_NETWORK_DEVICE: u32 = 0;
    pub const SPEAKERS: u32 = 1;
    pub const LINE_LEVEL: u32 = 2;
    pub const HEADPHONES: u32 = 3;
    pub const MICROPHONE: u32 = 4;
    pub const HEADSET: u32 = 5;
    pub const HANDSET: u32 = 6;
    pub const UNKNOWN_DIGITAL_PASSTHROUGH: u32 = 7;
    pub const SPDIF: u32 = 8;
    pub const DIGITAL_AUDIO_DISPLAY_DEVICE: u32 = 9;
}

/// `builtin | usb | bluetooth | virtual | aggregate | other`, from the enumerator that created
/// the endpoint's device (`PKEY_Device_EnumeratorName`: `USB`, `BTHENUM`, `HDAUDIO`…) and its
/// form factor.
pub fn transport(enumerator: Option<&str>, ff: Option<u32>) -> &'static str {
    let e = enumerator.unwrap_or("").to_ascii_uppercase();
    if e.starts_with("BTH") || e == "BLUETOOTH" {
        return "bluetooth";
    }
    if e == "USB" {
        return "usb";
    }
    if ff == Some(form_factor::REMOTE_NETWORK_DEVICE) || ["SWD", "ROOT", "MMDEVAPI", "SW", "VIRTUAL"].contains(&e.as_str()) {
        return "virtual";
    }
    if ff == Some(form_factor::DIGITAL_AUDIO_DISPLAY_DEVICE) || ff == Some(form_factor::SPDIF) {
        return "other";
    }
    if ["HDAUDIO", "INTELAUDIO", "ACPI", "PCI", "SOUNDWIRE", "SDW"].contains(&e.as_str()) {
        return "builtin";
    }
    "other"
}

/// Headphones or headset (`Some(true)`), loudspeakers (`Some(false)`), or not known (`None`,
/// treated as loudspeakers). A Bluetooth output without a known form factor is assumed to be
/// headphones, as on Linux.
pub fn is_headphones(ff: Option<u32>, transport: &str) -> Option<bool> {
    match ff {
        Some(form_factor::HEADPHONES | form_factor::HEADSET | form_factor::HANDSET) => Some(true),
        Some(
            form_factor::SPEAKERS
            | form_factor::LINE_LEVEL
            | form_factor::SPDIF
            | form_factor::DIGITAL_AUDIO_DISPLAY_DEVICE
            | form_factor::REMOTE_NETWORK_DEVICE,
        ) => Some(false),
        _ if transport == "bluetooth" => Some(true),
        _ => None,
    }
}

/// The microphone a session opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputChoice {
    /// The chosen microphone, by endpoint id.
    Device(String),
    /// The system's default microphone, following its changes. `missing` is the chosen one
    /// when it is not plugged in (`device_missing`).
    Default { missing: Option<String> },
}

/// `wanted` (`None` = default) against the microphones present.
pub fn choose_input(wanted: Option<&str>, inputs: &[AudioDevice]) -> InputChoice {
    match wanted {
        None => InputChoice::Default { missing: None },
        Some(id) if inputs.iter().any(|d| d.id == id) => InputChoice::Device(id.to_string()),
        Some(id) => InputChoice::Default { missing: Some(id.to_string()) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use form_factor as ff;

    #[test]
    fn transports() {
        assert_eq!(transport(Some("BTHENUM"), Some(ff::HEADSET)), "bluetooth");
        assert_eq!(transport(Some("BTHHFENUM"), None), "bluetooth");
        assert_eq!(transport(Some("USB"), Some(ff::HEADSET)), "usb");
        assert_eq!(transport(Some("HDAUDIO"), Some(ff::SPEAKERS)), "builtin");
        assert_eq!(transport(Some("INTELAUDIO"), Some(ff::MICROPHONE)), "builtin");
        // HDMI or DisplayPort audio of the graphics card is on the HD Audio bus too.
        assert_eq!(transport(Some("HDAUDIO"), Some(ff::DIGITAL_AUDIO_DISPLAY_DEVICE)), "other");
        assert_eq!(transport(Some("SWD"), Some(ff::SPEAKERS)), "virtual");
        assert_eq!(transport(Some("ROOT"), None), "virtual");
        assert_eq!(transport(None, Some(ff::REMOTE_NETWORK_DEVICE)), "virtual");
        assert_eq!(transport(None, None), "other");
        assert_eq!(transport(Some("usb"), None), "usb", "case is ignored");
    }

    #[test]
    fn headsets() {
        assert_eq!(is_headphones(Some(ff::HEADPHONES), "usb"), Some(true));
        assert_eq!(is_headphones(Some(ff::HEADSET), "bluetooth"), Some(true));
        assert_eq!(is_headphones(Some(ff::SPEAKERS), "builtin"), Some(false));
        // A Bluetooth speaker says so; a Bluetooth output that says nothing is taken for headphones.
        assert_eq!(is_headphones(Some(ff::SPEAKERS), "bluetooth"), Some(false));
        assert_eq!(is_headphones(None, "bluetooth"), Some(true));
        assert_eq!(is_headphones(Some(10), "builtin"), None);
        assert_eq!(is_headphones(None, "other"), None);
    }

    #[test]
    fn microphone_choice() {
        let mic = |id: &str| AudioDevice { id: id.into(), name: id.into(), default: false, transport: "usb".into() };
        let inputs = [mic("{0.0.1.00000000}.{aa}"), mic("{0.0.1.00000000}.{bb}")];
        assert_eq!(choose_input(None, &inputs), InputChoice::Default { missing: None });
        assert_eq!(choose_input(Some("{0.0.1.00000000}.{bb}"), &inputs), InputChoice::Device("{0.0.1.00000000}.{bb}".into()));
        assert_eq!(
            choose_input(Some("{0.0.1.00000000}.{cc}"), &inputs),
            InputChoice::Default { missing: Some("{0.0.1.00000000}.{cc}".into()) }
        );
        assert_eq!(choose_input(Some("x"), &[]), InputChoice::Default { missing: Some("x".into()) });
    }
}
