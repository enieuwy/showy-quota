use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Duration, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

const RESET_RAW_MAX_CHARS: usize = 64;

pub(crate) fn minutes_until(
    raw: &str,
    now_epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<i64> {
    let epoch = reset_epoch(raw, now_epoch, reset_description_offset_minutes)?;
    minutes_until_epoch(epoch, now_epoch)
}

/// Whole minutes from `now_epoch` to a parsed reset; a past reset is 0.
pub(crate) fn minutes_until_epoch(epoch: i64, now_epoch: i64) -> Option<i64> {
    Some(epoch.checked_sub(now_epoch)?.max(0) / 60)
}

pub(crate) fn reset_epoch(
    raw: &str,
    now_epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "null" || raw.chars().count() > RESET_RAW_MAX_CHARS {
        return None;
    }
    if let Some(epoch) = parse_offset_datetime(raw) {
        return Some(epoch);
    }

    let desc = raw
        .strip_prefix("Resets ")
        .or_else(|| raw.strip_prefix("resets "))?;

    parse_description_epoch(desc, now_epoch, reset_description_offset_minutes)
}

/// Local wall-clock time (`11:54`) a window resets at, for surfaces with room to
/// print *when* alongside how long. The relative countdown already carries the
/// day, so only hours/minutes are formatted; that keeps the column six cells
/// wide. Uses the configured reset-description offset when set, otherwise the
/// host's local offset, so it matches the countdown's own frame of reference.
pub(crate) fn reset_clock(
    raw: &str,
    now_epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<String> {
    let epoch = reset_epoch(raw, now_epoch, reset_description_offset_minutes)?;
    epoch_clock(epoch, reset_description_offset_minutes)
}

/// Local wall-clock time (`09:35`) of an epoch, in the same frame as
/// [`reset_clock`].
pub(crate) fn epoch_clock(
    epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<String> {
    let utc = OffsetDateTime::from_unix_timestamp(epoch).ok()?;
    let offset = configured_reset_description_offset(reset_description_offset_minutes)
        .unwrap_or_else(|| local_offset_at(utc));
    // `to_offset` panics when the shifted result leaves the supported year
    // range, which a far-future reset plus a large configured offset reaches
    // (`9999-12-31T23:59:59Z` with `+14:00`). A status-bar renderer must not
    // abort on a payload it merely displays: drop the clock and keep the row.
    utc.checked_to_offset(offset)?
        .format(format_description!("[hour]:[minute]"))
        .ok()
}

pub(crate) fn parse_offset_datetime(raw: &str) -> Option<i64> {
    parse_rfc3339(raw).map(OffsetDateTime::unix_timestamp)
}

fn parse_rfc3339(raw: &str) -> Option<OffsetDateTime> {
    if let Ok(parsed) = OffsetDateTime::parse(raw, &Rfc3339) {
        return Some(parsed);
    }
    let normalized = normalize_colonless_offset(raw)?;
    OffsetDateTime::parse(&normalized, &Rfc3339).ok()
}

/// Minutes in the calendar month that ends at `raw`: when `raw` is an
/// RFC 3339 instant at midnight on the 1st of a month (in its own offset),
/// the length of the month before it (`2027-01-01T00:00:00Z` → 31 days).
/// `None` for any other instant or text.
pub(crate) fn calendar_month_ending(raw: &str) -> Option<i64> {
    let at = parse_rfc3339(raw.trim())?;
    if at.day() != 1 || at.time() != Time::MIDNIGHT {
        return None;
    }
    Some(i64::from(at.date().previous_day()?.day()) * 1_440)
}

fn normalize_colonless_offset(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    let sign = bytes.len() - 5;
    if !matches!(bytes[sign], b'+' | b'-') {
        return None;
    }
    if !bytes[sign + 1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut normalized = String::with_capacity(raw.len() + 1);
    normalized.push_str(&raw[..raw.len() - 2]);
    normalized.push(':');
    normalized.push_str(&raw[raw.len() - 2..]);
    Some(normalized)
}

fn local_offset_at(datetime: OffsetDateTime) -> UtcOffset {
    UtcOffset::local_offset_at(datetime)
        .or_else(|_| UtcOffset::current_local_offset())
        .unwrap_or(UtcOffset::UTC)
}

fn configured_reset_description_offset(offset_minutes: Option<i16>) -> Option<UtcOffset> {
    let seconds = i32::from(offset_minutes?).checked_mul(60)?;
    UtcOffset::from_whole_seconds(seconds).ok()
}

pub(crate) fn assume_local(
    local: PrimitiveDateTime,
    now_epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<OffsetDateTime> {
    if let Some(offset) = configured_reset_description_offset(reset_description_offset_minutes) {
        return Some(local.assume_offset(offset));
    }
    let now = OffsetDateTime::from_unix_timestamp(now_epoch).ok()?;
    let mut offset = local_offset_at(now);
    for _ in 0..2 {
        let candidate = local.assume_offset(offset);
        let next = local_offset_at(candidate);
        if next == offset {
            return Some(candidate);
        }
        offset = next;
    }
    Some(local.assume_offset(offset))
}

pub(crate) fn parse_description_epoch(
    desc: &str,
    now_epoch: i64,
    reset_description_offset_minutes: Option<i16>,
) -> Option<i64> {
    let now = OffsetDateTime::from_unix_timestamp(now_epoch).ok()?;
    let local_offset = configured_reset_description_offset(reset_description_offset_minutes)
        .unwrap_or_else(|| local_offset_at(now));
    let short = format_description!(
        "[month repr:short] [day padding:none], [year] [hour repr:12 padding:none]:[minute] [period case:upper]"
    );
    let long = format_description!(
        "[month repr:long] [day padding:none], [year] [hour repr:12 padding:none]:[minute] [period case:upper]"
    );
    if let Ok(parsed) =
        PrimitiveDateTime::parse(desc, &short).or_else(|_| PrimitiveDateTime::parse(desc, &long))
    {
        return assume_local(parsed, now_epoch, reset_description_offset_minutes)
            .map(|parsed| parsed.unix_timestamp());
    }

    let clock = parse_time_12h(desc)?;
    let today = now.checked_to_offset(local_offset)?.date();
    let mut local = PrimitiveDateTime::new(today, clock);
    let mut epoch =
        assume_local(local, now_epoch, reset_description_offset_minutes)?.unix_timestamp();
    if epoch < now_epoch {
        if reset_description_offset_minutes.is_none() {
            if let Some(repeated) = repeated_local_epoch(local, epoch) {
                if repeated >= now_epoch {
                    return Some(repeated);
                }
            }
        }
        local = local.checked_add(Duration::days(1))?;
        epoch = assume_local(local, now_epoch, reset_description_offset_minutes)?.unix_timestamp();
    }
    Some(epoch)
}

/// The second instant of a host-local time that happens twice because clocks go
/// back, given its first instant. `None` when the time happens once.
fn repeated_local_epoch(local: PrimitiveDateTime, first: i64) -> Option<i64> {
    let first = OffsetDateTime::from_unix_timestamp(first).ok()?;
    // Clocks go back by at most a few hours, so the offset a few hours later
    // is the one after the change.
    let later = local_offset_at(first.checked_add(Duration::hours(4))?);
    let second = local.assume_offset(later);
    (second > first && local_offset_at(second) == later).then(|| second.unix_timestamp())
}

fn parse_time_12h(desc: &str) -> Option<Time> {
    let (time_part, period) = desc.rsplit_once(' ')?;
    let (hour, minute) = time_part.split_once(':')?;
    let mut hour: u8 = hour.parse().ok()?;
    let minute: u8 = minute.parse().ok()?;
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    match period {
        "AM" => {
            if hour == 12 {
                hour = 0;
            }
        }
        "PM" => {
            if hour != 12 {
                hour += 12;
            }
        }
        _ => return None,
    }
    Time::from_hms(hour, minute, 0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_overlong_reset_strings() {
        let raw = format!("Resets {}", "1".repeat(65));
        assert_eq!(reset_epoch(&raw, 0, Some(0)), None);
    }

    #[test]
    fn far_future_reset_with_large_offset_drops_the_clock() {
        // A reset at the end of the supported range shifted by a configured
        // offset lands outside it. `to_offset` panics there, which aborted the
        // whole renderer for a payload it only displays, so the clock must
        // degrade to None instead. +14:00 is a real zone (Kiritimati), not an
        // extreme: the panic was reachable without a hostile offset.
        assert_eq!(reset_clock("9999-12-31T23:59:59Z", 0, Some(14 * 60)), None);
        // A shift that stays inside the range still renders.
        assert_eq!(
            reset_clock("2099-01-01T00:12:00Z", 0, Some(14 * 60)),
            Some("14:12".to_string())
        );
    }

    #[test]
    fn clock_only_reset_requires_a_representable_local_date() {
        let now = parse_offset_datetime("9999-12-31T23:59:59Z").unwrap();
        assert_eq!(reset_epoch("Resets 1:00 PM", now, Some(14 * 60)), None);
    }

    #[test]
    fn overflowed_countdown_is_unknown() {
        assert_eq!(
            minutes_until("1970-01-01T00:00:00Z", i64::MIN, Some(0)),
            None
        );
    }
}
