//! Automations: prompts that run on a schedule in a project, each run in a
//! background thread of its own. They are saved to `automations.json` in the
//! config directory, and a scheduler checks every half minute for ones that
//! are due. Schedules are wall-clock times in the local time zone.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context as _, Result};
use chrono::{DateTime, Datelike, Days, Local, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use gpui::{AnyWindowHandle, App, AsyncApp, BorrowAppContext, Global, WeakEntity};
use micro_types::ThinkingLevel;
use serde::{Deserialize, Serialize};

use crate::{
    settings::SettingsStore,
    store::{now_ms, ThreadState},
    workspace::Workspace,
};

/// How often the scheduler looks for automations that are due.
const TICK: Duration = Duration::from_secs(30);
/// The range "Every N hours" accepts.
pub const HOURS_RANGE: (u8, u8) = (1, 24);

/// A time of day, to the minute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeOfDay {
    pub hour: u8,
    pub minute: u8,
}

impl TimeOfDay {
    pub const DEFAULT: TimeOfDay = TimeOfDay { hour: 9, minute: 0 };

    /// Read `H:MM` or `HH:MM` in 24-hour time.
    pub fn parse(text: &str) -> Option<Self> {
        let (hour, minute) = text.trim().split_once(':')?;
        if hour.is_empty() || hour.len() > 2 || minute.len() != 2 {
            return None;
        }
        let hour: u8 = hour.parse().ok()?;
        let minute: u8 = minute.parse().ok()?;
        (hour < 24 && minute < 60).then_some(TimeOfDay { hour, minute })
    }

    pub fn label(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    fn naive(self) -> NaiveTime {
        NaiveTime::from_hms_opt(self.hour.min(23).into(), self.minute.min(59).into(), 0)
            .unwrap_or(NaiveTime::MIN)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    pub const ALL: [Day; 7] = [
        Day::Monday,
        Day::Tuesday,
        Day::Wednesday,
        Day::Thursday,
        Day::Friday,
        Day::Saturday,
        Day::Sunday,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Day::Monday => "Monday",
            Day::Tuesday => "Tuesday",
            Day::Wednesday => "Wednesday",
            Day::Thursday => "Thursday",
            Day::Friday => "Friday",
            Day::Saturday => "Saturday",
            Day::Sunday => "Sunday",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Day::Monday => "Mon",
            Day::Tuesday => "Tue",
            Day::Wednesday => "Wed",
            Day::Thursday => "Thu",
            Day::Friday => "Fri",
            Day::Saturday => "Sat",
            Day::Sunday => "Sun",
        }
    }

    fn weekday(self) -> chrono::Weekday {
        match self {
            Day::Monday => chrono::Weekday::Mon,
            Day::Tuesday => chrono::Weekday::Tue,
            Day::Wednesday => chrono::Weekday::Wed,
            Day::Thursday => chrono::Weekday::Thu,
            Day::Friday => chrono::Weekday::Fri,
            Day::Saturday => chrono::Weekday::Sat,
            Day::Sunday => chrono::Weekday::Sun,
        }
    }
}

/// When an automation runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    Daily {
        time: TimeOfDay,
    },
    /// Monday to Friday.
    Weekdays {
        time: TimeOfDay,
    },
    /// Every `hours` hours, counted from the previous run.
    EveryHours {
        hours: u8,
    },
    Weekly {
        day: Day,
        time: TimeOfDay,
    },
}

impl Schedule {
    /// How the schedule reads in a list, e.g. "Weekdays at 09:00".
    pub fn summary(&self) -> String {
        match *self {
            Schedule::Daily { time } => format!("Every day at {}", time.label()),
            Schedule::Weekdays { time } => format!("Weekdays at {}", time.label()),
            Schedule::EveryHours { hours: 1 } => "Every hour".to_string(),
            Schedule::EveryHours { hours } => format!("Every {hours} hours"),
            Schedule::Weekly { day, time } => {
                format!("Every week on {} at {}", day.label(), time.label())
            }
        }
    }
}

/// The first time `schedule` comes up strictly after `from`. Works on local
/// wall-clock time, so "09:00" stays 09:00 across daylight saving changes.
pub fn next_run_after(schedule: &Schedule, from: NaiveDateTime) -> NaiveDateTime {
    match *schedule {
        Schedule::EveryHours { hours } => {
            let hours = hours.clamp(HOURS_RANGE.0, HOURS_RANGE.1);
            to_minute(from) + TimeDelta::hours(hours.into())
        }
        Schedule::Daily { time } => next_matching_day(from, time, |_| true),
        Schedule::Weekdays { time } => next_matching_day(from, time, |day| {
            !matches!(day, chrono::Weekday::Sat | chrono::Weekday::Sun)
        }),
        Schedule::Weekly { day, time } => {
            next_matching_day(from, time, |weekday| weekday == day.weekday())
        }
    }
}

/// The first `time` after `from` on a day `matches` accepts.
fn next_matching_day(
    from: NaiveDateTime,
    time: TimeOfDay,
    matches: impl Fn(chrono::Weekday) -> bool,
) -> NaiveDateTime {
    // A week and a day covers every weekly pattern, including today's time
    // having already passed.
    (0..=7)
        .filter_map(|offset| from.date().checked_add_days(Days::new(offset)))
        .map(|date| date.and_time(time.naive()))
        .find(|candidate| *candidate > from && matches(candidate.weekday()))
        .unwrap_or(from + TimeDelta::days(7))
}

fn to_minute(time: NaiveDateTime) -> NaiveDateTime {
    time.with_second(0)
        .and_then(|time| time.with_nanosecond(0))
        .unwrap_or(time)
}

/// The local wall-clock time of a Unix timestamp in milliseconds.
pub fn local_time(ms: u64) -> NaiveDateTime {
    DateTime::from_timestamp_millis(ms as i64)
        .map(|utc| utc.with_timezone(&Local).naive_local())
        .unwrap_or_default()
}

pub fn local_now() -> NaiveDateTime {
    Local::now().naive_local()
}

/// How long until `next`, e.g. "in 3h", or "now" once it has come.
pub fn relative_label(next: NaiveDateTime, now: NaiveDateTime) -> String {
    let minutes = (next - now).num_minutes();
    match minutes {
        ..=0 => "now".to_string(),
        1..60 => format!("in {minutes}m"),
        60..2880 => format!("in {}h", minutes / 60),
        _ => format!("in {}d", minutes / 1440),
    }
}

/// A prompt that runs on a schedule in a project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    pub id: String,
    pub name: String,
    /// The folder the agent works in.
    pub project: PathBuf,
    pub prompt: String,
    pub schedule: Schedule,
    /// Each run gets a fresh git worktree of the project.
    #[serde(default)]
    pub worktree: bool,
    /// The provider and model to run with; micro's default when unset.
    #[serde(default)]
    pub model: Option<(String, String)>,
    /// Reasoning effort for a run; inherited from micro when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingLevel>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// When the last run started, in Unix milliseconds.
    #[serde(default)]
    pub last_run: Option<u64>,
    /// The harness key of the thread the last run started.
    #[serde(default)]
    pub last_thread_key: Option<String>,
    /// Why the last run could not start.
    #[serde(default)]
    pub last_error: Option<String>,
    /// When the automation was created or last changed, in Unix
    /// milliseconds. The schedule counts from here until the first run.
    pub edited_at: u64,
}

fn default_enabled() -> bool {
    true
}

impl Automation {
    pub fn new(name: String, project: PathBuf, prompt: String, schedule: Schedule) -> Self {
        static CREATED: AtomicU64 = AtomicU64::new(0);
        let now = now_ms();
        let count = CREATED.fetch_add(1, Ordering::Relaxed);
        Self {
            id: format!("a{now:x}-{count:x}"),
            name,
            project,
            prompt,
            schedule,
            worktree: false,
            model: None,
            thinking: None,
            enabled: true,
            last_run: None,
            last_thread_key: None,
            last_error: None,
            edited_at: now,
        }
    }

    /// The next time the automation runs: the first slot of its schedule
    /// after its last run, or after it was set up when it has not run since.
    pub fn next_run(&self) -> NaiveDateTime {
        let anchor = self.last_run.unwrap_or(0).max(self.edited_at);
        next_run_after(&self.schedule, local_time(anchor))
    }

    /// Whether a run is due at `now`. A run missed while harness was closed
    /// is due once; running records the time, which moves the next run past
    /// `now`.
    pub fn is_due(&self, now: NaiveDateTime) -> bool {
        self.enabled && self.next_run() <= now
    }

    /// The state of a thread for a run starting at `now`: titled after the
    /// automation and the day, with its model and reasoning effort.
    pub fn thread_state(&self, now: NaiveDateTime) -> ThreadState {
        let mut state = ThreadState::new(format!("{} · {}", self.name, now.format("%b %-d")), None);
        state.model = self.model.clone();
        state.thinking = self.thinking;
        state
    }
}

/// Every automation, as saved.
#[derive(Default)]
pub struct Automations {
    list: Vec<Automation>,
}

impl Global for Automations {}

impl Automations {
    pub fn get(cx: &App) -> &[Automation] {
        &cx.global::<Self>().list
    }

    /// Apply a change to the list and save it.
    pub fn update(cx: &mut App, change: impl FnOnce(&mut Vec<Automation>)) {
        let path = path(cx);
        cx.update_global::<Self, _>(|automations, _| {
            change(&mut automations.list);
            if let Err(error) = save(&path, &automations.list) {
                log::error!("failed to save automations: {error:#}");
            }
        });
    }

    /// Note that a run started now in the thread `thread_key`.
    pub fn record_run(id: &str, thread_key: &str, cx: &mut App) {
        let now = now_ms();
        Self::update(cx, |list| {
            if let Some(automation) = list.iter_mut().find(|automation| automation.id == id) {
                automation.last_run = Some(now);
                automation.last_thread_key = Some(thread_key.to_string());
                automation.last_error = None;
            }
        });
    }

    /// Note that the run just recorded could not start.
    pub fn record_failure(id: &str, error: String, cx: &mut App) {
        Self::update(cx, |list| {
            if let Some(automation) = list.iter_mut().find(|automation| automation.id == id) {
                automation.last_error = Some(error);
            }
        });
    }
}

fn path(cx: &App) -> PathBuf {
    SettingsStore::path(cx).with_file_name("automations.json")
}

fn load(path: &Path) -> Vec<Automation> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str(&text) {
        Ok(list) => list,
        Err(error) => {
            log::warn!("ignoring invalid {}: {error}", path.display());
            Vec::new()
        }
    }
}

fn save(path: &Path, list: &[Automation]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(list)?;
    // Write then rename, so a crash never leaves a half-written file.
    let partial = path.with_extension("json.partial");
    fs::write(&partial, text).with_context(|| format!("failed to write {}", partial.display()))?;
    fs::rename(&partial, path).with_context(|| format!("failed to replace {}", path.display()))?;
    Ok(())
}

/// Make saved schedules available to the workspace during its first render.
pub fn init(cx: &mut App) {
    cx.set_global(Automations {
        list: load(&path(cx)),
    });
}

/// Run scheduled tasks in the workspace that owns their threads.
pub fn start_scheduler(window: AnyWindowHandle, workspace: WeakEntity<Workspace>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        // The first check happens at launch, which runs what was missed
        // while harness was closed.
        while cx.update(|cx| run_due(window, &workspace, cx)) {
            cx.background_executor().timer(TICK).await;
        }
    })
    .detach();
}

/// Start every automation that is due and not still busy with its previous
/// run. Returns whether the workspace is still around to run them in.
fn run_due(window: AnyWindowHandle, workspace: &WeakEntity<Workspace>, cx: &mut App) -> bool {
    let Some(workspace) = workspace.upgrade() else {
        return false;
    };
    let now = local_now();
    let due: Vec<Automation> = Automations::get(cx)
        .iter()
        .filter(|automation| automation.is_due(now) && !is_busy(automation, workspace.read(cx), cx))
        .cloned()
        .collect();
    for automation in due {
        let started = window.update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.run_automation(&automation, window, cx)
            })
        });
        if let Err(error) = started {
            log::warn!("could not run automation {}: {error:#}", automation.name);
        }
    }
    true
}

/// Whether the thread of the automation's last run is still working or
/// waiting on an answer.
fn is_busy(automation: &Automation, workspace: &Workspace, cx: &App) -> bool {
    let Some(key) = &automation.last_thread_key else {
        return false;
    };
    workspace.threads.values().any(|thread| {
        let thread = thread.read(cx);
        thread.state.key == *key && (thread.is_running() || thread.needs_answer())
    })
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    fn time(hour: u8, minute: u8) -> TimeOfDay {
        TimeOfDay { hour, minute }
    }

    #[test]
    fn daily_runs_later_today_or_tomorrow() {
        let schedule = Schedule::Daily { time: time(9, 30) };
        // 2026-10-05 is a Monday.
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 5, 8, 0)),
            at(2026, 10, 5, 9, 30)
        );
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 5, 10, 0)),
            at(2026, 10, 6, 9, 30)
        );
    }

    #[test]
    fn a_run_at_the_exact_time_moves_to_the_next_slot() {
        let schedule = Schedule::Daily { time: time(9, 30) };
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 5, 9, 30)),
            at(2026, 10, 6, 9, 30)
        );
    }

    #[test]
    fn daily_rolls_over_months_and_years() {
        let schedule = Schedule::Daily { time: time(0, 0) };
        assert_eq!(
            next_run_after(&schedule, at(2026, 2, 28, 12, 0)),
            at(2026, 3, 1, 0, 0)
        );
        assert_eq!(
            next_run_after(&schedule, at(2026, 12, 31, 23, 59)),
            at(2027, 1, 1, 0, 0)
        );
    }

    #[test]
    fn weekdays_skip_the_weekend() {
        let schedule = Schedule::Weekdays { time: time(9, 0) };
        // Friday after nine, Saturday and Sunday all land on Monday.
        let monday = at(2026, 10, 12, 9, 0);
        assert_eq!(next_run_after(&schedule, at(2026, 10, 9, 10, 0)), monday);
        assert_eq!(next_run_after(&schedule, at(2026, 10, 10, 8, 0)), monday);
        assert_eq!(next_run_after(&schedule, at(2026, 10, 11, 23, 0)), monday);
        // Friday before nine runs that morning.
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 9, 8, 0)),
            at(2026, 10, 9, 9, 0)
        );
    }

    #[test]
    fn weekly_waits_for_its_day() {
        let schedule = Schedule::Weekly {
            day: Day::Wednesday,
            time: time(17, 0),
        };
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 5, 12, 0)),
            at(2026, 10, 7, 17, 0)
        );
        // Wednesday after five waits a full week.
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 7, 17, 1)),
            at(2026, 10, 14, 17, 0)
        );
        // Wednesday before five runs that day.
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 7, 16, 59)),
            at(2026, 10, 7, 17, 0)
        );
    }

    #[test]
    fn every_hours_counts_whole_minutes_from_the_last_run() {
        let schedule = Schedule::EveryHours { hours: 3 };
        let from = at(2026, 10, 5, 22, 15) + TimeDelta::seconds(42);
        assert_eq!(next_run_after(&schedule, from), at(2026, 10, 6, 1, 15));
        let clamped = Schedule::EveryHours { hours: 0 };
        assert_eq!(
            next_run_after(&clamped, at(2026, 10, 5, 22, 15)),
            at(2026, 10, 5, 23, 15)
        );
        let clamped = Schedule::EveryHours { hours: 99 };
        assert_eq!(
            next_run_after(&clamped, at(2026, 10, 5, 22, 15)),
            at(2026, 10, 6, 22, 15)
        );
    }

    #[test]
    fn wall_clock_times_ignore_daylight_saving_changes() {
        // Europe and the US change clocks on these days; schedules keep to
        // the wall clock, so a daily run stays at its time on both sides.
        let schedule = Schedule::Daily { time: time(2, 30) };
        assert_eq!(
            next_run_after(&schedule, at(2026, 3, 28, 3, 0)),
            at(2026, 3, 29, 2, 30)
        );
        assert_eq!(
            next_run_after(&schedule, at(2026, 10, 25, 2, 30)),
            at(2026, 10, 26, 2, 30)
        );
        let schedule = Schedule::EveryHours { hours: 24 };
        assert_eq!(
            next_run_after(&schedule, at(2026, 3, 8, 9, 0)),
            at(2026, 3, 9, 9, 0)
        );
    }

    #[test]
    fn times_of_day_parse_in_24_hour_form() {
        assert_eq!(TimeOfDay::parse("09:05"), Some(time(9, 5)));
        assert_eq!(TimeOfDay::parse(" 9:05 "), Some(time(9, 5)));
        assert_eq!(TimeOfDay::parse("23:59"), Some(time(23, 59)));
        assert_eq!(TimeOfDay::parse("24:00"), None);
        assert_eq!(TimeOfDay::parse("12:60"), None);
        assert_eq!(TimeOfDay::parse("12:5"), None);
        assert_eq!(TimeOfDay::parse("123:00"), None);
        assert_eq!(TimeOfDay::parse(":30"), None);
        assert_eq!(TimeOfDay::parse("noon"), None);
        assert_eq!(time(7, 0).label(), "07:00");
    }

    #[test]
    fn schedules_read_as_sentences() {
        assert_eq!(
            Schedule::Daily { time: time(9, 0) }.summary(),
            "Every day at 09:00"
        );
        assert_eq!(
            Schedule::Weekdays { time: time(9, 0) }.summary(),
            "Weekdays at 09:00"
        );
        assert_eq!(Schedule::EveryHours { hours: 1 }.summary(), "Every hour");
        assert_eq!(Schedule::EveryHours { hours: 6 }.summary(), "Every 6 hours");
        assert_eq!(
            Schedule::Weekly {
                day: Day::Friday,
                time: time(16, 30)
            }
            .summary(),
            "Every week on Friday at 16:30"
        );
    }

    #[test]
    fn relative_labels_use_the_largest_whole_unit() {
        let now = at(2026, 10, 5, 12, 0);
        assert_eq!(relative_label(at(2026, 10, 5, 11, 0), now), "now");
        assert_eq!(relative_label(now, now), "now");
        assert_eq!(relative_label(at(2026, 10, 5, 12, 45), now), "in 45m");
        assert_eq!(relative_label(at(2026, 10, 5, 15, 30), now), "in 3h");
        assert_eq!(relative_label(at(2026, 10, 6, 23, 0), now), "in 35h");
        assert_eq!(relative_label(at(2026, 10, 9, 12, 0), now), "in 4d");
    }

    #[test]
    fn missed_runs_are_due_once() {
        let mut automation = Automation::new(
            "Triage".into(),
            "/tmp/repo".into(),
            "Look at new issues".into(),
            Schedule::Daily { time: time(9, 0) },
        );
        let three_days_ago = Local::now() - TimeDelta::days(3);
        automation.edited_at = three_days_ago.timestamp_millis() as u64;
        let now = local_now();
        assert!(automation.is_due(now));

        automation.last_run = Some(Local::now().timestamp_millis() as u64);
        assert!(!automation.is_due(now));
        assert!(automation.next_run() > now);

        automation.last_run = None;
        automation.enabled = false;
        assert!(!automation.is_due(now));
    }

    #[test]
    fn a_fresh_automation_waits_for_its_first_slot() {
        let automation = Automation::new(
            "Hourly".into(),
            "/tmp/repo".into(),
            "Check the build".into(),
            Schedule::EveryHours { hours: 2 },
        );
        let now = local_now();
        assert!(!automation.is_due(now));
        assert!(automation.next_run() > now + TimeDelta::minutes(118));
    }

    #[test]
    fn thread_state_carries_the_title_model_and_effort() {
        let mut automation = Automation::new(
            "Triage".into(),
            "/tmp/repo".into(),
            "Look at new issues".into(),
            Schedule::Daily { time: time(9, 0) },
        );
        automation.model = Some(("anthropic".into(), "claude".into()));
        automation.thinking = Some(ThinkingLevel::High);
        let state = automation.thread_state(at(2026, 10, 5, 9, 0));
        assert_eq!(state.title, "Triage · Oct 5");
        assert_eq!(state.model, automation.model);
        assert_eq!(state.thinking, Some(ThinkingLevel::High));
        assert!(state.worktree.is_none());
    }

    #[test]
    fn saves_and_loads_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("automations.json");
        assert!(load(&path).is_empty());
        let mut automation = Automation::new(
            "Weekly report".into(),
            "/tmp/repo".into(),
            "Summarize the week\nin bullets".into(),
            Schedule::Weekly {
                day: Day::Friday,
                time: time(16, 0),
            },
        );
        automation.worktree = true;
        automation.last_run = Some(1_700_000_000_000);
        let list = vec![automation];
        save(&path, &list).unwrap();
        assert_eq!(load(&path), list);
        assert!(!path.with_extension("json.partial").exists());
    }

    #[test]
    fn fills_missing_fields_with_defaults() {
        let text = r#"[{
            "id": "a1",
            "name": "Triage",
            "project": "/tmp/repo",
            "prompt": "Look",
            "schedule": {"kind": "every_hours", "hours": 4},
            "edited_at": 0
        }]"#;
        let list: Vec<Automation> = serde_json::from_str(text).unwrap();
        let automation = &list[0];
        assert_eq!(automation.schedule, Schedule::EveryHours { hours: 4 });
        assert!(automation.enabled);
        assert!(!automation.worktree);
        assert!(automation.model.is_none());
    }

    #[test]
    fn an_automation_saved_with_an_access_level_loads() {
        let saved = serde_json::json!([{
            "id": "a1",
            "name": "Triage",
            "project": "/tmp/repo",
            "prompt": "Look at new issues",
            "schedule": {"kind": "every_hours", "hours": 4},
            "worktree": true,
            "access": "read-only",
            "edited_at": 7,
        }]);
        let list: Vec<Automation> = serde_json::from_value(saved).unwrap();
        let automation = &list[0];
        assert_eq!(automation.prompt, "Look at new issues");
        assert_eq!(automation.schedule, Schedule::EveryHours { hours: 4 });
        assert!(automation.worktree);
        assert_eq!(automation.edited_at, 7);
        let resaved = serde_json::to_value(automation).unwrap();
        assert_eq!(resaved.get("access"), None);
    }
}
