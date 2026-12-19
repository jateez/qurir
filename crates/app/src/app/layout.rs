//! Pane sizes you can drag: the sidebar's width, and how the request and
//! response share the space beside it. Double-click an edge to reset it.
//! Both are remembered with the session.

use super::*;
use gpui::DragMoveEvent;

pub(super) const DEFAULT_SIDEBAR: f32 = SIDEBAR_WIDTH;
const MIN_SIDEBAR: f32 = 170.;
const MAX_SIDEBAR: f32 = 560.;
/// The request and the response are never narrower than this.
const MIN_PANE: f32 = 260.;
pub(super) const DEFAULT_SHARE: f32 = 0.5;
/// Where a pane edge can be grabbed, centred on the line.
const GRIP: f32 = 7.;

/// Dragging the sidebar's edge.
pub(super) struct ResizeSidebar;
/// Dragging the line between request and response.
pub(super) struct ResizeSplit;

/// What follows the mouse while dragging an edge: nothing (the edge itself moves).
struct Ghost;
impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The sidebar's width with the mouse at `x` from its left edge, in a row
/// `row` wide: leaves room for the panes beside it.
pub(super) fn sidebar_width(x: f32, row: f32) -> f32 {
    let max = (row - 2. * MIN_PANE).clamp(MIN_SIDEBAR, MAX_SIDEBAR);
    x.clamp(MIN_SIDEBAR, max)
}

/// The request's share of a `width`-wide area with the mouse at `x`.
pub(super) fn request_share(x: f32, width: f32) -> f32 {
    if width <= 2. * MIN_PANE {
        return DEFAULT_SHARE;
    }
    let min = MIN_PANE / width;
    (x / width).clamp(min, 1. - min)
}

impl Qurir {
    /// A thin strip over a pane's right border: drag it to resize, and
    /// double-click it to go back to the default.
    fn grip<T: 'static>(&self, id: &'static str, value: T, reset: fn(&mut Self), cx: &mut Context<Self>) -> Stateful<Div> {
        let accent = self.theme.accent;
        div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-(GRIP / 2.).floor()))
            .w(px(GRIP))
            .flex()
            .justify_center()
            .cursor_col_resize()
            .group(id)
            // A line shows where the edge is once you point at it.
            .child(div().w(px(2.)).h_full().group_hover(id, |d| d.bg(rgb(accent))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        reset(this);
                        cx.notify();
                    }
                }),
            )
            .on_drag(value, |_, _, _, cx| cx.new(|_| Ghost))
    }

    pub(super) fn sidebar_grip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.grip("sidebar-edge", ResizeSidebar, |this| this.sidebar_width = DEFAULT_SIDEBAR, cx)
    }

    pub(super) fn split_grip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.grip("split-edge", ResizeSplit, |this| this.request_share = DEFAULT_SHARE, cx)
    }

    /// On the row holding the sidebar: follow a dragged sidebar edge.
    pub(super) fn on_sidebar_drag(&mut self, event: &DragMoveEvent<ResizeSidebar>, cx: &mut Context<Self>) {
        let x = f32::from(event.event.position.x - event.bounds.left());
        let width = sidebar_width(x, f32::from(event.bounds.size.width));
        if width != self.sidebar_width {
            self.sidebar_width = width;
            cx.notify();
        }
    }

    /// On the row holding request and response: follow the dragged line.
    pub(super) fn on_split_drag(&mut self, event: &DragMoveEvent<ResizeSplit>, cx: &mut Context<Self>) {
        let x = f32::from(event.event.position.x - event.bounds.left());
        let share = request_share(x, f32::from(event.bounds.size.width));
        if share != self.request_share {
            self.request_share = share;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_stay_where_the_panes_still_fit() {
        assert_eq!(sidebar_width(300., 1600.), 300.);
        assert_eq!(sidebar_width(20., 1600.), MIN_SIDEBAR);
        assert_eq!(sidebar_width(900., 1600.), MAX_SIDEBAR);
        // A narrow window keeps room for both panes.
        assert_eq!(sidebar_width(500., 1000.), 1000. - 2. * MIN_PANE);

        assert_eq!(request_share(500., 1000.), 0.5);
        assert_eq!(request_share(0., 1000.), MIN_PANE / 1000.);
        assert_eq!(request_share(1000., 1000.), 1. - MIN_PANE / 1000.);
        // Too narrow to split unevenly: half each.
        assert_eq!(request_share(100., 400.), DEFAULT_SHARE);
    }
}
