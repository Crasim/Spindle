use super::{Desktop, accent, line, narrow, panel, side_tabs, symbol};
use eframe::egui::{self, Rangef, Rect, pos2, vec2};

const CHAT_MAX: f32 = 880.;
const CHAT_MIN_WITH_PLAN: f32 = 720.;
const PLAN_WIDTH: f32 = 300.;
const GAP: f32 = 24.;

pub(super) fn margin(ctx: &egui::Context) -> i8 {
    if narrow(ctx) { 10 } else { 24 }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub column: Rangef,
    pub plan: Option<Rect>,
}

impl Layout {
    pub fn room_for_plan(ctx: &egui::Context) -> bool {
        let bounds = ctx.available_rect();
        bounds.width() >= CHAT_MIN_WITH_PLAN + PLAN_WIDTH + GAP + 2. * f32::from(margin(ctx))
            && bounds.height() >= 350.
    }

    pub fn new(ctx: &egui::Context, show_plan: bool) -> Self {
        let bounds = ctx.available_rect();
        let inset = f32::from(margin(ctx));
        let show_plan = show_plan && Self::room_for_plan(ctx);
        Self::within(bounds, inset, show_plan)
    }

    // Project readers already sit inside the central panel's margins.
    pub fn reader(bounds: Rect, summary: bool) -> Self {
        let fits = bounds.width() >= CHAT_MIN_WITH_PLAN + PLAN_WIDTH + GAP && bounds.height() >= 350.;
        Self::within(bounds, 0., summary && fits)
    }

    fn within(bounds: Rect, inset: f32, show_plan: bool) -> Self {
        let side = if show_plan { PLAN_WIDTH + GAP } else { 0. };
        let width = (bounds.width() - 2. * inset - side).clamp(0., CHAT_MAX);
        let left = bounds.center().x - (width + side) * 0.5;
        let column = Rangef::new(left, left + width);
        let plan = show_plan.then(|| {
            Rect::from_min_size(
                pos2(bounds.right() - inset - PLAN_WIDTH, bounds.top() + inset),
                vec2(
                    PLAN_WIDTH,
                    bounds.height() - 2. * inset,
                ),
            )
        });
        Self { column, plan }
    }
}

pub(super) fn column<R>(
    ui: &mut egui::Ui,
    lane: Rangef,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let available = ui.available_rect_before_wrap();
    let rect = Rect::from_min_max(
        pos2(lane.min, available.top()),
        pos2(lane.max, available.bottom()),
    );
    ui.scope_builder(
        egui::UiBuilder::new().id_salt("chat-column").max_rect(rect),
        |ui| {
            ui.set_width(lane.span());
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            contents(ui)
        },
    )
    .inner
}

fn dismissed(chat: u64) -> egui::Id {
    egui::Id::new(("dismissed-plan-card", chat))
}

pub(super) fn plan_dismissed(ctx: &egui::Context, chat: u64) -> bool {
    ctx.data(|data| data.get_temp::<bool>(dismissed(chat)))
        .unwrap_or(false)
}

pub(super) fn dismiss_plan(ctx: &egui::Context, chat: u64) {
    ctx.data_mut(|data| data.insert_temp(dismissed(chat), true));
}

impl Desktop {
    pub(super) fn floating_plan(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
    ) -> Option<side_tabs::Pick> {
        let chat = self.view.state.chat_id;
        let mut close = false;
        let pick = egui::Area::new(egui::Id::new(("floating-plan", chat)))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(rect.right_top())
            .default_width(rect.width())
            .movable(false)
            .show(ctx, |ui| {
                let card = egui::Frame::new()
                    .fill(panel())
                    .stroke(egui::Stroke::new(1_f32, line()))
                    .corner_radius(12)
                    .inner_margin(12);
                let margin = card.total_margin().sum();
                card.show(ui, |ui| {
                    ui.set_width(rect.width() - margin.x);
                    ui.set_max_height(rect.height() - margin.y);
                    ui.horizontal(|ui| {
                        symbol(ui, crate::widgets::Icon::Plan, accent());
                        ui.strong("Summary");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close = crate::widgets::close_button(ui, "Close summary").clicked();
                        });
                    });
                    ui.separator();
                    if close {
                        return None;
                    }
                    egui::ScrollArea::vertical().id_salt(("session-summary", chat)).auto_shrink([false,true]).show(ui, |ui| self.plan.show(
                        ui,
                        &self.view,
                        &mut self.android_ime,
                    )).inner
                })
                .inner
            })
            .inner;
        if close {
            dismiss_plan(ctx, chat);
        }
        pick
    }
}
