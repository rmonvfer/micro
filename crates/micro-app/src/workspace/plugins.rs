//! Workspace integration for plugins: harness requests, context snapshots, and plugin pages.

use super::{OpenSettings, SurfaceTab, Workspace};
use crate::plugin::{HarnessRequest, PluginHub};
use gpui::{App, Context, Window};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

impl Workspace {
    pub(crate) fn open_plugin_page(
        &mut self,
        key: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .plugin_page
            .as_ref()
            .is_some_and(|(current, _, _)| current == key)
        {
            self.plugin_page = None;
            cx.notify();
            return;
        }
        let Some(hub) = PluginHub::get(cx) else {
            return;
        };
        let entry = hub
            .read(cx)
            .registry()
            .pages
            .iter()
            .find(|p| p.view.key() == key || p.view.id == key)
            .cloned();
        let Some(page) = entry else {
            return;
        };
        let props = json!({
            "params": {
                "activeProject": self.active_project(cx).map(|p| p.display().to_string()),
            }
        });
        let mounted = hub.update(cx, |hub, cx| hub.mount("page", &page.view, props, cx));
        let Some(view) = mounted else {
            return;
        };
        let sub = cx.observe(&view, |_, _, cx| cx.notify());
        self.settings_page = None;
        self.compare = None;
        self.plugin_page = Some((page.view.key(), view, sub));
        self.context_menu = None;
        self.push_plugin_context(cx);
        cx.notify();
    }

    pub(crate) fn push_plugin_context(&self, cx: &App) {
        let Some(hub) = PluginHub::get(cx) else {
            return;
        };
        let projects = self.plugin_projects_json(cx);
        let threads = self.plugin_threads_json(cx);
        let hub_ref = hub.read(cx);
        hub_ref.push_context("projects", projects, cx);
        hub_ref.push_context("threads", threads, cx);

        if let Ok(auth) = micro_plugin::PluginAuth::open() {
            for info in &hub_ref.registry().plugins {
                if let Some(manifest) = &info.manifest {
                    for provider in &manifest.auth_providers {
                        let status = auth.status(provider);
                        hub_ref.push_context(
                            &format!("auth:{}", provider.id),
                            json!({
                                "connected": status.connected,
                                "accountLabel": status.source,
                            }),
                            cx,
                        );
                    }
                }
            }
        }
    }

    fn plugin_projects_json(&self, cx: &App) -> Value {
        let mut seen = BTreeSet::new();
        for p in &self.recent_projects {
            seen.insert(p.clone());
        }
        for thread in self.threads.values() {
            let t = thread.read(cx);
            if !t.state.chat {
                seen.insert(t.project.clone());
            }
        }
        let active = self.active_project(cx);
        let list: Vec<Value> = seen
            .into_iter()
            .map(|p| {
                let is_active = active.as_ref() == Some(&p);
                let root = p.display().to_string();
                let name = crate::store::project_name(&p);
                json!({ "root": root, "name": name, "active": is_active })
            })
            .collect();
        Value::Array(list)
    }

    fn thread_summary_json(&self, thread: &gpui::Entity<crate::thread::Thread>, cx: &App) -> Value {
        let t = thread.read(cx);
        let session_id = t
            .state
            .session_id
            .clone()
            .unwrap_or_else(|| t.state.key.clone());
        json!({
            "id": t.state.key,
            "sessionId": session_id,
            "projectRoot": t.project.display().to_string(),
            "title": t.state.title,
            "chat": t.state.chat,
            "status": format!("{:?}", t.status).to_lowercase(),
            "active": self.active.as_ref() == Some(thread),
        })
    }

    fn plugin_threads_json(&self, cx: &App) -> Value {
        let list: Vec<Value> = self
            .threads
            .values()
            .map(|thread| self.thread_summary_json(thread, cx))
            .collect();
        Value::Array(list)
    }

    fn find_thread(
        &self,
        id: Option<&str>,
        cx: &App,
    ) -> Option<gpui::Entity<crate::thread::Thread>> {
        if let Some(tid) = id {
            self.threads
                .values()
                .find(|th| {
                    let r = th.read(cx);
                    r.state.key == tid || r.state.session_id.as_deref() == Some(tid)
                })
                .cloned()
        } else {
            self.active.clone()
        }
    }

    pub(crate) fn handle_plugin_harness(
        &mut self,
        req: HarnessRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match req.method.as_str() {
            "projects.list" => req.respond(Ok(self.plugin_projects_json(cx))),
            "projects.get_scope" => {
                let scope: Vec<Value> = if !self.sidebar_project_scope.is_empty() {
                    self.sidebar_project_scope
                        .iter()
                        .map(|p| Value::String(p.display().to_string()))
                        .collect()
                } else {
                    self.active_project(cx)
                        .into_iter()
                        .map(|p| Value::String(p.display().to_string()))
                        .collect()
                };
                req.respond(Ok(Value::Array(scope)));
            }
            "threads.list" => req.respond(Ok(self.plugin_threads_json(cx))),
            "threads.get" => {
                let target_id = req.args.get("sessionId").and_then(|v| v.as_str());
                let found = self
                    .find_thread(target_id, cx)
                    .map(|t| self.thread_summary_json(&t, cx));
                req.respond(Ok(found.unwrap_or(Value::Null)));
            }
            "threads.create" => {
                let project = req
                    .args
                    .get("projectRoot")
                    .or_else(|| req.args.get("project"))
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .or_else(|| self.active_project(cx));
                let prompt = req
                    .args
                    .get("prompt")
                    .and_then(|v| {
                        v.as_str()
                            .or_else(|| v.get("text").and_then(|t| t.as_str()))
                    })
                    .map(str::to_string);
                match project {
                    Some(folder) => self.start_default_thread(Some(folder), window, cx),
                    None => self.start_default_thread(None, window, cx),
                }
                let Some(thread) = self.active.clone() else {
                    req.respond(Err("failed to create thread".into()));
                    return;
                };
                if let Some(prompt_text) = prompt {
                    thread.update(cx, |t, cx| {
                        t.send_prompt(crate::engine::Prompt::text(prompt_text), cx)
                    });
                }
                let r = thread.read(cx);
                let session_id = r
                    .state
                    .session_id
                    .clone()
                    .unwrap_or_else(|| r.state.key.clone());
                req.respond(Ok(json!({ "sessionId": session_id, "id": r.state.key })));
            }
            "threads.prompt" | "threads.steer" => {
                let prompt = req
                    .args
                    .get("prompt")
                    .or_else(|| req.args.get("message"))
                    .and_then(|v| {
                        v.as_str()
                            .or_else(|| v.get("text").and_then(|t| t.as_str()))
                    })
                    .map(str::to_string);
                let Some(prompt_text) = prompt else {
                    req.respond(Err("missing `prompt` text".into()));
                    return;
                };
                let target_id = req
                    .args
                    .get("sessionId")
                    .or_else(|| req.args.get("threadId"))
                    .and_then(|v| v.as_str());
                let Some(thread) = self.find_thread(target_id, cx) else {
                    req.respond(Err("no matching thread".into()));
                    return;
                };
                thread.update(cx, |t, cx| {
                    t.send_prompt(crate::engine::Prompt::text(prompt_text), cx)
                });
                req.respond(Ok(json!({ "disposition": "sent" })));
            }
            "threads.abort" => {
                let target_id = req
                    .args
                    .get("sessionId")
                    .or_else(|| req.args.get("threadId"))
                    .and_then(|v| v.as_str());
                if let Some(thread) = self.find_thread(target_id, cx) {
                    thread.update(cx, |t, cx| t.stop(cx));
                    req.respond(Ok(Value::Null));
                } else {
                    req.respond(Err("no matching thread".into()));
                }
            }
            "threads.focus" => {
                let target_id = req
                    .args
                    .get("sessionId")
                    .or_else(|| req.args.get("threadId"))
                    .and_then(|v| v.as_str());
                if let Some(thread) = self.find_thread(target_id, cx) {
                    self.activate(thread, window, cx);
                    req.respond(Ok(Value::Null));
                } else {
                    req.respond(Err("thread not found".into()));
                }
            }
            "navigation.open_page" => {
                let id = req
                    .args
                    .get("pageId")
                    .or_else(|| req.args.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let key = if id.contains(':') {
                    id.to_string()
                } else {
                    format!("{}:{id}", req.plugin)
                };
                self.open_plugin_page(&key, window, cx);
                req.respond(Ok(Value::Null));
            }
            "navigation.open_surface" => {
                let id = req
                    .args
                    .get("surfaceId")
                    .or_else(|| req.args.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let key = if id.contains(':') {
                    id.to_string()
                } else {
                    format!("{}:{id}", req.plugin)
                };
                if let Some(tab) = self.install_plugin_surface(&key, cx) {
                    self.select_surface(tab, window, cx);
                    let instance_id = match tab {
                        SurfaceTab::Plugin(num) => format!("plugin:{num}"),
                        _ => key,
                    };
                    req.respond(Ok(json!({ "instanceId": instance_id })));
                } else {
                    req.respond(Err(format!("surface `{key}` not found")));
                }
            }
            "navigation.close_surface" => {
                if let Some(id_str) = req.args.get("instanceId").and_then(|v| v.as_str())
                    && let Some(num) = id_str
                        .strip_prefix("plugin:")
                        .and_then(|s| s.parse::<u64>().ok())
                {
                    self.close_surface(SurfaceTab::Plugin(num), window, cx);
                }
                req.respond(Ok(Value::Null));
            }
            "navigation.open_builtin" => {
                let kind = req.args.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                match kind {
                    "diff" => self.select_surface(SurfaceTab::Diff, window, cx),
                    "files" => self.select_surface(SurfaceTab::Files, window, cx),
                    "terminal" => self.select_surface(SurfaceTab::Terminal, window, cx),
                    "browser" => self.select_surface(SurfaceTab::Browser(0), window, cx),
                    other => {
                        req.respond(Err(format!("unknown built-in surface `{other}`")));
                        return;
                    }
                }
                req.respond(Ok(Value::Null));
            }
            "navigation.open_settings" => {
                self.open_settings(&OpenSettings, window, cx);
                req.respond(Ok(Value::Null));
            }
            other => req.respond(Err(format!("unknown harness method `{other}`"))),
        }
    }
}
