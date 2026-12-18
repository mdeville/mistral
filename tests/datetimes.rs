//! `format: date-time` and `format: date` fields are jiff types on the wire.

use mistral_sdk::{ScheduleRecentExecution, VibeUserPromptsStat};

#[test]
fn date_time_round_trips_as_jiff_timestamp() {
    let execution: ScheduleRecentExecution = serde_json::from_value(serde_json::json!({
        "execution_id": "exec-1",
        "scheduled_at": "2026-03-01T12:00:00Z",
        "started_at": "2026-03-01T13:00:05.250+01:00",
    }))
    .unwrap();

    let scheduled: jiff::Timestamp = "2026-03-01T12:00:00Z".parse().unwrap();
    assert_eq!(execution.scheduled_at, scheduled);
    // Offsets are normalised to the same instant.
    assert_eq!(
        execution.started_at.duration_since(scheduled),
        jiff::SignedDuration::from_millis(5_250)
    );
    assert_eq!(
        serde_json::to_value(&execution).unwrap()["scheduled_at"],
        "2026-03-01T12:00:00Z"
    );
}

#[test]
fn date_round_trips_as_jiff_civil_date() {
    let body = serde_json::json!({
        "day": "2026-03-01",
        "nb_prompts_acp": 1,
        "nb_prompts_cli": 2,
        "nb_prompts_programmatic": 3,
        "nb_prompts_total": 6,
    });

    let stat: VibeUserPromptsStat = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(stat.day, jiff::civil::date(2026, 3, 1));
    assert_eq!(serde_json::to_value(&stat).unwrap(), body);
}
