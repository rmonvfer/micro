use crate::theme::{DynamicSpacing, LabelSize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Local, Utc};
use gpui::{div, prelude::*, AnyElement, App, Entity, FontWeight, Global};
use micro_auth::{AuthError, AuthStore, OPENAI_CODEX};
use serde::Deserialize;

use super::controls::UsageRow;
use crate::{engine, theme::Theme};

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const POLL_INTERVAL: Duration = Duration::from_secs(60);
const WEEK: i64 = 7 * 24 * 3600;
const MONTH: i64 = 30 * 24 * 3600;

struct QuotaSource {
    path: PathBuf,
    cache: Entity<QuotaCache>,
}

impl Global for QuotaSource {}

pub(crate) fn init_usage_limits(cx: &mut App) {
    if let Ok(path) = micro_auth::default_path() {
        let cache = cx.new(|_| QuotaCache::default());
        cx.set_global(QuotaSource { path, cache });
    }
}

pub(crate) fn cache(cx: &App) -> Option<Entity<QuotaCache>> {
    cx.try_global::<QuotaSource>()
        .map(|source| source.cache.clone())
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct AuthRevision {
    length: u64,
    modified: Option<SystemTime>,
}

impl AuthRevision {
    fn read(path: &Path) -> Self {
        fs::metadata(path).map_or_else(
            |_| Self::default(),
            |metadata| Self {
                length: metadata.len(),
                modified: metadata.modified().ok(),
            },
        )
    }
}

#[derive(Default)]
pub(crate) struct QuotaCache {
    revision: Option<AuthRevision>,
    generation: u64,
    pending: bool,
    completed: Option<Instant>,
    result: Option<Allowance>,
}

impl QuotaCache {
    fn begin(&mut self, revision: AuthRevision, now: Instant, force: bool) -> Option<u64> {
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.pending = false;
            self.completed = None;
            self.result = None;
        }
        if self.pending
            || (!force
                && self
                    .completed
                    .is_some_and(|last| now.duration_since(last) < POLL_INTERVAL))
        {
            return None;
        }
        self.generation += 1;
        self.pending = true;
        Some(self.generation)
    }

    fn finish(&mut self, generation: u64, result: Allowance, now: Instant) -> bool {
        if self.generation != generation {
            return false;
        }
        self.result = Some(result);
        self.pending = false;
        self.completed = Some(now);
        true
    }

    pub(super) fn rows(&self) -> Vec<UsageRow> {
        self.result
            .as_ref()
            .map_or_else(Vec::new, |result| result.rows(Utc::now().timestamp()))
    }

    pub(crate) fn render_details(&self, theme: &Theme) -> Option<AnyElement> {
        let now = Utc::now().timestamp();
        let rows = match self.result.as_ref()? {
            Allowance::NoAccount => return None,
            Allowance::Unavailable(message) => vec![div().child(*message)],
            Allowance::Windows(windows) => windows
                .iter()
                .map(|limit| {
                    let mut details = vec![format!("{}% quota left", limit.left.round() as u8)];
                    if let Some(share) = limit.remaining_share(now) {
                        details.push(format!("{:.0}% of the window left", share * 100.));
                    }
                    if let Some(reset) = limit.reset_date(now) {
                        details.push(format!(
                            "Resets {}",
                            reset.with_timezone(&Local).format("%b %-d at %H:%M")
                        ));
                    }
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(theme.spacing(DynamicSpacing::Base16))
                        .gap_y(theme.spacing(DynamicSpacing::Base04))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(limit.label),
                        )
                        .children(details.into_iter().map(|detail| div().child(detail)))
                })
                .collect(),
        };
        Some(
            div()
                .debug_selector(|| "subscription-limits".into())
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .text_size(LabelSize::Small.rems())
                .text_color(theme.text_muted)
                .child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child("Codex subscription limits"),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}

pub(crate) fn refresh(force: bool, cx: &mut App) {
    let Some(source) = cx.try_global::<QuotaSource>() else {
        return;
    };
    let path = source.path.clone();
    let cache = source.cache.clone();
    let revision = AuthRevision::read(&path);
    let Some(generation) =
        cache.update(cx, |cache, _| cache.begin(revision, Instant::now(), force))
    else {
        return;
    };
    let fetch = engine::handle(cx).spawn(async move { fetch(&path).await });
    cache.update(cx, |_, cx| {
        cx.spawn(async move |entity, cx| {
            let result = fetch
                .await
                .unwrap_or(Allowance::Unavailable("Could not read limits."));
            let _ = entity.update(cx, |cache, cx| {
                if cache.finish(generation, result, Instant::now()) {
                    cx.notify();
                }
            });
        })
        .detach();
    });
}

async fn fetch(path: &Path) -> Allowance {
    let Ok(store) = AuthStore::open_at(path) else {
        return Allowance::Unavailable("Could not read limits.");
    };
    let credential = match store.resolve(OPENAI_CODEX).await {
        Ok(credential) => credential,
        Err(AuthError::Missing { .. }) => return Allowance::NoAccount,
        Err(_) => return Allowance::Unavailable("Could not read limits."),
    };
    let token = credential.token();
    let Some(account) = micro_auth::codex::account_id(token) else {
        return Allowance::Unavailable("This account has no subscription limits.");
    };
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    else {
        return Allowance::Unavailable("Could not read limits.");
    };
    let response = client
        .get(USAGE_URL)
        .bearer_auth(token)
        .header("ChatGPT-Account-Id", &account)
        .header("Accept", "application/json")
        .header("User-Agent", "micro")
        .send()
        .await;
    let Ok(response) = response else {
        return Allowance::Unavailable("Could not read limits.");
    };
    if !response.status().is_success() {
        return Allowance::Unavailable("Could not read limits.");
    }
    match response.json::<UsageResponse>().await {
        Ok(response) if response.account_id.as_ref().is_none_or(|id| id == &account) => {
            response.allowance()
        }
        _ => Allowance::Unavailable("Could not read limits."),
    }
}

#[derive(Deserialize)]
struct UsageResponse {
    account_id: Option<String>,
    plan_type: Option<String>,
    rate_limit: Option<RateLimit>,
    spend_control: Option<SpendControl>,
}

#[derive(Deserialize)]
struct RateLimit {
    primary_window: Option<RawWindow>,
    secondary_window: Option<RawWindow>,
}

#[derive(Deserialize)]
struct RawWindow {
    used_percent: Option<f64>,
    limit_window_seconds: Option<i64>,
    reset_at: Option<i64>,
}

#[derive(Deserialize)]
struct SpendControl {
    individual_limit: Option<IndividualLimit>,
}

#[derive(Deserialize)]
struct IndividualLimit {
    remaining_percent: Option<f64>,
    reset_at: Option<i64>,
}

#[derive(Debug, PartialEq)]
enum Allowance {
    NoAccount,
    Unavailable(&'static str),
    Windows(Vec<QuotaWindow>),
}

#[derive(Debug, PartialEq)]
struct QuotaWindow {
    id: &'static str,
    label: &'static str,
    left: f64,
    duration: Option<i64>,
    reset: Option<i64>,
}

impl UsageResponse {
    fn allowance(self) -> Allowance {
        let mut windows = Vec::new();
        if let Some(rate) = self.rate_limit {
            let primary = if matches!(self.plan_type.as_deref(), Some("free" | "go")) {
                MONTH
            } else {
                5 * 3600
            };
            for (id, raw, fallback) in [
                ("primary", rate.primary_window, primary),
                ("secondary", rate.secondary_window, WEEK),
            ] {
                let Some(raw) = raw else { continue };
                let Some(used) = raw.used_percent else {
                    continue;
                };
                let seconds = raw
                    .limit_window_seconds
                    .filter(|value| *value > 0)
                    .unwrap_or(fallback);
                let label = if seconds >= MONTH {
                    "Monthly"
                } else if seconds >= WEEK {
                    "Weekly"
                } else {
                    "Session"
                };
                windows.push(QuotaWindow {
                    id,
                    label,
                    left: (100. - used).clamp(0., 100.),
                    duration: Some(seconds),
                    reset: raw.reset_at.filter(|n| *n > 0),
                });
            }
        }
        windows.sort_by_key(|window| window.duration);
        if let Some(individual) = self
            .spend_control
            .and_then(|control| control.individual_limit)
            && let Some(left) = individual.remaining_percent
        {
            windows.push(QuotaWindow {
                id: "individual",
                label: "Monthly credit limit",
                left: left.clamp(0., 100.),
                duration: None,
                reset: individual.reset_at.filter(|n| *n > 0),
            });
        }
        if windows.is_empty() {
            Allowance::Unavailable("No limits reported.")
        } else {
            Allowance::Windows(windows)
        }
    }
}

impl Allowance {
    fn rows(&self, now: i64) -> Vec<UsageRow> {
        match self {
            Self::NoAccount => Vec::new(),
            Self::Unavailable(message) => vec![UsageRow::new("Limits", None, "Unavailable".into())
                .hint(*message)
                .open_usage()],
            Self::Windows(windows) => windows
                .iter()
                .map(|window| {
                    let left = window.left.round() as u8;
                    let tick = window.time_left(now);
                    UsageRow::new(
                        window.label,
                        Some(f32::from(left) / 100.),
                        format!("{left}%"),
                    )
                    .allowance(
                        window.id,
                        tick,
                        window.pace(now),
                        window.reset_countdown(now),
                    )
                    .open_usage()
                })
                .collect(),
        }
    }
}

impl QuotaWindow {
    fn remaining_share(&self, now: i64) -> Option<f64> {
        Some(((self.reset?.saturating_sub(now)) as f64 / self.duration? as f64).clamp(0., 1.))
    }

    fn time_left(&self, now: i64) -> Option<f32> {
        self.remaining_share(now)
            .map(|ratio| (ratio * 100.).round() as f32 / 100.)
    }

    fn pace(&self, now: i64) -> Option<&'static str> {
        self.reset_date(now)?;
        let gap = self.remaining_share(now)? * 100. - self.left;
        Some(if gap > 5. {
            "Using quota faster than planned"
        } else if gap < -5. {
            "Using quota slower than planned"
        } else {
            "On pace"
        })
    }

    fn reset_date(&self, now: i64) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp(self.reset.filter(|stamp| *stamp > now)?, 0)
    }

    fn reset_countdown(&self, now: i64) -> Option<String> {
        let minutes = (self.reset_date(now)?.timestamp() - now) / 60;
        Some(if minutes >= 1440 {
            format!("Resets in {}d {}h", minutes / 1440, minutes % 1440 / 60)
        } else if minutes >= 60 {
            format!("Resets in {}h {}m", minutes / 60, minutes % 60)
        } else if minutes > 0 {
            format!("Resets in {minutes}m")
        } else {
            "Resets in less than a minute".into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        automations::Automations,
        settings::SettingsStore,
        store::ThreadState,
        theme,
        thread::Thread,
        thread_details::{ThreadDetails, WorkspaceAction},
    };
    use gpui::{Modifiers, TestAppContext};
    use serde_json::{json, Value};
    use std::{cell::Cell, rc::Rc};

    fn allowance(response: Value) -> Allowance {
        serde_json::from_value::<UsageResponse>(response)
            .unwrap()
            .allowance()
    }

    #[test]
    fn reads_codex_windows_independently_of_their_slot() {
        let response = json!({
            "account_id": "fixture",
            "plan_type": "plus",
            "rate_limit": {
                "primary_window": {"used_percent": 85, "limit_window_seconds": 604800, "reset_at": 2000000060},
                "secondary_window": {"used_percent": 32, "limit_window_seconds": 18000, "reset_at": 2000009000}
            },
            "additional_rate_limits": [{"limit_name":"other_model","rate_limit":{"primary_window":{"used_percent": 100}}}],
            "spend_control": {"individual_limit":{"remaining_percent":52,"reset_at":2000000060}}
        });
        let Allowance::Windows(windows) = allowance(response) else {
            panic!("missing quota")
        };
        assert_eq!(
            windows
                .iter()
                .map(|w| (w.id, w.label, w.left))
                .collect::<Vec<_>>(),
            [
                ("secondary", "Session", 68.),
                ("primary", "Weekly", 15.),
                ("individual", "Monthly credit limit", 52.)
            ]
        );
        assert_eq!(windows[0].time_left(2000000000), Some(0.5));
        assert_eq!(
            windows[0].pace(2000000000),
            Some("Using quota slower than planned")
        );
        assert_eq!(
            windows[0].reset_countdown(2000000000).as_deref(),
            Some("Resets in 2h 30m")
        );
        assert_eq!(
            windows[1].pace(2000000060 - WEEK),
            Some("Using quota faster than planned")
        );
        assert_eq!(
            windows[1].reset_countdown(2000000060 - WEEK).as_deref(),
            Some("Resets in 7d 0h")
        );
        assert_eq!(windows[2].time_left(2000000000), None);
        assert_eq!(windows[2].pace(2000000000), None);
        assert_eq!(
            windows[2].reset_countdown(2000000000).as_deref(),
            Some("Resets in 1m")
        );
        assert_eq!(
            windows[2].reset_countdown(2000000001).as_deref(),
            Some("Resets in less than a minute")
        );
        assert_eq!(windows[2].reset_countdown(2000000060), None);
    }

    #[test]
    fn classifies_free_and_unknown_windows_without_inventing_quota() {
        for plan in ["free", "go", "pro"] {
            let Allowance::Windows(windows) = allowance(json!({"plan_type":plan, "rate_limit":{
                "primary_window": {"used_percent":120, "reset_at":-1}, "secondary_window":{"reset_at":123}
            }})) else {
                panic!("missing primary window")
            };
            let window = &windows[0];
            assert_eq!(windows.len(), 1);
            assert_eq!(
                window.label,
                if plan == "pro" { "Session" } else { "Monthly" }
            );
            assert_eq!(window.left, 0.);
            assert_eq!(window.pace(1), None);
            assert_eq!(window.reset_countdown(1), None);
        }
        assert_eq!(
            allowance(json!({"rate_limit":null})),
            Allowance::Unavailable("No limits reported.")
        );
        assert!(Allowance::NoAccount.rows(0).is_empty());
    }

    #[test]
    fn cache_deduplicates_polling_and_discards_previous_account_results() {
        let now = Instant::now();
        let mut cache = QuotaCache::default();
        let first = AuthRevision {
            length: 10,
            modified: None,
        };
        let second = AuthRevision {
            length: 11,
            modified: None,
        };
        let pending = cache.begin(first, now, false).unwrap();
        assert_eq!(cache.begin(first, now, true), None);
        let next = cache.begin(second, now, false).unwrap();
        assert!(!cache.finish(pending, Allowance::NoAccount, now));
        assert!(cache.pending && cache.result.is_none());
        assert!(cache.finish(next, Allowance::Unavailable("No limits reported."), now));
        assert_eq!(
            cache.begin(second, now + POLL_INTERVAL - Duration::from_secs(1), false),
            None
        );
        let refresh = cache.begin(second, now + POLL_INTERVAL, false).unwrap();
        assert!(cache.finish(refresh, Allowance::NoAccount, now + POLL_INTERVAL));
        assert!(cache.begin(second, now + POLL_INTERVAL, true).is_some());
        assert!(cache.begin(first, now + POLL_INTERVAL, false).is_some());
        assert!(cache.result.is_none());
    }

    #[test]
    fn native_quota_meter_opens_usage_and_tracks_the_selected_provider() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("auth.json");
        AuthStore::open_at(&path)
            .unwrap()
            .set(OPENAI_CODEX, micro_auth::Credential::api_key("local-test"))
            .unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            cx.set_global(Automations::default());
            SettingsStore::update(cx, |settings| {
                settings.thread_details_items.insert("usage".into(), true);
            });
            let cache = cx.new(|_| {
                let mut cache = QuotaCache::default();
                let now = Instant::now();
                let request = cache.begin(AuthRevision::read(&path), now, false).unwrap();
                cache.finish(
                    request,
                    allowance(json!({"rate_limit":{"primary_window":{
                        "used_percent":90,
                        "reset_at": Utc::now().timestamp() + 4 * 3600,
                    }}})),
                    now,
                );
                cache
            });
            cx.set_global(QuotaSource {
                path: path.clone(),
                cache,
            });
        });
        let (panel, cx) = app.add_window_view(|window, cx| {
            let mut state = ThreadState::new("Codex", None);
            state.chat = true;
            state.model = Some((OPENAI_CODEX.into(), "gpt".into()));
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadDetails::new(thread, window, cx)
        });
        cx.run_until_parked();
        let meter = cx.debug_bounds("thread-meter-Session").unwrap();
        assert_eq!(meter.size.height, gpui::px(22.));
        assert_eq!(
            cx.debug_bounds("thread-meter-track-Session")
                .unwrap()
                .size
                .height,
            gpui::px(3.)
        );
        assert!(cx.debug_bounds("quota-hover-card").is_none());
        cx.simulate_mouse_move(meter.center(), None, Modifiers::default());
        cx.run_until_parked();
        let card = cx
            .debug_bounds("quota-hover-card")
            .expect("hovering opens the quota card");
        assert!(card.top() >= meter.bottom());
        assert!((card.right() - meter.right()).abs() <= gpui::px(1.));
        assert!(card.size.width > gpui::px(100.) && card.size.width <= gpui::px(224.));
        cx.simulate_mouse_move(
            gpui::point(gpui::px(0.), gpui::px(0.)),
            None,
            Modifiers::default(),
        );
        cx.run_until_parked();
        assert!(cx.debug_bounds("quota-hover-card").is_none());
        let opened = Rc::new(Cell::new(false));
        let subscription = cx.update(|_, cx| {
            let opened = opened.clone();
            cx.subscribe(&panel, move |_, event, _| {
                if matches!(event, WorkspaceAction::Usage) {
                    opened.set(true);
                }
            })
        });
        cx.simulate_click(meter.center(), Modifiers::default());
        assert!(opened.get());
        drop(subscription);
        let thread = panel.read_with(cx, |panel, _| panel.thread.clone());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.state.model = Some(("openrouter".into(), "test".into()));
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("thread-meter-Session").is_none());
    }

    #[tokio::test]
    async fn stored_non_subscription_key_never_reaches_a_quota_request() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("auth.json");
        let store = AuthStore::open_at(&path).unwrap();
        store
            .set(OPENAI_CODEX, micro_auth::Credential::api_key("local-test"))
            .unwrap();
        assert_eq!(
            fetch(&path).await,
            Allowance::Unavailable("This account has no subscription limits.")
        );
    }
}
