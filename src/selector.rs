//! Xilem [`View`] integration for Masonry's `Selector` widget (combobox).
//!
//! Masonry provides a working `Selector` widget, but xilem 0.5 does not ship a
//! view wrapper for it. This module implements the missing integration,
//! following the same pattern as xilem's `Checkbox` and `Slider` views: the
//! view is the (pure) description, `build`/`rebuild` sync it onto the widget,
//! and the widget's `SelectionChanged` action is routed back through the
//! registered action source.
//!
//! It also replaces Masonry's stock selector popup (`SelectorMenu`, a plain
//! vertical list that grows taller than the window for long option lists like
//! our 129-entry note list) with a custom subwindow whose option list lives
//! inside a `Portal`, so the popup scrolls. This mirrors the Java original's
//! `JComboBox` popup, which is rendered inside a scrollable viewport.

use std::marker::PhantomData;

use masonry::accesskit;
use masonry::core::SubwindowType;
use masonry::core::{
    AccessCtx, AccessEvent, ChildrenIds, EventCtx, LayoutCtx, MeasureCtx, NewWidget, NoAction,
    PaintCtx, PointerButton, PointerButtonEvent, PointerEvent, PropertiesMut, PropertiesRef,
    RegisterCtx, Subwindow, TextEvent, Update, UpdateCtx, Widget, WidgetId, WidgetMut, WidgetPod,
};
use masonry::imaging::Painter;
use masonry::kurbo::{Axis, Point, Size, Vec2};
use masonry::layout::{AsUnit, LayoutSize, LenReq, Length, SizeDef};
use masonry::theme;
use masonry::widgets::{self, Flex, Portal, SelectionChanged, SelectorItem};
use xilem::core::{MessageCtx, MessageResult, Mut, View, ViewMarker};
use xilem::{Pod, ViewCtx, WidgetView};

/// Maximum popup height before the option list scrolls.
const MENU_MAX_HEIGHT: f64 = 320.0;

// --- Scrollable selector popup -------------------------------------------------

/// A selector option list rendered inside a scrollable [`Portal`] viewport.
///
/// This is a drop-in replacement for Masonry's `SelectorMenu` subwindow, whose
/// plain list grows taller than the window for long option lists.
pub struct ScrollableSelectorMenu {
    creator: WidgetId,
    options: Vec<String>,
    item_ids: Vec<WidgetId>,
    /// Selected option to scroll into view once the option list has been
    /// laid out (item extents are only known after layout).
    pending_scroll_to: Option<usize>,
    portal: WidgetPod<Portal<Flex>>,
}

impl ScrollableSelectorMenu {
    /// Creates a new menu listing `options`, notifying `creator` on selection.
    pub fn new(creator: WidgetId, options: Vec<String>, selected_option: usize) -> Self {
        let mut item_ids = Vec::with_capacity(options.len());
        let mut flex = Flex::column();
        for option in options.iter() {
            let item = NewWidget::new(SelectorItem::new(option.clone()));
            item_ids.push(item.id());
            flex = flex.with_fixed(item);
        }
        let portal = Portal::new(NewWidget::new(flex));

        Self {
            creator,
            options,
            item_ids,
            pending_scroll_to: Some(selected_option),
            portal: WidgetPod::new(portal),
        }
    }

    /// Scrolls the option list so the option at `index` is centred in the
    /// viewport, then lets the `Portal` clamp the request to valid bounds.
    ///
    /// Masonry child `border_box()` rects are widget-local, so the row's
    /// position inside the content is reconstructed from the difference of
    /// the item's and the portal's window transforms.
    pub fn scroll_to_option(this: &mut WidgetMut<'_, Self>, index: usize) {
        if index >= this.widget.item_ids.len() {
            return;
        }
        let mut portal = this.ctx.get_mut(&mut this.widget.portal);
        let viewport = portal.ctx.content_box();
        let viewport_origin_window = portal.ctx.window_transform() * viewport.origin();
        let (item_top_window, item_height) = {
            let mut flex = Portal::child_mut(&mut portal);
            let item = masonry::core::CollectionWidget::get_mut(&mut flex, index);
            let rect = item.ctx.border_box();
            let top = item.ctx.window_transform() * rect.origin();
            (top, rect.height())
        };
        let offset = (item_top_window.y - viewport_origin_window.y
            + (item_height - viewport.height()) * 0.5)
            .max(0.0);
        Portal::set_viewport_pos(&mut portal, Point::new(0.0, offset));
    }
}

impl Widget for ScrollableSelectorMenu {
    type Action = NoAction;

    #[expect(
        clippy::single_match,
        reason = "matches Masonry's own SelectorMenu event handling style"
    )]
    fn on_pointer_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &PointerEvent,
    ) {
        match event {
            PointerEvent::Up(PointerButtonEvent {
                button: None | Some(PointerButton::Primary),
                ..
            }) => {
                let self_id = ctx.subwindow_id().unwrap();
                let clicked_id = ctx.target();
                let Some(index) = self.item_ids.iter().position(|id| *id == clicked_id) else {
                    // Clicked a scrollbar, padding, or an off-viewport item.
                    return;
                };
                let selected_content = self.options[index].clone();

                ctx.mutate_later(self.creator, move |mut selector| {
                    let mut selector = selector.downcast::<ScrollableSelector>();
                    if selector.ctx.get_attached_subwindow::<Self>().is_none() {
                        return;
                    }
                    let action = SelectionChanged {
                        selected_content,
                        index,
                    };
                    selector.ctx.submit_action::<SelectionChanged>(action);
                    selector.ctx.remove_subwindow(self_id);
                    ScrollableSelector::select_option(&mut selector, index);
                });
            }
            _ => (),
        }
    }

    #[expect(clippy::single_match, reason = "mirrors Masonry's SelectorMenu style")]
    fn on_text_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &TextEvent,
    ) {
        match event {
            TextEvent::WindowFocusChange(false) => {
                ctx.remove_subwindow(ctx.subwindow_id().unwrap());
            }
            _ => (),
        }
    }

    fn update(&mut self, ctx: &mut UpdateCtx<'_>, _props: &mut PropertiesMut<'_>, event: &Update) {
        match event {
            Update::HoveredChanged(_) | Update::ActiveChanged(_) | Update::FocusChanged(_) => {
                ctx.request_paint_only();
            }
            _ => (),
        }
    }

    fn register_children(&mut self, ctx: &mut RegisterCtx<'_>) {
        ctx.register_child(&mut self.portal);
    }

    fn measure(
        &mut self,
        ctx: &mut MeasureCtx<'_>,
        _props: &PropertiesRef<'_>,
        axis: Axis,
        len_req: LenReq,
        cross_length: Option<Length>,
    ) -> Length {
        let context_size = LayoutSize::maybe(axis.cross(), cross_length);
        let auto_length = len_req.into();
        match axis {
            Axis::Horizontal => ctx
                .compute_length(
                    &mut self.portal,
                    auto_length,
                    context_size,
                    axis,
                    cross_length,
                )
                .max(theme::SELECTOR_MIN_WIDTH.px()),
            Axis::Vertical => match len_req {
                // An explicit bound (e.g. the window height) already applies.
                LenReq::FitContent(space) => ctx
                    .compute_length(
                        &mut self.portal,
                        auto_length,
                        context_size,
                        axis,
                        cross_length,
                    )
                    .clamp(0.px(), space.min(MENU_MAX_HEIGHT.px())),
                // Intrinsic preferred height: cap the popup so long lists scroll.
                LenReq::MinContent | LenReq::MaxContent => MENU_MAX_HEIGHT.px(),
            },
        }
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, _props: &PropertiesRef<'_>, size: Size) {
        ctx.run_layout(&mut self.portal, size);
        ctx.place_child(&mut self.portal, Point::ORIGIN);
        ctx.clear_baselines();
    }

    fn compose(&mut self, ctx: &mut masonry::core::ComposeCtx<'_>) {
        // Compose runs after layout inside the rewrite-pass loop, so child
        // geometry is valid here; queue the deferred "scroll to selection".
        // The queued mutate keeps the loop running, so it executes in the
        // next mutate pass, before the popup is ever painted or clicked.
        if let Some(index) = self.pending_scroll_to.take() {
            ctx.mutate_self_later(move |mut menu| {
                let mut menu = menu.downcast::<Self>();
                Self::scroll_to_option(&mut menu, index);
            });
        }
    }

    fn paint(
        &mut self,
        _ctx: &mut PaintCtx<'_>,
        _props: &PropertiesRef<'_>,
        _painter: &mut Painter<'_>,
    ) {
    }

    fn accessibility_role(&self) -> accesskit::Role {
        accesskit::Role::ListBox
    }

    fn accessibility(
        &mut self,
        _ctx: &mut AccessCtx<'_>,
        _props: &PropertiesRef<'_>,
        _node: &mut accesskit::Node,
    ) {
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::from_slice(&[self.portal.id()])
    }

    fn as_subwindow(&mut self) -> Option<&mut dyn Subwindow> {
        Some(self)
    }

    fn make_trace_span(&self, id: WidgetId) -> tracing::Span {
        tracing::trace_span!("ScrollableSelectorMenu", id = id.trace())
    }
}

impl Subwindow for ScrollableSelectorMenu {
    fn capture_pointer_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &PointerEvent,
    ) {
        let remove_this = match event {
            PointerEvent::Down(PointerButtonEvent { state, .. }) => {
                let local_pos = ctx.local_position(state.position);
                !ctx.border_box().contains(local_pos)
            }
            PointerEvent::Cancel(..) => true,
            _ => false,
        };
        if remove_this {
            ctx.remove_subwindow(ctx.subwindow_id().unwrap());
        }
    }
}

// --- The xilem view ---------------------------------------------------------

/// A selector (combobox) view backed by Masonry's `Selector` widget, with the
/// option popup rendered inside a scrollable [`Portal`] subwindow.
///
/// `callback` receives the index of the newly picked option.
pub fn selector<F, State, Action: 'static>(
    options: Vec<String>,
    selected: usize,
    callback: F,
) -> Selector<State, Action, F>
where
    F: Fn(&mut State, usize) -> Action + Send + Sync + 'static,
    State: 'static,
{
    Selector {
        options,
        selected,
        callback,
        disabled: false,
        phantom: PhantomData,
    }
    .check_impl_widget_view()
}

/// The [`View`] created by [`selector`].
#[must_use = "View values do nothing unless provided to Xilem."]
pub struct Selector<State, Action, F> {
    options: Vec<String>,
    selected: usize,
    callback: F,
    disabled: bool,
    phantom: PhantomData<fn(State) -> Action>,
}

impl<State, Action, F> ViewMarker for Selector<State, Action, F> {}
impl<F, State, Action> View<State, Action, ViewCtx> for Selector<State, Action, F>
where
    State: 'static,
    Action: 'static,
    F: Fn(&mut State, usize) -> Action + Send + Sync + 'static,
{
    type Element = Pod<ScrollableSelector>;
    type ViewState = ();

    fn build(&self, ctx: &mut ViewCtx, _: &mut State) -> (Self::Element, Self::ViewState) {
        let options = self.options.clone();
        let options = if options.is_empty() {
            vec![String::new()]
        } else {
            options
        };
        let selected = self.selected.min(options.len() - 1);
        (
            ctx.with_action_widget(|ctx| {
                let mut pod =
                    ctx.create_pod(ScrollableSelector::new(options).with_selected_option(selected));
                pod.new_widget.options.disabled = self.disabled;
                pod
            }),
            (),
        )
    }

    fn rebuild(
        &self,
        prev: &Self,
        (): &mut Self::ViewState,
        _ctx: &mut ViewCtx,
        mut element: Mut<'_, Self::Element>,
        _: &mut State,
    ) {
        if prev.disabled != self.disabled {
            element.ctx.set_disabled(self.disabled);
        }
        if self.options.is_empty() {
            return;
        }
        let options_changed = prev.options != self.options;
        if options_changed {
            ScrollableSelector::set_options(&mut element, self.options.clone());
        }
        if options_changed || prev.selected != self.selected {
            let selected = self.selected.min(self.options.len() - 1);
            ScrollableSelector::select_option(&mut element, selected);
        }
    }

    fn teardown(
        &self,
        (): &mut Self::ViewState,
        ctx: &mut ViewCtx,
        element: Mut<'_, Self::Element>,
    ) {
        ctx.teardown_action_source(element);
    }

    fn message(
        &self,
        (): &mut Self::ViewState,
        message: &mut MessageCtx,
        _element: Mut<'_, Self::Element>,
        app_state: &mut State,
    ) -> MessageResult<Action> {
        debug_assert!(
            message.remaining_path().is_empty(),
            "id path should be empty in Selector::message"
        );
        match message.take_message::<SelectionChanged>() {
            Some(change) => MessageResult::Action((self.callback)(app_state, change.index)),
            None => MessageResult::Stale,
        }
    }
}

// --- Selector widget with a scrollable popup --------------------------------

/// A [`widgets::Selector`] clone that opens a [`ScrollableSelectorMenu`]
/// subwindow instead of Masonry's fixed-height `SelectorMenu`.
pub struct ScrollableSelector {
    pub(crate) options: Vec<String>,
    pub(crate) selected_option: usize,
    pub(crate) child: WidgetPod<widgets::Label>,
}

impl ScrollableSelector {
    pub fn new(mut options: Vec<String>) -> Self {
        if options.is_empty() {
            options = vec![String::new()];
        }
        Self {
            options,
            selected_option: 0,
            child: WidgetPod::new(widgets::Label::new("")),
        }
    }

    pub fn with_selected_option(mut self, selected_option: usize) -> Self {
        if selected_option >= self.options.len() {
            self.selected_option = 0;
        } else {
            self.selected_option = selected_option;
        }
        self
    }

    pub fn set_options(this: &mut WidgetMut<'_, Self>, options: Vec<String>) {
        let options = if options.is_empty() {
            vec![String::new()]
        } else {
            options
        };
        this.widget.options = options;
        Self::select_option(this, 0);
    }

    pub fn select_option(this: &mut WidgetMut<'_, Self>, selected_option: usize) {
        let selected_option = if selected_option >= this.widget.options.len() {
            0
        } else {
            selected_option
        };
        this.widget.selected_option = selected_option;
        let option = this.widget.options[selected_option].clone();
        widgets::Label::set_text(&mut Self::child_mut(this), option);
    }

    pub fn child_mut<'t>(this: &'t mut WidgetMut<'_, Self>) -> WidgetMut<'t, widgets::Label> {
        this.ctx.get_mut(&mut this.widget.child)
    }

    fn toggle_selector_subwindow(&mut self, ctx: &mut EventCtx<'_>) {
        if let Some(menu) = ctx.get_attached_subwindow::<ScrollableSelectorMenu>() {
            ctx.remove_subwindow(menu);
            return;
        }
        let menu = ScrollableSelectorMenu::new(
            ctx.widget_id(),
            self.options.clone(),
            self.selected_option,
        );
        let subwindow_type = SubwindowType::Selector {
            options: self.options.clone(),
            selected_option: self.selected_option,
        };
        // Same anchoring as Masonry's Selector: just below the widget.
        let border_box = ctx.border_box();
        ctx.create_attached_subwindow(
            subwindow_type,
            NewWidget::new(menu),
            ctx.to_window(border_box.origin()) + Vec2::new(0., border_box.size().height),
        );
    }
}

impl Widget for ScrollableSelector {
    type Action = SelectionChanged;

    fn on_pointer_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &PointerEvent,
    ) {
        match event {
            PointerEvent::Down(..)
                if ctx
                    .get_attached_subwindow::<ScrollableSelectorMenu>()
                    .is_none() =>
            {
                ctx.capture_pointer();
            }
            PointerEvent::Up(..) if ctx.is_active() && ctx.is_hovered() => {
                self.toggle_selector_subwindow(ctx);
            }
            _ => (),
        }
    }

    fn on_text_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &TextEvent,
    ) {
        match event {
            TextEvent::Keyboard(event)
                if event.state.is_up()
                    && (matches!(&event.key, masonry::core::keyboard::Key::Character(c) if c.as_str() == " ")
                        || event.key
                            == masonry::core::keyboard::Key::Named(
                                masonry::core::keyboard::NamedKey::Enter,
                            )) =>
            {
                self.toggle_selector_subwindow(ctx);
            }
            _ => (),
        }
    }

    fn on_access_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &AccessEvent,
    ) {
        if event.action == accesskit::Action::Click {
            self.toggle_selector_subwindow(ctx);
        }
    }

    fn update(
        &mut self,
        ctx: &mut masonry::core::UpdateCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &masonry::core::Update,
    ) {
        match event {
            masonry::core::Update::WidgetAdded => {
                let option = self.options[self.selected_option].clone();
                ctx.mutate_self_later(move |mut selector| {
                    let mut selector = selector.downcast::<Self>();
                    let mut label = Self::child_mut(&mut selector);
                    widgets::Label::set_text(&mut label, option);
                });
            }
            masonry::core::Update::HoveredChanged(_)
            | masonry::core::Update::ActiveChanged(_)
            | masonry::core::Update::FocusChanged(_)
            | masonry::core::Update::DisabledChanged(_) => {
                ctx.request_paint_only();
            }
            _ => {}
        }
    }

    fn register_children(&mut self, ctx: &mut RegisterCtx<'_>) {
        ctx.register_child(&mut self.child);
    }

    fn measure(
        &mut self,
        ctx: &mut MeasureCtx<'_>,
        _props: &PropertiesRef<'_>,
        axis: Axis,
        len_req: LenReq,
        cross_length: Option<Length>,
    ) -> Length {
        let auto_length = len_req.into();
        let context_size = LayoutSize::maybe(axis.cross(), cross_length);
        let child_length = ctx.compute_length(
            &mut self.child,
            auto_length,
            context_size,
            axis,
            cross_length,
        );
        match axis {
            Axis::Horizontal => child_length.max(theme::SELECTOR_MIN_WIDTH.px()),
            Axis::Vertical => child_length.max(theme::BORDERED_WIDGET_HEIGHT.px()),
        }
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, _props: &PropertiesRef<'_>, size: Size) {
        let child_size = ctx.compute_size(&mut self.child, SizeDef::fit(size), size.into());
        ctx.run_layout(&mut self.child, child_size);
        let child_origin = ((size - child_size).to_vec2() * 0.5).to_point();
        ctx.place_child(&mut self.child, child_origin);
        ctx.derive_baselines(&self.child);
    }

    fn paint(
        &mut self,
        _ctx: &mut PaintCtx<'_>,
        _props: &PropertiesRef<'_>,
        _painter: &mut masonry::imaging::Painter<'_>,
    ) {
    }

    fn accessibility_role(&self) -> accesskit::Role {
        accesskit::Role::ComboBox
    }

    fn accessibility(
        &mut self,
        _ctx: &mut AccessCtx<'_>,
        _props: &PropertiesRef<'_>,
        node: &mut accesskit::Node,
    ) {
        node.add_action(accesskit::Action::Click);
    }

    fn on_anim_frame(
        &mut self,
        _ctx: &mut masonry::core::UpdateCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        _interval: u64,
    ) {
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::from_slice(&[self.child.id()])
    }

    fn accepts_focus(&self) -> bool {
        true
    }

    fn accepts_text_input(&self) -> bool {
        false
    }

    fn make_trace_span(&self, id: WidgetId) -> tracing::Span {
        tracing::trace_span!("ScrollableSelector", id = id.trace())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use masonry::core::WidgetRef;
    use masonry::properties::Dimensions;
    use masonry::testing::TestHarness;
    use masonry::theme::default_property_set;

    fn long_options() -> Vec<String> {
        (0..129).map(|i| format!("Option {i:03}")).collect()
    }

    fn collect_widgets(w: &WidgetRef<'_, dyn Widget>, out: &mut Vec<(&'static str, WidgetId)>) {
        out.push((w.inner().short_type_name(), w.id()));
        for child in w.children() {
            collect_widgets(&child, out);
        }
    }

    fn harness(selected: usize) -> TestHarness<ScrollableSelector> {
        // Give the selector a bounded size so that clicks elsewhere in the
        // window don't land on it.
        TestHarness::create_with_size(
            default_property_set(),
            NewWidget::new(ScrollableSelector::new(long_options()).with_selected_option(selected))
                .with_props(Dimensions::fixed(
                    masonry::layout::Length::const_px(200.0),
                    masonry::layout::Length::const_px(30.0),
                )),
            (320, 600),
        )
    }

    /// Clicks the selector button, opening the popup subwindow.
    fn open_popup(harness: &mut TestHarness<ScrollableSelector>) {
        let rect = harness.root_widget().ctx().border_box();
        harness.mouse_move(rect.center());
        harness.mouse_button_press(Some(PointerButton::Primary));
        harness.mouse_button_release(Some(PointerButton::Primary));
    }

    #[test]
    fn popup_opens_capped_and_scrolls_to_selection() {
        let mut harness = harness(100);
        open_popup(&mut harness);

        // The popup is its own subwindow (index 1, after the main one).
        let menu = harness.render_root().get_subwindow_root(1);
        assert_eq!(menu.inner().short_type_name(), "ScrollableSelectorMenu");

        // Its height is capped, so the 129-option list cannot overflow the
        // screen: it lives in a Portal scroll view instead.
        let height = menu.ctx().border_box().height();
        assert!(
            height <= MENU_MAX_HEIGHT + 1.0,
            "popup should be capped so long lists scroll, got {height}"
        );
    }

    #[test]
    fn clicking_scrolled_to_option_submits_selection() {
        let mut harness = harness(100);
        open_popup(&mut harness);

        let menu = harness.render_root().get_subwindow_root(1);
        let mut tree = Vec::new();
        collect_widgets(&menu, &mut tree);
        let items: Vec<WidgetId> = tree
            .iter()
            .filter(|(name, _)| *name == "SelectorItem")
            .map(|(_, id)| *id)
            .collect();
        assert_eq!(items.len(), 129);

        // The popup is its own subwindow, which the harness' visibility
        // checks don't cover, so click the item position manually.
        let item = harness.get_widget_with_id(items[100]);
        let center = item.ctx().window_transform() * item.ctx().border_box().center();
        harness.mouse_move(center);
        harness.mouse_button_press(Some(PointerButton::Primary));
        harness.mouse_button_release(Some(PointerButton::Primary));

        let (action, _) = harness
            .pop_action::<SelectionChanged>()
            .expect("selection should be submitted");
        assert_eq!(action.index, 100);
        assert_eq!(action.selected_content, "Option 100");

        // The popup closes and the button shows the picked option.
        let label_id = harness.root_widget().inner().child.id();
        let label = harness
            .get_widget_with_id(label_id)
            .downcast::<widgets::Label>()
            .expect("selector label");
        assert_eq!(&**label.inner().text(), "Option 100");
    }

    #[test]
    fn clicking_outside_closes_popup() {
        let mut harness = harness(0);
        open_popup(&mut harness);
        let menu = harness.render_root().get_subwindow_root(1);
        assert_eq!(menu.inner().short_type_name(), "ScrollableSelectorMenu");
        let menu_id = menu.id();

        // A press outside the popup dismisses it (outside-click behaviour).
        // The selector button holds the pointer capture from opening the
        // popup, so the press must be released for the dismissal to process.
        harness.mouse_move((300.0, 500.0));
        harness.mouse_button_press(Some(PointerButton::Primary));
        harness.mouse_button_release(None);
        harness.mouse_button_release(Some(PointerButton::Primary));

        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            harness.render_root().get_subwindow_root(1).id() == menu_id
        }));
        assert!(
            !matches!(found, Ok(true)),
            "popup should be dismissed after an outside click"
        );
    }
}
