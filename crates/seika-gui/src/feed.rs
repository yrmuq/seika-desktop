//! Keep a partially visible message at the same screen position when earlier rows change height.
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement, Pixels, ScrollHandle, Styled, Window, canvas, div, point, px,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

// A Fenwick tree stores corrections to the estimated height, so a jump skips whole blocks.
const ESTIMATE: f32 = 66.;
pub(crate) const PADDING: f32 = 10.;
#[derive(Default)]
struct Heights {
    // Measured height and partial sum of corrections, both in logical pixels.
    rows: Vec<(f32, f32)>,
}
impl Heights {
    fn resize(&mut self, total: usize) {
        if self.rows.is_empty() {
            self.rows.resize(total, (ESTIMATE, 0.));
            return;
        }
        self.rows.truncate(total);
        while self.rows.len() < total {
            let end = self.rows.len() + 1;
            let correction = self.correction(end - 1) - self.correction(end & (end - 1));
            self.rows.push((ESTIMATE, correction));
        }
    }

    fn set(&mut self, index: usize, height: f32) {
        let delta = height - self.rows[index].0;
        if delta == 0. || height <= 0. {
            return;
        }
        self.rows[index].0 = height;
        let mut i = index;
        while i < self.rows.len() {
            self.rows[i].1 += delta;
            i |= i + 1;
        }
    }

    fn correction(&self, mut end: usize) -> f32 {
        let mut sum = 0.;
        while end > 0 {
            sum += self.rows[end - 1].1;
            end &= end - 1;
        }
        sum
    }

    fn height(&self, end: usize) -> f32 {
        end as f32 * ESTIMATE + self.correction(end)
    }

    fn row_at(&self, y: f32) -> usize {
        let mut start = 0;
        let mut end = self.rows.len();
        while start < end {
            let mid = (start + end) / 2;
            if self.height(mid + 1) <= y {
                start = mid + 1;
            } else {
                end = mid;
            }
        }
        start.min(self.rows.len().saturating_sub(1))
    }
}

#[derive(Default)]
pub(crate) struct Layout {
    heights: Heights,
    rows: Range<usize>,
    shifted_view: Option<(usize, usize)>,
}

pub(crate) struct Slice {
    pub rows: Range<usize>,
    pub above: Pixels,
    pub below: Pixels,
}

impl Layout {
    // Each frame has one spacer on either side, including at the ends of the list.
    pub fn ready(&self, scroll: &ScrollHandle, total: usize) -> bool {
        !self.rows.is_empty()
            && self.heights.rows.len() == total
            && scroll.children_count() == self.rows.len() + 2
            && scroll.bounds().size.height > px(0.)
    }

    fn message(&self, child: usize) -> Option<usize> {
        (1..=self.rows.len())
            .contains(&child)
            .then(|| self.rows.start + child - 1)
    }

    pub fn top(&self, scroll: &ScrollHandle) -> Option<(usize, Pixels)> {
        if self.rows.is_empty() {
            return None;
        }
        let (child, offset) = scroll.logical_scroll_top();
        if child == 0 && self.rows.start == 0 {
            let first = scroll.bounds_for_item(1)?;
            return Some((0, first.top() + scroll.offset().y - scroll.bounds().top()));
        }
        Some((self.message(child)?, offset))
    }

    pub fn visible_end(&self, scroll: &ScrollHandle, total: usize) -> Option<usize> {
        if !self.ready(scroll, total) {
            return None;
        }
        let child = scroll.bottom_item().min(self.rows.len());
        let bounds = scroll.bounds_for_item(child)?;
        let bottom = scroll.bounds().bottom() + px(1.);
        let child = if bounds.bottom() + scroll.offset().y > bottom {
            child.checked_sub(1)?
        } else {
            child
        };
        let row = self.message(child)?;
        (scroll.bounds_for_item(child)?.bottom() + scroll.offset().y > scroll.bounds().top())
            .then_some(row)
    }

    pub fn prepend(&mut self, added: usize, scroll: &ScrollHandle) {
        if added == 0 {
            return;
        }
        // Shift the viewport, but never let receipts use bounds from the previous page.
        self.shifted_view = self.ready(scroll, self.heights.rows.len()).then(|| {
            let first = self.message(scroll.top_item()).unwrap_or(self.rows.start);
            let last = self
                .message(scroll.bottom_item())
                .unwrap_or(self.rows.end - 1);
            (first + added, last + added)
        });
        self.rows = 0..0;
        let rows = &mut self.heights.rows;
        rows.resize(rows.len() + added, (ESTIMATE, 0.));
        rows.rotate_right(added);
        for row in rows.iter_mut() {
            row.1 = row.0 - ESTIMATE;
        }
        for i in added..rows.len() {
            let parent = i | (i + 1);
            if parent < rows.len() {
                rows[parent].1 += rows[i].1;
            }
        }
    }

    pub fn slice(
        &mut self,
        scroll: &ScrollHandle,
        total: usize,
        focus: Option<usize>,
        height: f32,
        live: bool,
    ) -> Slice {
        let measured = self.ready(scroll, self.heights.rows.len());
        if measured && live {
            for (child, index) in self.rows.clone().enumerate() {
                if let Some(bounds) = scroll.bounds_for_item(child + 1) {
                    self.heights.set(index, bounds.size.height.into());
                }
            }
        }
        let visible = measured
            .then(|| {
                let y = f32::from(-scroll.offset().y) - PADDING;
                let top = self
                    .message(scroll.top_item())
                    .unwrap_or_else(|| self.heights.row_at(y));
                let bottom = self.message(scroll.bottom_item()).unwrap_or_else(|| {
                    self.heights
                        .row_at(y + f32::from(scroll.bounds().size.height))
                });
                (top, bottom.max(top))
            })
            .or(self.shifted_view);
        let rows = rendered_rows(total, visible, focus, height);
        if live {
            self.shifted_view = None;
            self.heights.resize(total);
            self.rows = rows.clone();
        }
        let (above, below) = if self.heights.rows.len() == total {
            (
                self.heights.height(rows.start),
                self.heights.height(total) - self.heights.height(rows.end),
            )
        } else {
            (
                rows.start as f32 * ESTIMATE,
                (total - rows.end) as f32 * ESTIMATE,
            )
        };
        Slice {
            rows,
            above: px(above),
            below: px(below),
        }
    }
}

fn rendered_rows(
    total: usize,
    measured: Option<(usize, usize)>,
    focus: Option<usize>,
    height: f32,
) -> Range<usize> {
    const EXTRA: usize = 6;
    if let Some((top, bottom)) = measured
        && top < total
        && focus.is_none_or(|i| (top..=bottom.saturating_add(1)).contains(&i))
    {
        let end = bottom
            .max(focus.unwrap_or(bottom))
            .saturating_add(EXTRA + 1);
        return top.saturating_sub(EXTRA)..total.min(end);
    }
    let rows = (height / 24.).ceil() as usize + EXTRA;
    let focus = focus.unwrap_or(0).min(total);
    focus.saturating_sub(rows)..total.min(focus.saturating_add(rows + 1))
}

pub(super) fn viewport(
    feed: impl IntoElement,
    position: Option<ReadingPosition>,
    handle: ScrollHandle,
    bounce: f32,
) -> impl IntoElement {
    // Move the anchor and the rows together so bounce never becomes a scroll correction.
    div()
        .flex_1()
        .min_h_0()
        .relative()
        .when(bounce.abs() > 0.1, |view| view.top(px(bounce)))
        .flex()
        .flex_col()
        .when_some(position, |view, pos| view.child(pos.before_feed(handle)))
        .child(feed)
}

pub(super) struct ReadingPosition {
    index: usize,
    offset: Pixels,
    layout: Rc<Cell<Option<LayoutId>>>,
}

impl ReadingPosition {
    pub fn new((index, offset): (usize, Pixels)) -> Self {
        Self {
            index,
            offset,
            layout: Default::default(),
        }
    }

    pub fn row(position: Option<&Self>, index: usize, row: impl IntoElement) -> AnyElement {
        let row = row.into_any_element();
        match position {
            Some(p) if p.index == index => TrackedRow {
                row,
                layout: p.layout.clone(),
            }
            .into_any(),
            _ => row,
        }
    }

    // Runs after layout but before the scrollable div clamps its offset and paints its children.
    // Using the previous frame's row heights here would expose one wrong frame per loaded image.
    fn before_feed(self, handle: ScrollHandle) -> impl IntoElement {
        canvas(
            move |viewport, window, _| {
                if let Some(id) = self.layout.get() {
                    let y = viewport.top() - window.layout_bounds(id).top() + self.offset;
                    handle.set_offset(point(px(0.), y));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

// Forward the original row's layout, without adding any children to the scroll handle.
struct TrackedRow {
    row: AnyElement,
    layout: Rc<Cell<Option<LayoutId>>>,
}

impl Element for TrackedRow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = self.row.request_layout(window, cx);
        self.layout.set(Some(id));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overscroll_moves_the_view_without_changing_the_reading_position() {
        use gpui::{AppContext, Context, InteractiveElement, Render, StatefulInteractiveElement};

        struct Feed(ScrollHandle, Rc<Cell<f32>>);
        impl Render for Feed {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let position = ReadingPosition::new(self.0.logical_scroll_top());
                let row =
                    ReadingPosition::row(Some(&position), 0, div().h(px(400.)).flex_shrink_0());
                let feed = div()
                    .id("messages")
                    .track_scroll(&self.0)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(row);
                div().h(px(100.)).flex().flex_col().child(viewport(
                    feed,
                    Some(position),
                    self.0.clone(),
                    self.1.get(),
                ))
            }
        }

        gpui_platform::headless().run(|cx| {
            let handle = ScrollHandle::new();
            let bounce = Rc::new(Cell::new(0.));
            let view = Feed(handle.clone(), bounce.clone());
            let window = cx.open_window(Default::default(), |_, cx| cx.new(|_| view));
            cx.spawn(async move |cx| {
                let window = window.await.unwrap();
                cx.update_window(window.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    assert_eq!(handle.max_offset().y, px(300.));
                    let top = handle.bounds().top();
                    for (y, shift) in [(-300., -6.), (0., 6.), (-135., -3.)] {
                        handle.set_offset(point(px(0.), px(y)));
                        for dy in [shift, shift / 2., 0.] {
                            bounce.set(dy);
                            window.refresh();
                            window.draw(cx).clear(cx);
                            // GPUI rounds the visual displacement to the nearest screen pixel.
                            assert!((handle.bounds().top() - top - px(dy)).abs() <= px(0.5));
                            assert_eq!(handle.offset().y, px(y));
                        }
                    }
                    cx.quit();
                })
                .unwrap();
            })
            .detach();
        });
    }

    #[test]
    fn spacer_heights_follow_measured_rows_and_page_boundaries() {
        let mut layout = Layout::default();
        layout.heights.resize(13);
        layout.heights.set(0, 105.);
        layout.heights.set(3, 310.);
        layout.heights.set(3, 205.);
        layout.heights.set(12, 35.);
        layout.heights.resize(17);
        let mut heights = vec![ESTIMATE; 17];
        heights[0] = 105.;
        heights[3] = 205.;
        heights[12] = 35.;
        for added in [0, 3, 50, 100] {
            layout.prepend(added, &ScrollHandle::new());
            heights.splice(..0, std::iter::repeat_n(ESTIMATE, added));
            let mut y = 0.;
            for (i, h) in heights.iter().enumerate() {
                assert_eq!(layout.heights.height(i), y);
                assert_eq!(layout.heights.row_at(y), i);
                assert_eq!(layout.heights.row_at(y + h - 1.), i);
                y += h;
            }
            assert_eq!(layout.heights.height(heights.len()), y);
        }
    }

    #[test]
    fn spacer_slots_are_never_message_indices() {
        let mut layout = Layout::default();
        let scroll = ScrollHandle::new();
        let page = layout.slice(&scroll, 10_000, Some(3000), 720., true);
        assert_eq!(layout.message(0), None);
        assert_eq!(layout.message(1), Some(page.rows.start));
        assert_eq!(layout.message(page.rows.len()), Some(page.rows.end - 1));
        assert_eq!(layout.message(page.rows.len() + 1), None);
        assert_eq!(
            page.above + page.below,
            px((10_000 - page.rows.len()) as f32 * ESTIMATE)
        );
        let copy = layout.slice(&scroll, 10_000, Some(8000), 720., false);
        assert!(copy.rows.contains(&8000));
        assert_eq!(layout.rows, page.rows);
        assert!(layout.slice(&scroll, 0, None, 0., true).rows.is_empty());
        assert_eq!(layout.top(&scroll), None);
    }

    #[test]
    fn long_feeds_limit_rich_rows_but_always_render_the_target() {
        let browsing = rendered_rows(10_000, Some((800, 813)), None, 1080.);
        assert!(browsing.contains(&800) && browsing.contains(&813));
        assert!(browsing.len() < 32);
        let jump = rendered_rows(10_000, Some((800, 813)), Some(4_000), 1080.);
        assert!(jump.contains(&4_000));
        assert!(jump.len() < 128);
        let bottom = rendered_rows(10_000, None, Some(9_999), 1080.);
        assert_eq!(bottom.end, 10_000);
    }
}
