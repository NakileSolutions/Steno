//! Périphériques audio, the system-independent part: stable order (default first, then name in
//! natural order, then id), cleaning of the lists, and the sound signal (`play`).

use crate::resample::samples;
use crate::text::natural_cmp;
use steno_protocol::AudioDevice;

/// Tri stable et déterministe : défaut d'abord, puis nom (ordre naturel), puis identifiant.
pub fn sorted(mut devices: Vec<AudioDevice>) -> Vec<AudioDevice> {
    devices.sort_by(|a, b| b.default.cmp(&a.default).then_with(|| natural_cmp(&a.name, &b.name)).then_with(|| a.id.cmp(&b.id)));
    devices
}

/// Exclut les entrées sans identifiant ni nom et les doublons d'identifiant.
pub fn cleaned(devices: Vec<AudioDevice>) -> Vec<AudioDevice> {
    let mut out: Vec<AudioDevice> = vec![];
    for d in devices {
        if d.id.trim().is_empty() || d.name.trim().is_empty() || out.iter().any(|o| o.id == d.id) {
            continue;
        }
        out.push(d);
    }
    sorted(out)
}

// MARK: - Signal sonore

pub const TONE_RATE: u32 = 48_000;

/// Deux notes douces (mi5 puis la5, 55 + 65 ms ≈ 120 ms, crête ≈ −15 dBFS, fondus de 8 ms).
pub fn detect_tone() -> Vec<f32> {
    let notes = [(659.25f64, 0.055f64), (880.0, 0.065)];
    let gain = 0.18f64;
    let rate = TONE_RATE as f64;
    let mut out = vec![];
    for (freq, dur) in notes {
        let n = samples((dur * rate).round());
        let fade_n = samples(0.008 * rate).min(n / 2).max(1);
        let w = 2.0 * std::f64::consts::PI * freq / rate;
        for i in 0..n {
            let mut env = 1.0;
            if i < fade_n {
                env = i as f64 / fade_n as f64;
            } else if i >= n - fade_n {
                env = (n - i) as f64 / fade_n as f64;
            }
            let decay = (-6.0 * i as f64 / rate).exp();
            #[expect(clippy::cast_possible_truncation, reason = "a sample within ±`gain`, played as f32")]
            out.push((gain * env * decay * (w * i as f64).sin()) as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, d: bool) -> AudioDevice {
        AudioDevice { id: id.into(), name: name.into(), default: d, transport: "usb".into() }
    }

    #[test]
    fn tri_et_nettoyage() {
        let v = cleaned(vec![
            dev("b", "Micro 10", false),
            dev("a", "micro 2", false),
            dev("c", "Zeta", true),
            dev("a", "doublon", false),
            dev("", "vide", false),
        ]);
        let ids: Vec<&str> = v.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);
    }

    #[test]
    fn signal() {
        let t = detect_tone();
        assert_eq!(t.len(), 2_640 + 3_120);
        let peak = t.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.1 && peak < 0.19);
        assert_eq!(t[0], 0.0);
    }
}
