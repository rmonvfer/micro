use super::*;
use crate::tokio_bridge::Tokio;
use micro_auth::{AuthStore, LoginFlow, LoginOption};
use tokio::sync::oneshot;

enum SignInStep {
    Loading,
    Choose {
        title: String,
        methods: Vec<LoginOption>,
    },
    ApiKey(Arc<AuthStore>),
    Device {
        url: String,
        code: String,
    },
    Browser {
        url: String,
        instructions: String,
        prompt: String,
        note: Option<String>,
        paste: Option<oneshot::Sender<String>>,
    },
    Failed,
    Cancelled,
    Finished,
}

pub(in crate::settings_page) struct ProviderSignIn {
    provider: String,
    path: Result<PathBuf, String>,
    method: Option<String>,
    step: SignInStep,
    error: Option<String>,
    input: Entity<TextInput>,
    busy: bool,
    task: Option<Task<()>>,
    _input_events: Subscription,
}

struct SignedIn(Vec<ProviderStatus>);
impl EventEmitter<SignedIn> for ProviderSignIn {}

impl SettingsPage {
    pub(crate) fn cancel_provider_login(&mut self, cx: &mut Context<Self>) {
        if let Some((login, _)) = self.provider_login.take() {
            login.update(cx, |login, cx| {
                login.task = None;
                login.step = SignInStep::Cancelled;
                login.clear_input(cx);
            });
        }
    }

    pub(in crate::settings_page) fn begin_provider_login(
        &mut self,
        provider: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_provider_login(cx);
        self.provider_to_add = Some(provider.clone());
        self.provider_step = AddStep::Authenticate;
        self.show_all_providers = true;
        let path = self.provider_store_path.clone();
        let login = cx.new(|cx| ProviderSignIn::new(provider.clone(), path, window, cx));
        let done = cx.subscribe(&login, move |page, _, event: &SignedIn, cx| {
            page.provider_status_revision = page.provider_status_revision.wrapping_add(1);
            page.providers = Load::Ready(event.0.clone());
            page.provider_checked_at = Some(std::time::Instant::now());
            page.provider_errors.refresh = None;
            page.provider_errors.account.remove(&provider);
            page.select_provider(provider.clone(), cx);
            page.load_models(cx);
        });
        self.provider_login = Some((login, done));
        cx.notify();
    }
}

impl ProviderSignIn {
    pub(super) fn finished(&self) -> bool {
        matches!(self.step, SignInStep::Finished)
    }

    fn new(
        provider: String,
        path: Result<PathBuf, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::secret("", cx));
        let events = cx.subscribe_in(
            &input,
            window,
            |login: &mut Self, _, event: &TextInputEvent, _, cx| match event {
                TextInputEvent::Confirmed => login.submit(cx),
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Cancelled => {}
            },
        );
        let mut login = Self {
            provider,
            path,
            step: SignInStep::Loading,
            method: None,
            error: None,
            input,
            busy: false,
            task: None,
            _input_events: events,
        };
        login.begin(None, window, cx);
        login
    }

    fn clear_input(&mut self, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text("", cx));
    }

    fn begin(&mut self, method: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.task = None;
        self.clear_input(cx);
        self.step = SignInStep::Loading;
        self.error = None;
        self.busy = true;
        self.method = method.clone();
        let provider = self.provider.clone();
        let path = self.path.clone();
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = Tokio::spawn_result(cx, async move {
                let store = Arc::new(AuthStore::open_at(path.map_err(anyhow::Error::msg)?)?);
                let options = micro_runtime::login_options(&provider, method.as_deref())?;
                let flow = store
                    .begin_login_with(&provider, method.as_deref(), &options)
                    .await?;
                Ok((store, flow))
            })
            .await;
            let _ = this.update_in(cx, |login, window, cx| {
                login.busy = false;
                match result {
                    Ok((store, flow)) => login.show_flow(store, flow, window, cx),
                    Err(error) => {
                        login.step = SignInStep::Failed;
                        login.error = Some(error.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn show_flow(
        &mut self,
        store: Arc<AuthStore>,
        flow: LoginFlow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match flow {
            LoginFlow::Choose { title, options, .. } => {
                self.step = SignInStep::Choose {
                    title,
                    methods: options,
                }
            }
            LoginFlow::ApiKey { .. } => {
                self.step = SignInStep::ApiKey(store);
                window.focus(&self.input.focus_handle(cx), cx);
            }
            LoginFlow::DeviceCode(pending) => {
                self.step = SignInStep::Device {
                    url: pending.verification_uri().to_owned(),
                    code: pending.user_code().to_owned(),
                };
                self.complete(
                    async move {
                        store.complete_device_login(&pending).await?;
                        Ok(store.status())
                    },
                    cx,
                );
            }
            LoginFlow::Browser(pending) => {
                let (send, receive) = oneshot::channel();
                self.step = SignInStep::Browser {
                    url: pending.url().to_owned(),
                    instructions: pending.instructions().to_owned(),
                    prompt: pending.prompt().to_owned(),
                    note: pending.note().map(str::to_owned),
                    paste: Some(send),
                };
                self.complete(
                    async move {
                        store
                            .complete_browser_login(&pending, async move { receive.await.ok() })
                            .await?;
                        Ok(store.status())
                    },
                    cx,
                );
            }
        }
    }

    fn complete(
        &mut self,
        operation: impl std::future::Future<Output = anyhow::Result<Vec<ProviderStatus>>>
            + Send
            + 'static,
        cx: &mut Context<Self>,
    ) {
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = Tokio::spawn_result(cx, operation).await;
            let _ = this.update(cx, |login, cx| {
                login.busy = false;
                match result {
                    Ok(statuses) => {
                        login.step = SignInStep::Finished;
                        login.error = None;
                        login.clear_input(cx);
                        cx.emit(SignedIn(statuses));
                    }
                    Err(error) => {
                        login.error = Some(error.to_string());
                        if !matches!(login.step, SignInStep::ApiKey(_)) {
                            login.step = SignInStep::Failed;
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let value = self.input.read(cx).text().trim();
        if self.busy || value.is_empty() {
            return;
        }
        if value.len() > 16_384 {
            self.error = Some("Enter a value of 16,384 bytes or fewer.".into());
            cx.notify();
            return;
        }
        let value = value.to_owned();
        self.error = None;
        match &mut self.step {
            SignInStep::ApiKey(store) => {
                let store = store.clone();
                let provider = self.provider.clone();
                self.busy = true;
                self.complete(
                    async move {
                        store.store_api_key(&provider, &value)?;
                        Ok(store.status())
                    },
                    cx,
                );
            }
            SignInStep::Browser { paste, .. } => {
                if let Some(send) = paste.take() {
                    let _ = send.send(value);
                    self.clear_input(cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        self.error = super::super::oauth_flow::open_trusted_url(url)
            .err()
            .map(str::to_owned);
        cx.notify();
    }

    fn link_controls(&self, url: &str, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let open = url.to_owned();
        let weak = cx.weak_entity();
        super::super::oauth_flow::oauth_link_controls(
            "provider-open-browser",
            "copy-provider-url",
            url,
            theme,
            move |_, cx| {
                let _ = weak.update(cx, |login, cx| login.open_url(&open, cx));
            },
        )
    }

    fn credential_control(
        &self,
        label: &str,
        action: &'static str,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = !self.busy && !self.input.read(cx).text().trim().is_empty();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(
                div()
                    .text_size(LabelSize::Default.rems())
                    .child(label.to_owned()),
            )
            .child(
                field_frame(self.input.focus_handle(cx).is_focused(window), theme)
                    .debug_selector(|| "provider-login-input".into())
                    .w(px(288.).min((window.viewport_size().width - px(96.)).max(px(64.))))
                    .child(self.input.clone()),
            )
            .child(
                primary_button("provider-submit-credential", action, theme)
                    .debug_selector(|| "provider-submit-credential".into())
                    .when(enabled, |b| {
                        b.on_click(cx.listener(|login, _, _, cx| login.submit(cx)))
                    })
                    .when(!enabled, |b| b.opacity(0.55).cursor_default()),
            )
    }
}

impl Render for ProviderSignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let content =
            match &self.step {
                SignInStep::Loading => loading_card("Preparing sign-in…", &theme),
                SignInStep::Choose { title, methods } => div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(title.clone())
                    .children(methods.iter().map(|method| {
                        let id = method.id.clone();
                        let selector = format!("provider-login-method-{id}");
                        button(
                            SharedString::from(selector.clone()),
                            None,
                            method.label.clone(),
                            &theme,
                        )
                        .debug_selector(move || selector)
                        .on_click(cx.listener(
                            move |login, _, window, cx| login.begin(Some(id.clone()), window, cx),
                        ))
                    }))
                    .into_any_element(),
                SignInStep::ApiKey(_) => self
                    .credential_control("API key", "Connect", window, &theme, cx)
                    .into_any_element(),
                SignInStep::Device { url, code } => div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child("Enter this code on the sign-in page.")
                    .child(super::super::oauth_flow::device_code_chip(
                        "copy-provider-code",
                        code.clone(),
                        &theme,
                    ))
                    .child(self.link_controls(url, &theme, cx))
                    .child(
                        div()
                            .text_color(theme.text_muted)
                            .child("Waiting for authorization…"),
                    )
                    .into_any_element(),
                SignInStep::Browser {
                    url,
                    instructions,
                    prompt,
                    note,
                    paste,
                } => div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(instructions.clone())
                    .children(note.clone())
                    .child(self.link_controls(url, &theme, cx))
                    .when(paste.is_some(), |col| {
                        col.child(self.credential_control(prompt, "Continue", window, &theme, cx))
                    })
                    .into_any_element(),
                SignInStep::Failed => button("retry-provider-login", None, "Try again", &theme)
                    .debug_selector(|| "retry-provider-login".into())
                    .on_click(cx.listener(|login, _, window, cx| {
                        login.begin(login.method.clone(), window, cx)
                    }))
                    .into_any_element(),
                SignInStep::Cancelled => div().into_any_element(),
                SignInStep::Finished => div()
                    .debug_selector(|| "provider-sign-in-finished".into())
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .child(icon(
                        "circle-check",
                        IconSize::Medium.rems(),
                        theme.success(),
                    ))
                    .child("Authenticated")
                    .into_any_element(),
            };
        div()
            .flex()
            .flex_col()
            .items_start()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .text_size(LabelSize::Default.rems())
            .child(content)
            .when_some(self.error.as_deref(), |panel, message| {
                panel.child(inline_failure("provider-login-error", message, &theme))
            })
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use gpui::{size, Modifiers, TestAppContext, VisualTestContext};
    use std::time::{Duration, Instant};

    fn wait_for(cx: &mut VisualTestContext, id: &'static str) -> gpui::Bounds<Pixels> {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(bounds) = cx.debug_bounds(id) {
                return bounds;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "missing {id}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn click(cx: &mut VisualTestContext, id: &'static str) {
        let bounds = wait_for(cx, id);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }

    #[test]
    fn native_wizard_recovers_status_and_auth_errors_and_stores_a_key_in_the_selected_provider() {
        let dir = tempfile::tempdir().unwrap();
        let credential_path = dir.path().join("auth.json");
        std::fs::write(&credential_path, "invalid json").unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            cx.bind_keys(crate::text_input::key_bindings());
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.simulate_resize(size(px(1150.), px(900.)));
        cx.run_until_parked();
        page.update_in(cx, |page, _, cx| {
            page.provider_store_path = Ok(credential_path.clone());
            page.providers = Load::Loading;
            page.open_providers(cx);
        });
        wait_for(cx, "provider-status-message");
        std::fs::write(&credential_path, "{}").unwrap();
        click(cx, "retry-provider-status");
        wait_for(cx, "add-provider-option-openai");

        click(cx, "add-provider-option-openai");
        click(cx, "provider-wizard-next");
        std::fs::write(&credential_path, "invalid json").unwrap();
        click(cx, "provider-wizard-next");
        wait_for(cx, "provider-login-error");
        cx.update(|_, cx| {
            let page = page.read(cx);
            assert_eq!(page.provider_to_add.as_deref(), Some("openai"));
            assert!(page.provider_login.is_some());
            assert!(!page.provider_login.as_ref().unwrap().0.read(cx).finished());
        });
        std::fs::write(&credential_path, "{}").unwrap();
        click(cx, "retry-provider-login");
        click(cx, "provider-login-method-api_key");
        let field = wait_for(cx, "provider-login-input");
        cx.simulate_click(field.center(), Modifiers::default());
        cx.simulate_input("placeholder-for-an-isolated-test");
        cx.simulate_keystrokes("enter");
        wait_for(cx, "provider-sign-in-finished");
        let store = AuthStore::open_at(&credential_path).unwrap();
        assert_eq!(
            store.get("openai"),
            Some(micro_auth::Credential::api_key(
                "placeholder-for-an-isolated-test"
            ))
        );
        cx.update(|_, cx| {
            let page = page.read(cx);
            assert_eq!(page.selected_provider.as_deref(), Some("openai"));
            assert!(matches!(page.provider_step, AddStep::Authenticate));
            assert!(page
                .provider_login
                .as_ref()
                .unwrap()
                .0
                .read(cx)
                .input
                .read(cx)
                .text()
                .is_empty());
        });

        page.update_in(cx, |page, _, cx| {
            page.cancel_provider_login(cx);
            page.provider_add_only = false;
            page.show_all_providers = false;
            cx.notify();
        });
        std::fs::write(&credential_path, "invalid json").unwrap();
        click(cx, "provider-sign-out");
        wait_for(cx, "provider-account-error");
        page.update_in(cx, |page, _, cx| page.refresh_providers(cx));
        wait_for(cx, "provider-status-message");
        assert!(cx.debug_bounds("provider-sign-out").is_some());
        std::fs::write(&credential_path, "{}").unwrap();
        click(cx, "retry-provider-status");
        wait_for(cx, "provider-list-add");
        assert!(cx.debug_bounds("provider-status-message").is_none());
        page.update_in(cx, |page, window, cx| {
            page.begin_provider_login("anthropic".into(), window, cx);
        });
        click(cx, "provider-login-method-oauth");
        click(cx, "provider-login-method-copy_code");
        wait_for(cx, "provider-login-input");
        let pending = cx.update(|_, cx| {
            let login = page.read(cx).provider_login.as_ref().unwrap().0.clone();
            assert!(matches!(login.read(cx).step, SignInStep::Browser { .. }));
            login
        });
        click(cx, "cancel-provider-setup");
        cx.update(|_, cx| {
            assert!(page.read(cx).provider_login.is_none());
            assert!(matches!(pending.read(cx).step, SignInStep::Cancelled));
            assert!(pending.read(cx).task.is_none());
        });
        assert!(AuthStore::open_at(&credential_path)
            .unwrap()
            .get("anthropic")
            .is_none());
    }
}
