//! Shared floating window host for detachable workspace panels (Browser, Device).

use gpui::{
    div, prelude::*, AnyWindowHandle, App, Bounds, Context, Entity, Focusable, Pixels, Render,
    Size, Subscription, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowKind,
    WindowOptions,
};

use crate::settings::SettingsStore;

/// Active floating window handle and its owner-window close subscription.
pub(crate) struct FloatingPanelWindow {
    pub(crate) handle: AnyWindowHandle,
    pub(crate) owner: AnyWindowHandle,
    _owner_closed: Subscription,
}

impl FloatingPanelWindow {
    pub(crate) fn is_window(&self, window: &Window) -> bool {
        self.handle == window.window_handle()
    }

    pub(crate) fn close(self, current_window: Option<&mut Window>, cx: &mut App) {
        if let Some(window) = current_window
            && window.window_handle() == self.handle
        {
            window.remove_window();
            return;
        }
        close_window(self.handle, cx);
    }

    pub(crate) fn close_deferred(self, cx: &mut App) {
        close_window(self.handle, cx);
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_close(&self, label: &str, cx: &mut App) -> anyhow::Result<()> {
        let native_window = self
            .handle
            .update(cx, |_, window, _| {
                let host = crate::native_view::host_view(window)?;
                unsafe { host.as_ref() }.window()
            })?
            .ok_or_else(|| anyhow::anyhow!("No AppKit window for floating {label}"))?;
        // AppKit runs the titlebar close after GPUI releases its update borrow.
        unsafe {
            let _: () = objc2::msg_send![
                &*native_window,
                performSelector: objc2::sel!(performClose:),
                withObject: Option::<&objc2::runtime::AnyObject>::None,
                afterDelay: 0.0_f64,
            ];
        }
        Ok(())
    }
}

/// Geometry and title configuration for a detachable floating panel window.
pub(crate) struct FloatingWindowSpec {
    pub(crate) title: &'static str,
    pub(crate) min_size: Size<Pixels>,
    pub(crate) initial_size: Size<Pixels>,
}

struct FloatingHost<P: Render + 'static> {
    panel: Entity<P>,
}

impl<P: Render + 'static> Render for FloatingHost<P> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.panel.clone())
    }
}

/// Open a floating window hosting `panel` on the next GPUI tick.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_floating_panel<P>(
    owner: &Window,
    panel: WeakEntity<P>,
    spec: FloatingWindowSpec,
    can_open: impl Fn(&P) -> bool + 'static,
    on_opened: impl Fn(&mut P, FloatingPanelWindow, &mut Context<P>) + 'static,
    on_should_close: impl Fn(&mut P, &mut Context<P>) + 'static,
    on_owner_closed: impl Fn(&mut P, &mut Context<P>) + 'static,
    on_error: impl Fn(&mut P, anyhow::Error, &mut Context<P>) + 'static,
    cx: &mut Context<P>,
) where
    P: Render + Focusable + 'static,
{
    let home = owner.window_handle();
    let display = owner.display(cx).map(|display| display.id());
    cx.defer(move |cx| {
        let Some(panel) = panel.upgrade() else { return };
        if !can_open(panel.read(cx)) {
            return;
        }
        let opening = cx.open_window(
            WindowOptions {
                kind: WindowKind::Floating,
                show: true,
                focus: true,
                window_min_size: Some(spec.min_size),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    display,
                    spec.initial_size,
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some(spec.title.into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                display_id: display,
                ..Default::default()
            },
            {
                let panel = panel.clone();
                move |window, cx| {
                    SettingsStore::apply_ui_rem_size(window, cx);
                    let handle = window.window_handle();
                    let weak = panel.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        let _ = weak.update(cx, |panel, cx| on_should_close(panel, cx));
                        true
                    });
                    let weak = panel.downgrade();
                    let owner_closed = cx.on_window_closed(move |cx, id| {
                        if id == home.window_id() {
                            let _ = weak.update(cx, |panel, cx| on_owner_closed(panel, cx));
                        }
                    });
                    panel.update(cx, |panel, cx| {
                        on_opened(
                            panel,
                            FloatingPanelWindow {
                                handle,
                                owner: home,
                                _owner_closed: owner_closed,
                            },
                            cx,
                        );
                    });
                    window.focus(&panel.focus_handle(cx), cx);
                    cx.new(|_| FloatingHost {
                        panel: panel.clone(),
                    })
                }
            },
        );
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                panel.update(cx, |panel, cx| on_error(panel, error, cx));
            }
        })
        .detach();
    });
}

fn close_window(handle: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    });
}
