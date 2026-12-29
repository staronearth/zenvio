//! Built-in Calendar & multi-attendee free-slot negotiation.

use chrono::{DateTime, Duration, Timelike, Utc};
use zenvio_protocol::{CalendarEvent, EmployeeId, TimeSlot};

/// Find common free time slots of `duration_minutes` across all `attendees`
/// within `[window_start, window_end]`, aligned to 30-minute boundaries and
/// constrained to business hours (09:00–18:00 UTC+8, i.e., 01:00–10:00 UTC).
pub fn find_common_free_slots(
    events: &[CalendarEvent],
    attendees: &[EmployeeId],
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
    duration_minutes: u32,
    max_results: usize,
) -> Vec<TimeSlot> {
    if duration_minutes == 0 || window_start >= window_end || max_results == 0 {
        return Vec::new();
    }

    let duration = Duration::minutes(i64::from(duration_minutes));
    let step = Duration::minutes(30);

    // Align start up to the next 30-minute mark
    let mut cursor = align_to_half_hour(window_start);
    let mut results = Vec::new();

    while cursor + duration <= window_end && results.len() < max_results {
        let candidate_end = cursor + duration;
        if is_within_business_hours_cn(cursor, candidate_end) {
            if let Ok(slot) = TimeSlot::new(cursor, candidate_end) {
                let has_conflict = events.iter().any(|ev| {
                    attendees.contains(&ev.owner_employee_id) && ev.slot.overlaps(&slot)
                });
                if !has_conflict {
                    results.push(slot);
                }
            }
        }
        cursor += step;
    }

    results
}

/// Check whether a specific attendee has any calendar conflict with `slot`.
pub fn attendee_has_conflict(
    events: &[CalendarEvent],
    employee_id: &str,
    slot: &TimeSlot,
) -> bool {
    events
        .iter()
        .any(|ev| ev.owner_employee_id == employee_id && ev.slot.overlaps(slot))
}

fn align_to_half_hour(dt: DateTime<Utc>) -> DateTime<Utc> {
    let minute = dt.minute();
    let second = dt.second();
    let nano = dt.nanosecond();
    let base = dt
        .with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .unwrap_or(dt);
    if minute == 0 && second == 0 && nano == 0 {
        base
    } else if minute < 30 || (minute == 30 && second == 0 && nano == 0) {
        if minute == 30 {
            base
        } else {
            base.with_minute(30).unwrap_or(base)
        }
    } else {
        (base.with_minute(0).unwrap_or(base)) + Duration::hours(1)
    }
}

/// Business hours check in Asia/Shanghai (UTC+8): 09:00..=18:00.
fn is_within_business_hours_cn(start_utc: DateTime<Utc>, end_utc: DateTime<Utc>) -> bool {
    let offset = Duration::hours(8);
    let local_start = start_utc + offset;
    let local_end = end_utc + offset;

    if local_start.date_naive() != local_end.date_naive() {
        return false;
    }
    let start_mins = local_start.hour() * 60 + local_start.minute();
    let end_mins = local_end.hour() * 60 + local_end.minute();
    start_mins >= 9 * 60 && end_mins <= 18 * 60
}
