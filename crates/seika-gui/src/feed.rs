//! Keep a partially visible message at the same screen position when earlier rows change height.
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, ScrollHandle, Styled, Window, canvas, point, px,
};
use std::cell::Cell;
use std::rc::Rc;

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
    pub fn before_feed(self, handle: ScrollHandle) -> impl IntoElement {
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
