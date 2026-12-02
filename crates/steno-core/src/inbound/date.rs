//! Dates and times from outside: RFC 3339 only, compared as instants.

use anyhow::{Result, anyhow};

/// The instant of an RFC 3339 time (`2026-11-24T10:00:00+01:00`, `2026-11-24T09:00:00.5Z`).
///
/// # Errors
///
/// Fails on any other text (a date alone, a time without an offset, extra characters), naming
/// `field`.
pub(crate) fn rfc3339(field: &str, s: &str) -> Result<jiff::Timestamp> {
    steno_protocol::parse_rfc3339(s).map(|t| t.timestamp()).ok_or_else(|| anyhow!("date invalide dans {field}"))
}

/// Refuses `t` when it is more than `margin` after `limit` (with [`jiff::SignedDuration::ZERO`]:
/// when it is after it at all). An export date may be a day ahead of the reader's clock that
/// drifts; a start may not be after its end.
///
/// # Errors
///
/// Fails when `t` is too late, naming `field`.
pub(crate) fn not_after(field: &str, t: jiff::Timestamp, limit: jiff::Timestamp, margin: jiff::SignedDuration) -> Result<()> {
    if t.duration_since(limit) > margin {
        return Err(anyhow!("date trop tardive dans {field}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n_messages::localize;
    use jiff::SignedDuration;

    #[test]
    fn only_rfc_3339_is_read() {
        let t = rfc3339("started_at", "2026-11-24T10:00:00+01:00").unwrap();
        assert_eq!(t, rfc3339("started_at", "2026-11-24T09:00:00Z").unwrap(), "instants, not texts");
        assert!(rfc3339("ts", "2026-11-24T09:00:00.123456789Z").is_ok());
        for bad in [
            "",
            "hier",
            "2026-11-24",
            "2026-11-24 10h",
            "2026-11-24T10:00:00",
            "2026-13-24T10:00:00Z",
            "2026-11-24T10:00:00Z\n",
            "2026-11-24T10:00:00Z\u{0}",
            "\u{2028}2026-11-24T10:00:00Z",
        ] {
            let e = rfc3339("started_at", bad).unwrap_err().to_string();
            assert_eq!(e, "date invalide dans started_at", "{bad:?}");
        }
        assert_eq!(localize("en", "date invalide dans started_at"), "invalid date in started_at");
    }

    #[test]
    fn a_time_may_be_at_most_its_margin_after_the_limit() {
        let now = rfc3339("now", "2026-12-02T12:00:00Z").unwrap();
        let day = SignedDuration::from_hours(24);
        let at = |s: &str| rfc3339("exported_at", s).unwrap();
        assert!(not_after("exported_at", at("2026-12-03T12:00:00Z"), now, day).is_ok(), "exactly the margin");
        assert!(not_after("exported_at", at("2001-01-01T00:00:00Z"), now, day).is_ok());
        let e = not_after("exported_at", at("2026-12-03T12:00:00.000000001Z"), now, day).unwrap_err().to_string();
        assert_eq!(e, "date trop tardive dans exported_at");
        assert_eq!(localize("en", &e), "date too late in exported_at");
        // Without a margin: a start may equal its end, not follow it.
        let start = at("2026-11-24T10:00:00+01:00");
        assert!(not_after("started_at", start, at("2026-11-24T09:00:00Z"), SignedDuration::ZERO).is_ok());
        assert!(not_after("started_at", start, at("2026-11-24T08:59:59Z"), SignedDuration::ZERO).is_err());
        // The far ends of the range do not overflow.
        assert!(not_after("t", jiff::Timestamp::MAX, jiff::Timestamp::MIN, day).is_err());
        assert!(not_after("t", jiff::Timestamp::MIN, jiff::Timestamp::MAX, day).is_ok());
    }
}
