use super::*;
use crate::components::TruncateText;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

#[derive(Clone, Debug)]
struct Process {
    pid: u32,
    parent: u32,
    name: String,
    cpu: f32,
    kib: u64,
}

struct Snapshot {
    root: Process,
    children: Vec<Process>,
}

impl Snapshot {
    fn read() -> Result<Self, String> {
        let (stdout, probe) = crate::services::diagnostics::read_ps_table()?;
        Self::from_ps(&stdout, std::process::id(), probe)
    }

    fn from_ps(list: &str, pid: u32, probe: u32) -> Result<Self, String> {
        let mut processes = BTreeMap::<u32, Process>::new();
        let mut children = BTreeMap::<u32, Vec<u32>>::new();
        for line in list.lines() {
            let mut fields = line.split_whitespace();
            let process = (|| {
                Some(Process {
                    pid: fields.next()?.parse().ok()?,
                    parent: fields.next()?.parse().ok()?,
                    cpu: fields.next()?.parse().ok()?,
                    kib: fields.next()?.parse().ok()?,
                    name: fields.collect::<Vec<_>>().join(" "),
                })
            })();
            if let Some(process) = process
                && process.pid != probe
            {
                children
                    .entry(process.parent)
                    .or_default()
                    .push(process.pid);
                processes.insert(process.pid, process);
            }
        }
        let root = processes
            .remove(&pid)
            .ok_or("Harness was absent from the process sample.")?;
        let mut descendants = Vec::new();
        let mut queue = vec![pid];
        let mut visited = BTreeSet::from([pid]);
        while let Some(parent) = queue.pop() {
            for id in children.remove(&parent).unwrap_or_default() {
                if visited.insert(id)
                    && let Some(process) = processes.remove(&id)
                {
                    queue.push(id);
                    descendants.push(process);
                }
            }
        }
        descendants.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then_with(|| a.pid.cmp(&b.pid)));
        Ok(Self {
            root,
            children: descendants,
        })
    }
}

const INTERVAL: Duration = Duration::from_secs(10);
const HISTORY: Duration = Duration::from_secs(600);

struct Sample {
    time: Instant,
    cpu: f32,
    pids: Vec<u32>,
}

#[derive(Default)]
pub(in crate::settings_page) struct Diagnostics {
    snapshot: Option<Snapshot>,
    samples: VecDeque<Sample>,
    pending: bool,
    last: Option<Instant>,
    error: Option<String>,
}

impl Diagnostics {
    pub(in crate::settings_page) fn due(&self) -> bool {
        !self.pending && self.last.is_none_or(|last| last.elapsed() >= INTERVAL)
    }
}

impl SettingsPage {
    pub(in crate::settings_page) fn refresh_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.diagnostics.pending {
            return;
        }
        self.diagnostics.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { Snapshot::read() })
                .await;
            let _ = this.update(cx, |page, cx| {
                let state = &mut page.diagnostics;
                state.pending = false;
                let now = Instant::now();
                state.last = Some(now);
                state.error = result.as_ref().err().cloned();
                state
                    .samples
                    .retain(|sample| sample.time.elapsed() < HISTORY);
                if let Ok(snapshot) = result {
                    let cpu =
                        snapshot.root.cpu + snapshot.children.iter().map(|p| p.cpu).sum::<f32>();
                    let pids = std::iter::once(snapshot.root.pid)
                        .chain(snapshot.children.iter().map(|process| process.pid))
                        .collect();
                    if state.samples.len() >= 60 {
                        state.samples.pop_front();
                    }
                    state.samples.push_back(Sample {
                        time: now,
                        cpu,
                        pids,
                    });
                    state.snapshot = Some(snapshot);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub(in crate::settings_page) struct DiagnosticsSettingsPanel;

impl DiagnosticsSettingsPanel {
    pub(in crate::settings_page) fn render(
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let state = &page.diagnostics;
        let mut rows = vec![div()
            .flex()
            .justify_between()
            .items_center()
            .p(theme.spacing(DynamicSpacing::Base12))
            .child(
                button(
                    "back-to-maintenance",
                    Some("chevron-left"),
                    "Maintenance",
                    theme,
                )
                .on_click(
                    cx.listener(|page, _, _, cx| page.select_section(Section::Maintenance, cx)),
                ),
            )
            .child(
                button(
                    "refresh-diagnostics",
                    Some("refresh-cw"),
                    if state.pending {
                        "Refreshing…"
                    } else {
                        "Refresh"
                    },
                    theme,
                )
                .debug_selector(|| "refresh-diagnostics".into())
                .on_click(cx.listener(|page, _, _, cx| page.refresh_diagnostics(cx))),
            )
            .into_any_element()];
        if let Some(error) = &state.error {
            rows.push(
                notice_card("Could not read processes", error.clone(), theme).into_any_element(),
            );
        }
        if let Some(snapshot) = &state.snapshot {
            let totals = [
                ("Child Processes", snapshot.children.len().to_string()),
                (
                    "CPU",
                    format!(
                        "{:.1}%",
                        snapshot.children.iter().map(|p| p.cpu).sum::<f32>()
                    ),
                ),
                (
                    "Memory",
                    memory(snapshot.children.iter().map(|p| p.kib).sum()),
                ),
                ("Harness PID", snapshot.root.pid.to_string()),
            ];
            let mut processes = vec![stats(totals, theme).into_any_element()];
            if snapshot.children.is_empty() {
                processes.push(
                    div()
                        .px(theme.spacing(DynamicSpacing::Base16))
                        .py(theme.spacing(DynamicSpacing::Base12))
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child("No live descendant processes found.")
                        .into_any_element(),
                );
            } else {
                for process in &snapshot.children {
                    let name = Path::new(&process.name)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(&process.name);
                    processes.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base12))
                            .px(theme.spacing(DynamicSpacing::Base16))
                            .py(theme.spacing(DynamicSpacing::Base08))
                            .text_size(LabelSize::Small.rems())
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate_text()
                                    .child(name.to_owned()),
                            )
                            .child(format!("PID {}", process.pid))
                            .child(format!("{:.1}% CPU", process.cpu))
                            .child(memory(process.kib))
                            .into_any_element(),
                    );
                }
            }
            rows.push(
                SettingsSection::render("Live Processes", processes, theme).into_any_element(),
            );
            let processes: BTreeSet<_> = state
                .samples
                .iter()
                .flat_map(|sample| &sample.pids)
                .collect();
            let cpu_time = state
                .samples
                .iter()
                .zip(state.samples.iter().skip(1))
                .filter_map(|(a, b)| {
                    let elapsed = b.time.duration_since(a.time);
                    (elapsed <= INTERVAL * 2)
                        .then(|| elapsed.as_secs_f32() * (a.cpu + b.cpu) / 200.)
                })
                .sum::<f32>();
            let history = [
                ("CPU Time", format!("{cpu_time:.1} s")),
                ("Samples", state.samples.len().to_string()),
                ("Interval", format!("{} s", INTERVAL.as_secs())),
                ("Processes", processes.len().to_string()),
            ];
            rows.push(
                SettingsSection::render(
                    "Resource History",
                    vec![
                        stats(history, theme).into_any_element(),
                        ProcessResourceHistoryChart::render(&state.samples, theme)
                            .into_any_element(),
                    ],
                    theme,
                )
                .into_any_element(),
            );
        } else if state.pending {
            rows.push(loading_card("Loading live processes…", theme));
        }
        rows
    }
}

struct ProcessResourceHistoryChart;

impl ProcessResourceHistoryChart {
    fn render(samples: &VecDeque<Sample>, theme: &Theme) -> Div {
        let mut buckets = [(0f32, 0f32, 0u32); 60];
        for sample in samples {
            let age = sample.time.elapsed().as_secs() / INTERVAL.as_secs();
            if age < buckets.len() as u64 {
                let index = buckets.len() - age as usize - 1;
                let (sum, peak, count) = &mut buckets[index];
                *sum += sample.cpu;
                *peak = peak.max(sample.cpu);
                *count += 1;
            }
        }
        let max = buckets.iter().map(|(_, peak, _)| *peak).fold(1., f32::max);
        div().p(theme.spacing(DynamicSpacing::Base12)).child(
            div()
                .h(px(112.))
                .flex()
                .items_end()
                .gap(theme.spacing(DynamicSpacing::Base02))
                .p(theme.spacing(DynamicSpacing::Base08))
                .rounded(RADIUS_MD)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.badge_fill())
                .children(
                    buckets
                        .into_iter()
                        .enumerate()
                        .map(|(index, (sum, peak, count))| {
                            div()
                                .id(("process-history-bucket", index))
                                .h_full()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .when(count > 0, |bucket| {
                                    let avg = sum / count as f32;
                                    let mark = |value: f32, opacity| {
                                        div()
                                            .absolute()
                                            .bottom_0()
                                            .w_full()
                                            .h(relative((value / max).max(0.02)))
                                            .rounded_t(RADIUS_SM)
                                            .bg(theme.text.opacity(opacity))
                                    };
                                    let text =
                                        format!("Average CPU {avg:.1}%, peak CPU {peak:.1}%");
                                    bucket
                                        .aria_label(text.clone())
                                        .tooltip(tooltip(text))
                                        .child(mark(peak, 0.15))
                                        .child(mark(avg, 0.6))
                                })
                        }),
                ),
        )
    }
}

fn memory(kib: u64) -> String {
    if kib < 1024 {
        format!("{kib} KiB")
    } else {
        format!("{:.1} MiB", kib as f64 / 1024.)
    }
}

fn stats<const N: usize>(items: [(&'static str, String); N], theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .p(theme.spacing(DynamicSpacing::Base16))
        .gap(theme.spacing(DynamicSpacing::Base16))
        .children(items.into_iter().map(|(label, value)| {
            div()
                .min_w(px(84.))
                .flex_1()
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base04))
                .child(
                    div()
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(LabelSize::Large.rems())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(value),
                )
        }))
}

#[cfg(all(test, feature = "dev-control"))]
impl Diagnostics {
    pub(super) fn last_pid_is(&self, pid: u32) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.root.pid == pid)
    }
    pub(super) fn sample_count(&self) -> usize {
        self.samples.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn processes_are_scoped_to_the_harness_tree_and_exclude_the_probe_itself() {
        let sample = Snapshot::from_ps("3 1 77.0 2048 Other\n31 11 3.0 768 /Applications/Helper Tool\n11 10 5.5 4096 shell\n10 1 2.0 5120 Harness\n77 10 53.0 512 ps",10,77).unwrap();
        assert_eq!(sample.root.name, "Harness");
        assert_eq!(
            sample.children.iter().map(|p| p.pid).collect::<Vec<_>>(),
            [11, 31]
        );
        assert_eq!(sample.children[1].name, "/Applications/Helper Tool");
    }
}
