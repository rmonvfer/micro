use gpui::{div, prelude::*, px, AnyElement, Context, Pixels};

use crate::{theme::Theme, workspace::Workspace};

pub(in crate::workspace) struct RightPanelSheet {
    pub(in crate::workspace) panel: AnyElement,
    pub(in crate::workspace) progress: f32,
}

impl RightPanelSheet {
    pub(in crate::workspace) fn width(viewport: Pixels) -> Pixels {
        if viewport <= px(760.) {
            (viewport * 0.88).min(px(384.))
        } else {
            (viewport * 0.42).clamp(px(320.), px(448.))
        }
    }

    pub(in crate::workspace) fn render(
        self,
        theme: &Theme,
        title_bar_height: Pixels,
        cx: &mut Context<Workspace>,
    ) -> impl IntoElement {
        div()
            .id("right-panel-sheet")
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("right-panel-backdrop")
                    .debug_selector(|| "right-panel-backdrop".into())
                    .absolute()
                    .inset_0()
                    .top(title_bar_height)
                    .occlude()
                    .bg(theme.surface.opacity(0.60 * self.progress))
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        cx.stop_propagation();
                        if workspace.panel_visible(cx) {
                            workspace.toggle_surface_panel(window, cx);
                        }
                    })),
            )
            .child(
                div()
                    .id("right-panel-sheet-content")
                    .role(gpui::Role::Dialog)
                    .aria_label("Workspace panel")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-32.) * (1. - self.progress))
                    .opacity(self.progress)
                    .occlude()
                    .child(self.panel),
            )
    }
}
