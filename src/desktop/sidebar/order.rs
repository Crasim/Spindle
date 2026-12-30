//! Tab order, pin membership and the Misc directory are local to this device.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum List {
    Bar,
    Rail,
    Menu,
    TabsEditor,
    MiscEditor,
}

impl Tab {
    pub(super) fn misc(keys: &[String]) -> Vec<Self> {
        let mut items = Vec::with_capacity(SHORTCUTS.len());
        for item in keys
            .iter()
            .filter_map(|key| SHORTCUTS.into_iter().find(|t| t.info().0 == key))
            .chain(SHORTCUTS)
        {
            if !items.contains(&item) {
                items.push(item);
            }
        }
        items
    }
}

fn move_to(items: &[Tab], item: Tab, target: Tab) -> Option<Vec<Tab>> {
    if item == target {
        return None;
    }
    let from = items.iter().position(|&t| t == item)?;
    let to = items.iter().position(|&t| t == target)?;
    let mut moved = items.to_vec();
    moved.remove(from);
    moved.insert(to, item);
    Some(moved)
}

// A drop moves to the target's slot. Don't save intermediate positions or accept
// drops from another view (the tab bar and both editors can be visible together).
#[derive(Clone, Copy)]
struct Drag(List, Tab);

// egui may receive down, move and up in one repaint, or only move and up
// together. Neither guarantees a drag_started frame. Resolve desktop gestures
// from the two button positions after laying out all visible targets.
pub(super) fn sidebar_drop(
    ui: &egui::Ui,
    list: List,
    rows: &[(Tab, egui::Rect)],
    items: &[Tab],
) -> Option<Vec<Tab>> {
    let id = ui.make_persistent_id(("sidebar-press", list));
    let (cancel, press, release) = ui.input(|i| {
        let mut press = None;
        let mut release = None;
        // Windows can deliver the full gesture before reporting activation.
        // Cancel on a focus loss during the gesture, not a stale focus flag.
        let mut cancel = i.key_pressed(egui::Key::Escape);
        for event in &i.events {
            match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    ..
                } => {
                    if *pressed {
                        press = Some(*pos);
                        release = None;
                    } else {
                        release = Some(*pos);
                    }
                }
                egui::Event::PointerGone | egui::Event::WindowFocused(false) => cancel = true,
                _ => {}
            }
        }
        (cancel, press, release)
    });
    if cancel || press.is_some() {
        ui.data_mut(|d| d.remove::<Tab>(id));
    }
    if cancel || (press.is_none() && release.is_none()) {
        return None;
    }
    let hit = |pos| {
        rows.iter()
            .find(|(_, rect)| rect.contains(pos))
            .map(|&(tab, _)| tab)
    };
    if let Some(pos) = press
        && let Some(source) = hit(pos)
        && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
    {
        ui.data_mut(|d| d.insert_temp(id, source));
    }
    let pos = release?;
    let source = ui.data_mut(|d| d.remove_temp::<Tab>(id))?;
    if ui.input(|i| i.pointer.primary_clicked()) {
        return None;
    }
    let target = hit(pos)?;
    // Compact labels still need tooltips. A lingering hint should not swallow
    // a release over the next item. Menus and dialogs still block drops.
    let layer = ui.ctx().layer_id_at(pos)?;
    if layer != ui.layer_id()
        && (layer.order != egui::Order::Tooltip
            || !ui.memory(|m| m.is_above_modal_layer(ui.layer_id())))
    {
        return None;
    }
    move_to(items, source, target)
}

pub(super) fn drag(
    ui: &egui::Ui,
    handle: &egui::Response,
    row: &egui::Response,
    list: List,
    items: &[Tab],
    tab: Tab,
) -> Option<Vec<Tab>> {
    handle.dnd_set_drag_payload(Drag(list, tab));
    let payload = egui::DragAndDrop::payload::<Drag>(ui.ctx())?;
    if payload.0 != list {
        return None;
    }
    let source = payload.1;
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    if source == tab {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            // Let a held drag reach items outside a short viewport.
            let clip = ui.clip_rect();
            if list != List::Bar && clip.contains(pos) {
                let edge = 30.;
                let direction = (edge - (pos.y - clip.top())).max(0.)
                    - (edge - (clip.bottom() - pos.y)).max(0.);
                if direction != 0. && ui.input(|i| i.pointer.primary_down()) {
                    let dt = ui.input(|i| i.stable_dt.min(0.05));
                    ui.scroll_with_delta_animation(
                        egui::vec2(0., direction * 16. * dt),
                        egui::style::ScrollAnimation::none(),
                    );
                    ui.ctx().request_repaint();
                }
            }
            egui::Area::new(egui::Id::new("moving-sidebar-item"))
                .order(egui::Order::Tooltip)
                .interactable(false)
                .fixed_pos(pos + egui::vec2(9., 12.))
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(Text::new(tab.info().2).strong().color(accent()));
                    });
                });
        }
        return None;
    }
    if !ui.rect_contains_pointer(row.rect) {
        return None;
    }
    let after = items.iter().position(|&t| t == source)? < items.iter().position(|&t| t == tab)?;
    let stroke = egui::Stroke::new(3_f32, accent());
    let rect = row.rect.shrink(1.5);
    if list == List::Bar {
        ui.painter().vline(
            if after { rect.right() } else { rect.left() },
            rect.y_range(),
            stroke,
        );
    } else {
        ui.painter().hline(
            rect.x_range(),
            if after { rect.bottom() } else { rect.top() },
            stroke,
        );
    }
    // Desktop bar, rail and Misc share this preview, but commit in sidebar_drop.
    if ui.input(|i| i.pointer.any_released() && !i.key_pressed(egui::Key::Escape))
        && (matches!(list, List::TabsEditor | List::MiscEditor) || mobile_navigation(ui.ctx()))
    {
        egui::DragAndDrop::take_payload::<Drag>(ui.ctx());
        return move_to(items, source, tab);
    }
    None
}

fn step(ui: &mut egui::Ui, tab: Tab, up: bool, enabled: bool, side: f32) -> bool {
    let label = format!("Move {} {}", tab.info().2, if up { "up" } else { "down" });
    ui.add_enabled_ui(enabled, |ui| {
        button(
            ui,
            if up { Icon::ChevronUp } else { Icon::Chevron },
            &label,
            false,
            egui::Vec2::splat(side),
            0,
        )
    })
    .inner
}

impl Desktop {
    fn save_sidebar_layout(&mut self) {
        let json =
            serde_json::to_string(&self.view.state.preferences).expect("Serializable preferences");
        self.send(format!("/preferences {json}"));
    }

    pub(super) fn save_order(&mut self, list: List, items: &[Tab]) {
        let keys = items.iter().map(|t| t.info().0.to_owned()).collect();
        let prefs = &mut self.view.state.preferences;
        match list {
            List::Bar | List::Rail | List::TabsEditor => prefs.sidebar_tabs = Some(keys),
            List::Menu | List::MiscEditor => prefs.sidebar_misc_order = keys,
        }
        self.save_sidebar_layout();
    }

    pub(in crate::desktop) fn sidebar_settings(&mut self, ui: &mut egui::Ui) {
        let prefs = &self.view.state.preferences;
        let tabs = Tab::bar(prefs.sidebar_tabs.as_deref());
        let misc = Tab::misc(&prefs.sidebar_misc_order);
        ui.weak("Drag a handle or use the arrows to change the order on this device. Pin a view in Misc to add it to the tab bar.");
        ui.add_space(10.);
        ui.horizontal_wrapped(|ui| {
            ui.heading("Tab bar");
            if ui
                .small_button("Reset layout")
                .on_hover_text("Restore the default tabs and Misc order on this device")
                .clicked()
            {
                self.view.state.preferences.sidebar_tabs = None;
                self.view.state.preferences.sidebar_misc_order.clear();
                self.save_sidebar_layout();
            }
        });
        self.order_editor(ui, List::TabsEditor, &tabs, &tabs);
        ui.add_space(12.);
        ui.heading("Misc");
        ui.weak("These shortcuts have their own order.");
        self.order_editor(ui, List::MiscEditor, &misc, &tabs);
    }

    fn order_editor(&mut self, ui: &mut egui::Ui, list: List, items: &[Tab], pinned: &[Tab]) {
        let side = if mobile_navigation(ui.ctx()) {
            38.
        } else {
            32.
        };
        egui::Frame::new()
            .fill(panel())
            .corner_radius(10)
            .inner_margin(5)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.;
                for (index, &tab) in items.iter().enumerate() {
                    let (_, icon, label, _) = tab.info();
                    let row = ui.push_id((list, tab), |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 1.;
                            let (rect, handle) =
                                ui.allocate_exact_size(egui::vec2(24., side), egui::Sense::drag());
                            let color = if handle.hovered() || handle.dragged() {
                                accent()
                            } else {
                                muted()
                            };
                            for dx in [-2.5, 2.5] {
                                for dy in [-5., 0., 5.] {
                                    ui.painter().circle_filled(
                                        rect.center() + egui::vec2(dx, dy),
                                        1.4,
                                        color,
                                    );
                                }
                            }
                            let handle = handle.on_hover_text(format!("Drag {label} to reorder"));
                            if ui.available_width() > 315. {
                                crate::widgets::symbol(ui, icon, muted());
                                ui.add_space(5.);
                            }
                            let width = (ui.available_width() - 3. * side - 3.).max(1.);
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, side),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_width(width);
                                    ui.add(egui::Label::new(label).truncate())
                                        .on_hover_text(label);
                                },
                            );
                            if tab == Tab::Misc {
                                ui.allocate_space(egui::Vec2::splat(side));
                            } else {
                                let active = pinned.contains(&tab);
                                let hint = if active {
                                    format!("Unpin {label} from tab bar")
                                } else {
                                    format!("Pin {label} to tab bar")
                                };
                                if small_control_sized(
                                    ui,
                                    Icon::Pin,
                                    &hint,
                                    active,
                                    egui::Vec2::splat(side),
                                )
                                .clicked()
                                {
                                    self.toggle_shortcut(tab, pinned);
                                }
                            }
                            for up in [true, false] {
                                let next = if up {
                                    index.checked_sub(1)
                                } else {
                                    Some(index + 1)
                                }
                                .and_then(|i| items.get(i));
                                if step(ui, tab, up, next.is_some(), side)
                                    && let Some(&target) = next
                                    && let Some(moved) = move_to(items, tab, target)
                                {
                                    self.save_order(list, &moved);
                                }
                            }
                            handle
                        })
                        .inner
                    });
                    if let Some(moved) = drag(ui, &row.inner, &row.response, list, items, tab) {
                        self.save_order(list, &moved);
                    }
                }
            });
    }
}
