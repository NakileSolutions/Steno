//! Périphériques audio : type de transport d'après les propriétés PulseAudio / PipeWire, tri
//! stable (défaut d'abord, puis nom en ordre naturel, puis identifiant), et signal sonore.
//!
//! L'identifiant (`id`) est le nom du nœud PulseAudio (`alsa_input.usb-…`), stable d'un
//! branchement à l'autre, comme l'UID Core Audio sur macOS.
//!
//! The order, the cleaning of the lists and the sound signal do not depend on the system: they
//! are in `steno_audio_common::devices`, re-exported here.

pub(crate) use steno_audio_common::devices::{TONE_RATE, cleaned, detect_tone};

/// Propriétés utiles d'une source ou d'un puits.
#[derive(Debug, Clone, Default)]
pub(crate) struct NodeProps {
    pub name: String,
    pub bus: Option<String>,
    pub api: Option<String>,
    pub form_factor: Option<String>,
    pub class: Option<String>,
    pub driver: Option<String>,
    pub profile: Option<String>,
}

/// `builtin | usb | bluetooth | virtual | aggregate | other`.
pub(crate) fn transport(p: &NodeProps) -> &'static str {
    let lower = |o: &Option<String>| o.as_deref().unwrap_or("").to_lowercase();
    let (bus, api, ff, class, driver, profile, name) =
        (lower(&p.bus), lower(&p.api), lower(&p.form_factor), lower(&p.class), lower(&p.driver), lower(&p.profile), p.name.to_lowercase());
    if driver.contains("combine") || name.contains("combined") {
        return "aggregate";
    }
    if bus == "bluetooth" || api.starts_with("bluez") || name.starts_with("bluez_") {
        return "bluetooth";
    }
    if bus == "usb" || name.contains(".usb-") {
        return "usb";
    }
    if class == "filter"
        || class == "abstract"
        || driver.contains("null")
        || driver.contains("virtual")
        || driver.contains("echo-cancel")
        || name.contains("echo-cancel")
        || name.contains("null")
    {
        return "virtual";
    }
    if name.contains("hdmi") || profile.contains("hdmi") || name.contains("displayport") {
        return "other";
    }
    if ff == "internal" || bus == "pci" || bus == "platform" || bus == "isa" || name.starts_with("alsa_") {
        return "builtin";
    }
    "other"
}

/// Headphones or headset: active port "headphones" / "headset" (jack), then the device type
/// (`device.form_factor`), which wins over the transport: a Bluetooth speaker is a loudspeaker.
/// Only a Bluetooth output that publishes no known form factor is assumed to be headphones.
pub(crate) fn is_headphones(p: &NodeProps, active_port: Option<&str>) -> bool {
    let port = active_port.unwrap_or("").to_lowercase();
    if port.contains("headphone") || port.contains("headset") || port.contains("hands-free") || port.contains("handsfree") {
        return true;
    }
    // Without `device.form_factor`, PulseAudio's Bluetooth port name still carries the device
    // type (`speaker-output`, `headset-output`…).
    let ff = p.form_factor.as_deref().map(str::to_lowercase).unwrap_or_else(|| port.strip_suffix("-output").unwrap_or("").to_string());
    match ff.as_str() {
        "headphone" | "headset" | "hands-free" | "handset" => true,
        "speaker" | "computer" | "hifi" | "portable" | "car" | "tv" | "internal" | "webcam" => false,
        _ => transport(p) == "bluetooth",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transports() {
        let p = |name: &str, bus: Option<&str>, api: Option<&str>| NodeProps {
            name: name.into(),
            bus: bus.map(String::from),
            api: api.map(String::from),
            ..Default::default()
        };
        assert_eq!(transport(&p("alsa_input.pci-0000_00_1f.3.analog-stereo", Some("pci"), Some("alsa"))), "builtin");
        assert_eq!(transport(&p("alsa_input.usb-Jabra_Evolve-00.mono-fallback", Some("usb"), None)), "usb");
        assert_eq!(transport(&p("bluez_input.AA_BB", None, Some("bluez5"))), "bluetooth");
        assert_eq!(transport(&p("alsa_output.pci-0000_01_00.1.hdmi-stereo", Some("pci"), None)), "other");
        assert_eq!(
            transport(&NodeProps { name: "steno_null".into(), driver: Some("module-null-sink.c".into()), ..Default::default() }),
            "virtual"
        );
        assert_eq!(
            transport(&NodeProps { name: "x".into(), driver: Some("module-combine-sink.c".into()), ..Default::default() }),
            "aggregate"
        );
    }

    #[test]
    fn casques() {
        let internal =
            NodeProps { name: "alsa_output.pci-0000_00_1f.3.analog-stereo".into(), bus: Some("pci".into()), ..Default::default() };
        assert!(!is_headphones(&internal, Some("analog-output-speaker")));
        assert!(is_headphones(&internal, Some("analog-output-headphones")));
        assert!(is_headphones(&NodeProps { name: "bluez_output.AA_BB.1".into(), api: Some("bluez5".into()), ..Default::default() }, None));
        // Bluetooth: the form factor wins over the transport (speakers keep echo cancellation).
        let bt = |ff: &str| NodeProps {
            name: "bluez_output.AA_BB.1".into(),
            api: Some("bluez5".into()),
            form_factor: Some(ff.into()),
            ..Default::default()
        };
        for speaker in ["speaker", "Speaker", "portable", "hifi", "car", "tv", "computer"] {
            assert!(!is_headphones(&bt(speaker), None), "{speaker}");
            assert!(!is_headphones(&bt(speaker), Some("speaker-output")), "{speaker}");
        }
        for headset in ["headset", "headphone", "hands-free", "handset"] {
            assert!(is_headphones(&bt(headset), None), "{headset}");
        }
        assert!(is_headphones(&bt("unknown"), None));
        // PulseAudio names a Bluetooth output port after the device type.
        let bare = NodeProps { name: "bluez_sink.AA_BB.a2dp_sink".into(), bus: Some("bluetooth".into()), ..Default::default() };
        assert!(is_headphones(&bare, Some("headset-output")));
        assert!(is_headphones(&bare, Some("handsfree-output")));
        assert!(!is_headphones(&bare, Some("speaker-output")));
        assert!(is_headphones(&bare, Some("bluetooth-output")));
        assert!(is_headphones(&bare, None));
        assert!(is_headphones(
            &NodeProps {
                name: "alsa_output.usb-Jabra".into(),
                bus: Some("usb".into()),
                form_factor: Some("headset".into()),
                ..Default::default()
            },
            None
        ));
        assert!(!is_headphones(
            &NodeProps {
                name: "alsa_output.usb-Speaker".into(),
                bus: Some("usb".into()),
                form_factor: Some("speaker".into()),
                ..Default::default()
            },
            None
        ));
    }
}
