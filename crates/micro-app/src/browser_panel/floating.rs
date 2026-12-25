use gpui::size;

use crate::floating_panel::{open_floating_panel, FloatingPanelWindow, FloatingWindowSpec};

use super::*;

pub(super) type FloatingWindow = FloatingPanelWindow;

impl BrowserPanel {
    pub(super) fn floating_in(&self, window: &Window) -> bool {
        self.floating
            .as_ref()
            .is_some_and(|floating| floating.is_window(window))
    }

    pub(crate) fn toggle_detached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.floating.is_some() {
            self.return_to_dock(Some(window), cx);
        } else {
            self.open_floating(window, cx);
        }
    }

    fn open_floating(&mut self, owner: &Window, cx: &mut Context<Self>) {
        open_floating_panel(
            owner,
            cx.weak_entity(),
            FloatingWindowSpec {
                title: "Browser",
                min_size: size(px(420.), px(280.)),
                initial_size: size(px(620.), px(480.)),
            },
            |panel| panel.floating.is_none(),
            |panel, floating, cx| {
                panel.floating = Some(floating);
                panel.refresh_title_poll(cx);
                cx.emit(BrowserEvent::Changed);
                cx.notify();
            },
            |panel, cx| panel.return_to_dock(None, cx),
            |panel, cx| panel.discard_floating(cx),
            |panel, error, cx| {
                panel.notice = Some(format!("Could not open floating browser. {error}").into());
                cx.notify();
            },
            cx,
        );
    }

    fn return_to_dock(&mut self, close: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(floating) = self.floating.take() else {
            return;
        };
        if let Some(native) = &self.native {
            native.hide();
        }
        if let Some(window) = close {
            floating.close(Some(window), cx);
        }
        self.refresh_title_poll(cx);
        cx.emit(BrowserEvent::BringBack);
        cx.notify();
    }

    pub(crate) fn discard_floating(&mut self, cx: &mut Context<Self>) {
        if let Some(floating) = self.floating.take() {
            if let Some(native) = &self.native {
                native.hide();
            }
            floating.close_deferred(cx);
            self.refresh_title_poll(cx);
        }
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_close_floating(&self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let floating = self
            .floating
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No floating browser is open"))?;
        floating.debug_close("browser", cx)
    }

    pub(super) fn detached_placeholder(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme.spacing(crate::theme::DynamicSpacing::Base08))
            .bg(theme.surface)
            .text_color(theme.text)
            .font_family(theme::UI_FONT_FAMILY)
            .child(self.label())
            .child(
                button(
                    "browser-bring-back",
                    Some("panel-right"),
                    "Bring back to panel",
                    theme,
                )
                .on_click(cx.listener(|panel, _: &ClickEvent, window, cx| {
                    panel.return_to_dock(Some(window), cx);
                })),
            )
            .into_any_element()
    }
}
