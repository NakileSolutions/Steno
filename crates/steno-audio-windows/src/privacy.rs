//! The microphone permission, from Windows' privacy settings (Settings › Privacy & security ›
//! Microphone). Desktop apps have no per-app prompt: three switches decide, each stored as the
//! `Value` string (`Allow` / `Deny`) of a registry key under
//! `Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone`:
//! the device-wide switch (`HKLM`, set by an administrator or a policy), the user's « Microphone
//! access », and the user's « Let desktop apps access your microphone » (`NonPackaged` subkey).

use steno_protocol::PermissionValue;

/// The consent store key, under `HKLM` and `HKCU`.
pub const CONSENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
/// Desktop (non-packaged) apps, under the user's key.
pub const DESKTOP_APPS_SUBKEY: &str = "NonPackaged";

/// The three switches as read (`None` when a value is absent or unreadable): any `Deny` refuses
/// the microphone; otherwise one readable value is enough to say it is allowed (Windows allows
/// by default); nothing readable is `unknown`.
pub fn microphone(machine: Option<&str>, user: Option<&str>, desktop_apps: Option<&str>) -> PermissionValue {
    let values = [machine, user, desktop_apps];
    if values.iter().flatten().any(|v| v.trim().eq_ignore_ascii_case("deny")) {
        PermissionValue::Denied
    } else if values.iter().flatten().next().is_some() {
        PermissionValue::Granted
    } else {
        PermissionValue::Unknown
    }
}

/// The settings page `request_permission` opens for the microphone.
pub const MICROPHONE_SETTINGS: &str = "ms-settings:privacy-microphone";

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionValue::*;

    #[test]
    fn microphone_switches() {
        assert_eq!(microphone(Some("Allow"), Some("Allow"), Some("Allow")), Granted);
        assert_eq!(microphone(None, Some("Allow"), None), Granted, "desktop apps allowed by default");
        assert_eq!(microphone(Some("Deny"), Some("Allow"), Some("Allow")), Denied, "turned off for the device");
        assert_eq!(microphone(Some("Allow"), Some("Deny"), None), Denied);
        assert_eq!(microphone(None, Some("Allow"), Some("deny")), Denied, "desktop apps turned off");
        assert_eq!(microphone(None, None, None), Unknown);
        assert_eq!(microphone(Some("Prompt"), None, None), Granted, "an unknown value is not a refusal");
    }
}
