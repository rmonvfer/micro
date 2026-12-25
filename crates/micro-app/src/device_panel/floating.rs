use gpui::size;

use crate::floating_panel::{open_floating_panel, FloatingPanelWindow, FloatingWindowSpec};

use super::*;

pub(super) type FloatingWindow = FloatingPanelWindow;

impl DevicePanel {
    pub(super) fn floating_in(&self, window: &Window) -> bool {
        self.floating
            .as_ref()
            .is_some_and(|floating| floating.is_window(window))
    }

    pub(crate) fn open_mini_player(&mut self, owner: &mut Window, cx: &mut Context<Self>) {
        if self.floating.is_some() {
            self.return_to_panel(Some(owner), cx);
            return;
        }
        self.viewport.update(cx, |viewport, _| viewport.hide());
        open_floating_panel(
            owner,
            cx.weak_entity(),
            FloatingWindowSpec {
                title: "Device",
                min_size: size(px(320.), px(360.)),
                initial_size: size(px(420.), px(700.)),
            },
            |panel| panel.floating.is_none() && panel.visible,
            |panel, floating, cx| {
                panel.floating = Some(floating);
                cx.notify();
            },
            |panel, cx| panel.return_to_panel(None, cx),
            |panel, cx| panel.discard_mini_player(cx),
            |panel, error, cx| {
                panel.errors = vec![format!("Could not open floating device: {error}")];
                cx.notify();
            },
            cx,
        );
    }

    fn return_to_panel(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(floating) = self.floating.take() else {
            return;
        };
        self.viewport.update(cx, |viewport, _| viewport.hide());
        if let Some(window) = window {
            floating.close(Some(window), cx);
        }
        cx.notify();
    }

    pub(super) fn discard_mini_player(&mut self, cx: &mut Context<Self>) {
        if let Some(floating) = self.floating.take() {
            self.viewport.update(cx, |viewport, _| viewport.hide());
            floating.close_deferred(cx);
            cx.notify();
        }
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_close_floating(&self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let floating = self
            .floating
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No floating device is open"))?;
        floating.debug_close("device", cx)
    }

    pub(super) fn floating_placeholder(
        &self,
        theme: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme.spacing(crate::theme::DynamicSpacing::Base08))
            .text_color(theme.text)
            .child("Device is in a floating window")
            .child(
                crate::components::button(
                    "device-return",
                    Some("panel-right"),
                    "Bring back to panel",
                    theme,
                )
                .on_click(
                    cx.listener(|panel, _, window, cx| panel.return_to_panel(Some(window), cx)),
                ),
            )
            .into_any_element()
    }
}
