use crate::command::Command;
pub use crate::notifications::Severity;
use crate::theme::Theme;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Id, Rect, Response, Sense, Stroke, Ui, Vec2};

pub use egui_phosphor::regular as icons;
pub use eframe::egui::accesskit::Role;

pub const ANIM: f32 = 0.14;
pub const FIELD: egui::Margin = egui::Margin::symmetric(8, 5);
pub const SMALL: f32 = 11.0;
pub const NOTE: f32 = 12.0;
pub const BODY: f32 = 13.0;
pub const LARGE: f32 = 15.0;
pub const HEADING: f32 = 18.0;

pub fn open_url(url: &str) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    #[cfg(windows)]
    let launched = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let launched = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let launched = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(error) = launched {
        notify(format!("Could not open {url}: {error}"));
    }
}

pub fn notify(text: impl Into<String>) {
    notify_warning(text);
}

pub fn recall(ui: &Ui, id: Id, history: &[String], at: &mut Option<usize>, text: &mut String) {
    if history.is_empty() || !ui.memory(|m| m.has_focus(id)) {
        return;
    }
    let (up, down) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)));
    let last = history.len() - 1;
    if up {
        let newest = if history[last] == *text { last.saturating_sub(1) } else { last };
        *at = Some(at.map_or(newest, |at| at.saturating_sub(1)));
    }
    if down {
        *at = at.and_then(|at| (at < last).then_some(at + 1));
    }
    if up || down {
        *text = at.map(|at| history[at].clone()).unwrap_or_default();
    }
}

#[allow(dead_code)]
pub fn notify_info(text: impl Into<String>) {
    notify_with(Severity::Info, text, vec![]);
}

pub fn notify_warning(text: impl Into<String>) {
    notify_with(Severity::Warning, text, vec![]);
}

#[allow(dead_code)]
pub fn notify_error(text: impl Into<String>) {
    notify_with(Severity::Error, text, vec![]);
}

pub fn notify_with(severity: Severity, text: impl Into<String>, actions: Vec<(String, Command)>) {
    crate::notifications::push(severity, text.into(), actions);
}

pub fn progress(title: impl Into<String>) -> crate::notifications::Progress {
    crate::notifications::progress(title.into())
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

pub fn anim(ui: &Ui, id: Id, on: bool) -> f32 {
    animate(ui, id, on, ANIM)
}

fn animate(ui: &Ui, id: Id, on: bool, time: f32) -> f32 {
    if crate::a11y::reduced() {
        return f32::from(u8::from(on));
    }
    ui.ctx().animate_bool_with_time(id, on, time)
}

pub enum Enter {
    Primary,
    Multiline,
    Widget,
}

fn modal_key(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { key: egui::Key::Enter | egui::Key::Escape, .. })
}

#[derive(Default)]
struct ModalInput;

impl egui::Plugin for ModalInput {
    fn debug_name(&self) -> &'static str { "Halo modal keyboard" }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let Some(layer) = ui.memory(|m| m.top_modal_layer()) else { return };
        let keys = ui.input_mut(|i| {
            let keys: Vec<_> = i.events.iter().enumerate().filter(|(_, e)| modal_key(e)).map(|(at, e)| (at, e.clone())).collect();
            i.events.retain(|e| !modal_key(e));
            keys
        });
        let id = layer.id.with(ui.ctx().viewport_id());
        ui.data_mut(|d| d.insert_temp(id, keys));
    }
}

pub fn modal<R>(ctx: &egui::Context, id: impl egui::AsId, mode: Enter, show: impl FnOnce(&mut Ui, DialogKeys) -> R) -> egui::ModalResponse<R> {
    ctx.plugin_or_default::<ModalInput>();
    let modal = egui::Modal::new(Id::new(id)).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(18.0));
    let layer = modal.area.layer();
    let top = ctx.memory(|m| m.top_modal_layer() == Some(layer));
    let popup = egui::Popup::is_any_open(ctx);
    let mut enter = false;
    let mut escape = false;
    if top {
        let id = layer.id.with(ctx.viewport_id());
        let keys = ctx.data_mut(|d| d.remove_temp::<Vec<(usize, egui::Event)>>(id)).unwrap_or_default();
        ctx.input_mut(|i| {
            for (at, event) in keys {
                let egui::Event::Key { key, pressed, repeat, modifiers, .. } = &event else { continue };
                if *key == egui::Key::Escape && modifiers.is_none() {
                    escape |= *pressed && !*repeat;
                } else if !popup && *key == egui::Key::Enter && !matches!(mode, Enter::Widget)
                    && (!matches!(mode, Enter::Multiline) || modifiers.ctrl || modifiers.command)
                {
                    enter |= *pressed && !*repeat && !modifiers.alt && !modifiers.shift;
                } else {
                    i.events.insert(at.min(i.events.len()), event);
                }
            }
        });
    }
    let response = modal.show(ctx, |ui| {
        if escape {
            ui.close();
        }
        show(ui, DialogKeys { enter: enter && !escape })
    });
    if top {
        ctx.input_mut(|i| i.events.retain(|e| !modal_key(e)));
    }
    response
}

pub struct DialogKeys {
    enter: bool,
}

impl DialogKeys {
    pub fn primary(&self, ui: &mut Ui, label: impl Into<egui::WidgetText>, enabled: bool) -> bool {
        let button = egui::Button::new(label.into()).stroke(ui.visuals().selection.stroke);
        let response = ui.add_enabled(enabled, button);
        response.clicked() || (response.enabled() && self.enter)
    }

    pub fn choice(&self, ui: &mut Ui, label: &str, primary: bool) -> bool {
        if primary { self.primary(ui, label, true) } else { ui.button(label).clicked() }
    }
}

pub fn confirm(ctx: &egui::Context, id: impl egui::AsId, width: f32, title: &str, ok: impl Into<egui::WidgetText>, body: impl FnOnce(&mut Ui)) -> Option<bool> {
    let mut choice = None;
    let modal = modal(ctx, id, Enter::Primary, |ui, keys| {
        outline(ui);
        ui.set_width(width);
        ui.heading(title);
        body(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if keys.primary(ui, ok, true) {
                choice = Some(true);
            }
            if ui.button("Cancel").clicked() {
                choice = Some(false);
            }
        });
    });
    choice.or(modal.should_close().then_some(false))
}

pub fn outline(ui: &mut Ui) {
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.visuals_mut().widgets.inactive.bg_stroke = border;
}

pub fn menu_pad(ui: &mut Ui) {
    ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
}

type MenuKeyMap = (bool, std::collections::BTreeMap<String, String>);

#[derive(Clone, Default)]
struct MenuKeys {
    pass: u64,
    labels: Vec<String>,
    prev: Vec<String>,
    used: Vec<char>,
}

#[derive(Default)]
struct MenuKeyInput;

fn key_char(key: egui::Key) -> Option<char> {
    let mut name = key.name().chars();
    name.next().filter(|c| c.is_ascii_alphanumeric() && name.next().is_none()).map(|c| c.to_ascii_lowercase())
}

impl egui::Plugin for MenuKeyInput {
    fn debug_name(&self) -> &'static str { "Halo menu keys" }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let id = Id::new("menu_keys_active").with(ui.ctx().viewport_id());
        let pass = ui.ctx().cumulative_pass_nr();
        let Some((at, menu, keys)) = ui.data_mut(|d| {
            d.remove::<(Id, char)>(id.with("pending"));
            let active = d.get_temp::<(u64, Id, Vec<char>)>(id);
            d.remove::<(u64, Id, Vec<char>)>(id);
            active
        }) else { return };
        if at + 1 != pass {
            return;
        }
        let hit = ui.input_mut(|i| {
            let at = i.events.iter().position(|e| matches!(e, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none() && key_char(*key).is_some_and(|c| keys.contains(&c))))?;
            let egui::Event::Key { key, .. } = i.events.remove(at) else { return None };
            let c = key_char(key)?;
            if let Some(text) = i.events.iter().position(|e| matches!(e, egui::Event::Text(t) if t.len() == 1 && t.eq_ignore_ascii_case(c.encode_utf8(&mut [0; 4])))) {
                i.events.remove(text);
            }
            Some(c)
        });
        if let Some(c) = hit {
            ui.data_mut(|d| d.insert_temp(id.with("pending"), (menu, c)));
        }
    }
}

pub fn configure_menu_keys(ctx: &egui::Context, on: bool, map: &std::collections::BTreeMap<String, String>) {
    ctx.data_mut(|d| d.insert_temp::<MenuKeyMap>(Id::new("menu_keys_settings"), (on, map.clone())));
}

fn menu_key(ui: &Ui, label: &str) -> Option<(Id, char)> {
    let (on, map) = ui.data(|d| d.get_temp::<MenuKeyMap>(Id::new("menu_keys_settings"))).unwrap_or((true, Default::default()));
    if !on || !egui::containers::menu::is_in_menu(ui) {
        return None;
    }
    let root = egui::containers::menu::find_menu_root(ui).id;
    let over = |l: &str| map.get(l).map(|v| v.trim().chars().next().map(|c| c.to_ascii_lowercase()).filter(char::is_ascii_alphanumeric));
    let pass = ui.ctx().cumulative_pass_nr();
    let state = root.with("menu_keys");
    let mut keys: MenuKeys = ui.data_mut(|d| d.get_temp(state)).unwrap_or_default();
    if keys.pass != pass {
        keys.prev = if keys.pass + 1 == pass { std::mem::take(&mut keys.labels) } else { vec![] };
        (keys.pass, keys.labels, keys.used) = (pass, vec![], vec![]);
    }
    let key = match over(label) {
        Some(key) => key,
        None => {
            let reserved: Vec<char> = keys.prev.iter().filter(|l| *l != label).filter_map(|l| over(l).flatten()).collect();
            label.chars().map(|c| c.to_ascii_lowercase()).find(|c| c.is_ascii_alphanumeric() && !keys.used.contains(c) && !reserved.contains(c))
        }
    }
    .filter(|key| !keys.used.contains(key));
    keys.labels.push(label.to_owned());
    keys.used.extend(key);
    ui.data_mut(|d| d.insert_temp(state, keys));
    key.map(|key| (root, key))
}

pub fn menu_item(ui: &mut Ui, label: &str) -> Response {
    menu_item_with(ui, label, label, true, "")
}

pub fn menu_item_with<'a>(ui: &mut Ui, label: &str, text: impl egui::IntoAtoms<'a>, enabled: bool, shortcut: &str) -> Response {
    use egui::AtomExt;
    let key = menu_key(ui, label);
    let mut button = egui::Button::new(text);
    if !shortcut.is_empty() || key.is_some() {
        let mut right = egui::Atoms::default();
        if !shortcut.is_empty() {
            right.push_right(shortcut.to_owned());
        }
        if let Some((_, key)) = key {
            let height = ui.text_style_height(&egui::TextStyle::Button);
            right.push_right(key.to_ascii_uppercase().to_string().atom_size(egui::vec2(height, height)));
        }
        button = button.shortcut_text(right);
    }
    let mut response = ui.add_enabled(enabled, button);
    let Some((root, key)) = key else { return response };
    let ctx = ui.ctx().clone();
    let id = Id::new("menu_keys_active").with(ctx.viewport_id());
    let pass = ctx.cumulative_pass_nr();
    let innermost = egui::containers::menu::MenuState::from_id(&ctx, root, |s| s.open_item.is_none());
    let typing = ctx.memory(|m| m.focused()).is_some_and(|f| egui::TextEdit::load_state(&ctx, f).is_some() && ctx.read_response(f).is_some_and(|r| r.layer_id == ui.layer_id()));
    if !innermost || typing {
        return response;
    }
    ctx.data_mut(|d| {
        let active = d.get_temp_mut_or_insert_with(id, || (pass, root, Vec::<char>::new()));
        if (active.0, active.1) != (pass, root) {
            *active = (pass, root, vec![]);
        }
        active.2.push(key);
    });
    ctx.plugin_or_default::<MenuKeyInput>();
    if ctx.data(|d| d.get_temp::<(Id, char)>(id.with("pending"))) == Some((root, key)) {
        ctx.data_mut(|d| d.remove::<(Id, char)>(id.with("pending")));
        if response.enabled() {
            response.flags |= egui::response::Flags::FAKE_PRIMARY_CLICKED;
            ui.close();
        }
    }
    response
}

fn logo_coverage(x: f32, y: f32) -> (bool, bool) {
    const APOTHEM: f32 = 0.667;
    const ROUND: f32 = 0.13;
    const PETAL: f32 = 0.47;
    const COS: f32 = 0.866_025_4;
    let side = APOTHEM / COS;
    let top = (x - x.min(side / 2.0)).hypot(y - APOTHEM);
    let along = ((side - x) * 0.5 + y * COS).clamp(0.0, side);
    let slant = (x - side + 0.5 * along).hypot(y - COS * along);
    let inside = y <= APOTHEM && COS * x + 0.5 * y <= APOTHEM;
    (inside || top.min(slant) <= ROUND, (x - PETAL).hypot(y) <= PETAL && x.hypot(y - PETAL) <= PETAL)
}

pub fn logo_image(size: usize, dark: bool) -> egui::ColorImage {
    const N: usize = 4;
    let star = if dark { 0 } else { 255 };
    let unit = |v: usize, sample: usize| (((v * N + sample) as f32 + 0.5) / (size * N) as f32 * 2.0 - 1.0).abs();
    let pixel = |index: usize| {
        let (mut hexagon, mut petals) = (0u32, 0u32);
        for sample in 0..N * N {
            let inside = logo_coverage(unit(index % size, sample % N), unit(index / size, sample / N));
            hexagon += inside.0 as u32;
            petals += (inside.0 && inside.1) as u32;
        }
        let total = (N * N) as u32;
        let channel = |fill: u32| ((fill * (hexagon - petals) + star * petals) / total) as u8;
        Color32::from_rgba_premultiplied(channel(191), channel(224), channel(240), (255 * hexagon / total) as u8)
    };
    egui::ColorImage::new([size, size], (0..size * size).map(pixel).collect())
}

#[derive(Default)]
pub struct AtlasLimit;

impl egui::Plugin for AtlasLimit {
    fn debug_name(&self) -> &'static str { "Halo font atlas limit" }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        input.max_texture_side = input.max_texture_side.map(|side| side.min(4096));
    }
}

pub fn texture(ctx: &egui::Context, name: impl Into<String>, image: egui::ColorImage) -> egui::TextureHandle {
    let manager = ctx.tex_manager();
    let id = manager.write().alloc(name.into(), image.into(), egui::TextureOptions::LINEAR);
    egui::TextureHandle::new(manager, id)
}

pub fn logo(ui: &mut Ui, size: f32, dark: bool) -> Response {
    let pixels = (size * ui.ctx().pixels_per_point()).round() as usize;
    let id = Id::new(("logo", pixels, dark));
    let texture = ui.data_mut(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let texture = ui.ctx().load_texture("logo", logo_image(pixels, dark), egui::TextureOptions::LINEAR);
        ui.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    ui.add(egui::Image::new((texture.id(), Vec2::splat(size))))
}

pub fn row_bg(ui: &Ui, theme: &Theme, rect: Rect, id: Id, hovered: bool, selected: bool) {
    let h = anim(ui, id.with("hover"), hovered);
    let s = anim(ui, id.with("selected"), selected);
    let color = mix(mix(Color32::TRANSPARENT, theme.hover, h), theme.selection, s);
    if color.a() > 0 {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, color);
    }
    state_border(ui.painter(), theme, rect, hovered, selected);
    focus_ring(ui, theme, rect, id);
}

pub fn row(ui: &mut Ui, theme: &Theme, height: f32, sense: Sense, selected: bool) -> (Rect, Response) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), sense);
    row_bg(ui, theme, rect, resp.id, resp.hovered(), selected);
    (rect, resp)
}

pub fn bar_bg(painter: &egui::Painter, theme: &Theme, bar: Rect) {
    painter.rect_filled(bar, CornerRadius::ZERO, theme.panel);
    painter.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, theme.border));
}

pub fn rule(ui: &mut Ui, theme: &Theme) {
    let width = if ui.is_sizing_pass() { 0.0 } else { ui.available_width() };
    let (line, _) = ui.allocate_exact_size(egui::vec2(width, 1.0), Sense::hover());
    ui.painter().rect_filled(line, CornerRadius::ZERO, theme.border);
}

pub fn match_count(theme: &Theme, empty: bool, failed: bool, count: usize, current: Option<usize>) -> (String, Color32) {
    match (empty, count, current) {
        (true, ..) => (String::new(), theme.text_dim),
        _ if failed => ("Bad pattern".to_owned(), theme.error),
        (_, 0, _) => ("No results".to_owned(), theme.error),
        (_, n, Some(i)) => (format!("{} of {n}", i + 1), theme.text_dim),
        (_, n, None) => (format!("{n} found"), theme.text_dim),
    }
}

pub fn focus_ring(ui: &Ui, theme: &Theme, rect: Rect, id: Id) {
    crate::a11y::mark(ui, id);
    if ui.memory(|m| m.has_focus(id)) {
        ui.painter().rect_stroke(rect.shrink(0.5), CornerRadius::same(2), egui::Stroke::new(1.0, theme.accent), egui::StrokeKind::Inside);
    }
}

pub fn access(ui: &Ui, id: Id, role: Role, name: &str, state: impl FnOnce(&mut egui::accesskit::Node)) {
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(role);
        node.set_label(name);
        state(node);
    });
}

pub fn item(ui: &Ui, resp: &Response, role: Role, name: &str, selected: bool) {
    access(ui, resp.id, role, name, |n| n.set_selected(selected));
}

pub fn plain(text: &str) -> String {
    text.chars().filter(|c| !('\u{e000}'..='\u{f8ff}').contains(c)).collect::<String>().trim().to_owned()
}

pub fn list_item(ui: &Ui, resp: &Response, name: &str, selected: bool, (index, count): (usize, usize)) {
    access(ui, resp.id, Role::ListItem, name, |n| {
        n.set_selected(selected);
        n.set_position_in_set(index + 1);
        n.set_size_of_set(count);
    });
}

pub fn tree_item(ui: &Ui, resp: &Response, name: &str, selected: bool, depth: usize, expanded: Option<bool>) {
    access(ui, resp.id, Role::TreeItem, name, |n| {
        n.set_selected(selected);
        n.set_level(depth + 1);
        if let Some(open) = expanded {
            n.set_expanded(open);
        }
    });
}

pub fn state_border(painter: &egui::Painter, theme: &Theme, rect: Rect, hovered: bool, selected: bool) {
    if hovered || selected {
        contrast_border(painter, theme, rect, if selected { theme.accent } else { theme.border });
    }
}

pub fn contrast_border(painter: &egui::Painter, theme: &Theme, rect: Rect, color: Color32) {
    if theme.contrast {
        painter.rect_stroke(rect.shrink(0.5), CornerRadius::ZERO, egui::Stroke::new(1.0, color), egui::StrokeKind::Inside);
    }
}

pub fn icon_button(ui: &mut Ui, theme: &Theme, icon: &str, size: f32, active: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let a = anim(ui, resp.id.with("active"), active);
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            CornerRadius::same(4),
            mix(Color32::TRANSPARENT, theme.hover, h),
        );
        state_border(ui.painter(), theme, rect.shrink(1.0), resp.hovered() || resp.has_focus(), active);
        focus_ring(ui, theme, rect.shrink(1.0), resp.id);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(size * 0.62),
            mix(mix(theme.text_dim, theme.text, h), theme.accent, a),
        );
    }
    access(ui, resp.id, Role::Button, tip, |_| {});
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

pub fn hover_button(ui: &mut Ui, theme: &Theme, r: Rect, slot: usize, icon: &str, tip: &str) -> bool {
    let rect = Rect::from_center_size(egui::pos2(r.right() - 14.0 - slot as f32 * 22.0, r.center().y), egui::vec2(20.0, 20.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    icon_button(&mut child, theme, icon, 20.0, false, tip).clicked()
}

pub fn tabs(ui: &mut Ui, theme: &Theme, id: Id, labels: &[&str], active: &mut usize) -> Option<usize> {
    tab_row(ui, theme, id, labels, active, false, &[]).0
}

pub fn tabs_within(ui: &mut Ui, theme: &Theme, id: Id, labels: &[&str], active: &mut usize, room: f32) -> Option<usize> {
    const MORE: f32 = 26.0;
    let widths: Vec<f32> = labels.iter().map(|l| ui.painter().layout_no_wrap((*l).to_owned(), FontId::proportional(NOTE), Color32::PLACEHOLDER).size().x + 20.0).collect();
    let order = tabs_that_fit(&widths, *active, room, MORE);
    let shown: Vec<&str> = order.iter().map(|i| labels[*i]).collect();
    let mut at = order.iter().position(|i| i == active).unwrap_or(0);
    let before = at;
    let dragged = tabs(ui, theme, id, &shown, &mut at);
    if at != before {
        *active = order[at];
    }
    if order.len() < labels.len() {
        ui.menu_button(egui::RichText::new(icons::DOTS_THREE).size(BODY).color(theme.text_dim), |ui| {
            menu_pad(ui);
            for index in (0..labels.len()).filter(|i| !order.contains(i)) {
                if menu_item(ui, labels[index]).clicked() {
                    *active = index;
                    ui.close();
                }
            }
        });
    }
    dragged.map(|i| order[i])
}

fn tabs_that_fit(widths: &[f32], active: usize, room: f32, more: f32) -> Vec<usize> {
    for count in (1..=widths.len()).rev() {
        let mut order: Vec<usize> = (0..count).collect();
        if active >= count && active < widths.len() {
            order[count - 1] = active;
        }
        let rest = if count < widths.len() { more } else { 0.0 };
        if count == 1 || order.iter().map(|i| widths[*i]).sum::<f32>() + rest <= room {
            return order;
        }
    }
    vec![]
}

pub fn tab_row(ui: &mut Ui, theme: &Theme, id: Id, labels: &[&str], active: &mut usize, closable: bool, badges: &[Option<Color32>]) -> (Option<usize>, Option<usize>) {
    let (mut underline, mut dragged, mut closed) = (None, None, None);
    let extra = if closable { 16.0 } else { 0.0 };
    for (index, label) in labels.iter().enumerate() {
        let galley = ui.painter().layout_no_wrap((*label).to_owned(), FontId::proportional(NOTE), Color32::PLACEHOLDER);
        let (r, resp) = ui.allocate_exact_size(egui::vec2(galley.size().x + 20.0 + extra, 32.0), Sense::click_and_drag());
        let x = Rect::from_center_size(egui::pos2(r.right() - 16.0, r.center().y), egui::vec2(14.0, 14.0));
        let on_x = |pos: Option<egui::Pos2>| closable && pos.is_some_and(|p| x.contains(p));
        if closable && (resp.middle_clicked() || resp.clicked() && on_x(resp.interact_pointer_pos())) {
            closed = Some(index);
        } else if resp.clicked() {
            *active = index;
        }
        if resp.drag_started() {
            dragged = Some(index);
        }
        let a = anim(ui, resp.id.with("active"), *active == index);
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        item(ui, &resp, Role::Tab, label, *active == index);
        focus_ring(ui, theme, r, resp.id);
        ui.painter().galley(r.center() - egui::vec2(extra / 2.0, 0.0) - galley.size() / 2.0, galley, mix(theme.text_dim, theme.text, a.max(h)));
        if closable && (resp.hovered() || *active == index) {
            let color = if on_x(resp.hover_pos()) { theme.text } else { theme.text_dim };
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icons::X, FontId::proportional(SMALL), color);
        } else if let Some(color) = badges.get(index).copied().flatten() {
            ui.painter().circle_filled(x.center(), 4.0, color);
        }
        if *active == index {
            underline = Some(r);
        }
    }
    if let Some(r) = underline {
        let time = if crate::a11y::reduced() { 0.0 } else { ANIM };
        let left = ui.ctx().animate_value_with_time(id.with("left"), r.left() + 10.0, time);
        let right = ui.ctx().animate_value_with_time(id.with("right"), r.right() - 10.0 - extra, time);
        let bar = Rect::from_min_max(egui::pos2(left, r.bottom() - 4.0), egui::pos2(right, r.bottom() - 2.5));
        ui.painter().rect_filled(bar, CornerRadius::ZERO, theme.accent);
    }
    (dragged, closed)
}

pub fn fade_in(ui: &Ui, id: Id) -> f32 {
    if crate::a11y::reduced() {
        return 1.0;
    }
    let now = ui.input(|i| i.time);
    let start = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    let t = ((now - start) as f32 / (ANIM * 1.5)).clamp(0.0, 1.0);
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    t
}

pub fn press_count(ui: &Ui, id: Id, pos: egui::Pos2) -> u8 {
    let key = id.with("press_count");
    let now = ui.input(|i| i.time);
    let (delay, dist) = ui.ctx().options(|o| (o.input_options.max_double_click_delay, o.input_options.max_click_dist));
    let (last, before, at) = ui.data(|d| d.get_temp::<(f64, f64, egui::Pos2)>(key)).unwrap_or((f64::NEG_INFINITY, f64::NEG_INFINITY, pos));
    ui.data_mut(|d| d.insert_temp(key, (now, last, pos)));
    let near = at.distance(pos) < dist;
    if near && now - before < delay * 2.0 { 3 } else if near && now - last < delay { 2 } else { 1 }
}

pub fn drag_scroll(ui: &Ui, clip: Rect, pos: egui::Pos2) {
    let wheel = ui.input(|i| i.smooth_scroll_delta);
    if wheel != Vec2::ZERO {
        ui.scroll_with_delta_animation(wheel, egui::style::ScrollAnimation::none());
        ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        ui.ctx().request_repaint();
    }
    if !clip.contains(pos) {
        ui.scroll_to_rect(Rect::from_center_size(pos, Vec2::splat(2.0)), None);
        ui.ctx().request_repaint();
    }
}

pub fn elide(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

// call after the row's own interact, so the tooltip area sits on top of it without taking its clicks
pub fn elided_tip(ui: &Ui, rect: Rect, galley: &egui::Galley, text: &str) {
    if galley.elided && ui.is_rect_visible(rect) {
        let id = ui.id().with(("elided", text, rect.min.x as i32, rect.min.y as i32));
        ui.interact(rect, id, Sense::hover()).on_hover_text(text);
    }
}

// one line of painted text: what does not fit `width` ends in an ellipsis and shows whole in a tooltip
pub fn fit(ui: &Ui, pos: egui::Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, width: f32) -> Rect {
    if width < 1.0 {
        return Rect::from_min_size(pos, Vec2::ZERO);
    }
    let galley = elide(ui, text, font, color, width);
    let rect = anchor.anchor_size(pos, galley.size());
    elided_tip(ui, rect, &galley, text);
    ui.painter().galley(rect.min, galley, color);
    rect
}

pub fn with_alpha(color: Color32, t: f32) -> Color32 {
    color.gamma_multiply(t.clamp(0.0, 1.0))
}

pub fn section_header(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(egui::RichText::new(text.to_uppercase()).size(SMALL).color(theme.text_dim));
    });
    ui.add_space(4.0);
}

fn back_out(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.701_58 * u * u * u + 1.701_58 * u * u
}

fn cubic_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn skeleton_fraction(row: usize) -> f32 {
    0.35 + 0.05 * ((row * 7 + 3) % 11) as f32
}

pub fn spinner(ui: &Ui, center: egui::Pos2, radius: f32, color: Color32) {
    if !ui.is_rect_visible(Rect::from_center_size(center, Vec2::splat(radius * 2.0 + 2.0))) {
        return;
    }
    let start = if crate::a11y::reduced() {
        0.0
    } else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        (ui.input(|i| i.time) * 5.0 % std::f64::consts::TAU) as f32
    };
    let points = (0..=16).map(|i| center + radius * Vec2::angled(start + i as f32 / 16.0 * 1.5 * std::f32::consts::PI)).collect();
    ui.painter().add(egui::Shape::line(points, egui::Stroke::new(1.5, color)));
}

pub fn shimmer(ui: &Ui, theme: &Theme, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.painter().rect_filled(rect, CornerRadius::same(3), mix(theme.panel, theme.text_dim, 0.18));
    if crate::a11y::reduced() {
        return;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    let phase = (ui.input(|i| i.time) % 1.2 / 1.2) as f32;
    let band = (rect.width() * 0.4).max(24.0);
    let x = rect.left() - band / 2.0 + phase * (rect.width() + band);
    let mut mesh = egui::Mesh::default();
    for (dx, color) in [(-band / 2.0, Color32::TRANSPARENT), (0.0, with_alpha(theme.text, 0.1)), (band / 2.0, Color32::TRANSPARENT)] {
        mesh.colored_vertex(egui::pos2(x + dx, rect.top()), color);
        mesh.colored_vertex(egui::pos2(x + dx, rect.bottom()), color);
    }
    for i in [0, 2] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    ui.painter().with_clip_rect(rect).add(mesh);
}

pub fn shimmer_text(painter: &egui::Painter, theme: &Theme, pos: egui::Pos2, galley: std::sync::Arc<egui::Galley>) {
    let rect = Rect::from_min_size(pos, galley.size());
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    if crate::a11y::reduced() {
        painter.galley(pos, galley, theme.text_dim);
        return;
    }
    let phase = (painter.ctx().input(|i| i.time) % 1.2 / 1.2) as f32;
    sweep_text(painter, theme, pos, galley, with_alpha(theme.text_dim, 0.55), phase);
}

pub fn sweep_text(painter: &egui::Painter, theme: &Theme, pos: egui::Pos2, galley: std::sync::Arc<egui::Galley>, color: Color32, phase: f32) {
    let rect = Rect::from_min_size(pos, galley.size());
    if crate::a11y::reduced() || !painter.clip_rect().intersects(rect) {
        painter.galley(pos, galley, color);
        return;
    }
    painter.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    let band = (rect.width() * 0.4).max(24.0);
    let x = rect.left() - band + phase * (rect.width() + band);
    let lit = Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + band, rect.bottom()));
    painter.galley(pos, galley.clone(), color);
    painter.with_clip_rect(lit.intersect(painter.clip_rect())).galley(pos, galley, theme.text);
}

pub fn skeleton(ui: &mut Ui, theme: &Theme, rows: usize) {
    for row in 0..rows {
        let (_, r) = ui.allocate_space(egui::vec2(ui.available_width(), 22.0));
        let width = (r.width() * skeleton_fraction(row)).min(r.width() - 12.0).max(0.0);
        shimmer(ui, theme, Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 4.0), egui::vec2(width, 8.0)));
    }
}

pub fn list_end(ui: &mut Ui, theme: &Theme, loading: bool) -> bool {
    if loading {
        skeleton(ui, theme, 2);
    }
    !loading && ui.min_rect().bottom() <= ui.clip_rect().bottom() + 200.0
}

pub fn checkbox(ui: &mut Ui, theme: &Theme, value: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    let galley = text.into().into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button);
    let label = if galley.is_empty() { 0.0 } else { 8.0 + galley.size().x };
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(16.0 + label, galley.size().y.max(16.0)), Sense::click());
    if resp.clicked() {
        *value ^= true;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, galley.text()));
    let border = animate(ui, resp.id.with("border"), resp.hovered() || *value, 0.2);
    let fill = animate(ui, resp.id.with("fill"), *value, 0.35);
    let mark = animate(ui, resp.id.with("mark"), *value && fill >= 0.34, if *value { 0.25 } else { 0.15 });
    let press = anim(ui, resp.id.with("press"), resp.is_pointer_button_down_on());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let painter = ui.painter();
    let s = 16.0 * (1.0 - 0.15 * press);
    let first = galley.rows.first().map_or(0.0, |r| r.height());
    let center = egui::pos2(rect.left() + 8.0, rect.top() + first.max(16.0) / 2.0);
    let bx = Rect::from_center_size(center, Vec2::splat(s));
    let scale = if *value { back_out(fill) } else { fill * fill };
    if scale > 0.0 {
        painter.rect_filled(Rect::from_center_size(center, Vec2::splat(s * scale)), s * scale / 4.0, theme.accent);
    }
    let edge = mix(mix(theme.border, theme.text_dim, 0.4), theme.accent, border);
    painter.rect_stroke(bx, s / 4.0, egui::Stroke::new(1.5, edge), egui::StrokeKind::Inside);
    crate::a11y::mark(ui, resp.id);
    if resp.has_focus() {
        painter.rect_stroke(bx.expand(2.0), s / 4.0 + 2.0, egui::Stroke::new(1.0, theme.accent), egui::StrokeKind::Outside);
    }
    if mark > 0.0 {
        let at = |x: f32, y: f32| bx.min + egui::vec2(x, y) * (s / 20.0);
        let points = [at(5.0, 10.5), at(8.2, 13.7), at(15.0, 6.8)];
        let width = 0.1 * s;
        let mut clip = bx.expand(width);
        clip.max.x = egui::lerp(points[0].x - width..=points[2].x + width, mark);
        let painter = painter.with_clip_rect(clip);
        painter.line(points.to_vec(), egui::Stroke::new(width, theme.panel));
        painter.circle_filled(points[0], width / 2.0, theme.panel);
        painter.circle_filled(points[2], width / 2.0, theme.panel);
    }
    painter.galley(egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, theme.text);
    resp
}

pub fn caret(painter: &egui::Painter, center: egui::Pos2, open: f32, color: Color32) {
    let galley = painter.layout_no_wrap(icons::CARET_RIGHT.to_owned(), FontId::proportional(SMALL), color);
    let pos = center - galley.size() / 2.0;
    painter.add(egui::epaint::TextShape::new(pos, galley, color).with_angle_and_anchor(open * std::f32::consts::FRAC_PI_2, Align2::CENTER_CENTER));
}

pub fn section(ui: &mut Ui, theme: &Theme, title: &str, open: &mut bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
    if resp.clicked() {
        *open ^= true;
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, ui.is_enabled(), title));
    access(ui, resp.id, Role::Button, title, |n| n.set_expanded(*open));
    let h = anim(ui, resp.id.with("hover"), ui.rect_contains_pointer(rect));
    let t = anim(ui, resp.id.with("open"), *open);
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, mix(theme.panel, theme.bar, 0.5 + 0.5 * h));
    painter.hline(rect.x_range(), rect.top() + 0.5, egui::Stroke::new(1.0, theme.border));
    caret(&painter, egui::pos2(rect.left() + 12.0, rect.center().y), t, theme.text);
    fit(ui, egui::pos2(rect.left() + 24.0, rect.center().y), Align2::LEFT_CENTER, title, FontId::proportional(NOTE), theme.text, rect.width() - 36.0);
    focus_ring(ui, theme, rect, resp.id);
    resp
}

pub fn reveal(ui: &Ui, id: Id, open: bool) -> f32 {
    cubic_out(animate(ui, id, open, ANIM * 1.4))
}

pub const SECTION: f32 = 24.0;
const SECTION_MIN: f32 = 66.0;

pub fn splitter(ui: &mut Ui, theme: &Theme, id: Id, line: Rect, vertical: bool) -> Response {
    let resp = ui.interact(line.expand(3.0), id, Sense::click_and_drag());
    let hot = resp.hovered() || resp.dragged();
    if hot {
        ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
    }
    let t = anim(ui, id.with("hot"), hot);
    ui.painter().rect_filled(line.expand(t), CornerRadius::ZERO, mix(theme.border, theme.accent, t));
    resp
}

pub fn stack(ui: &mut Ui, theme: &Theme, id: Id, panes: &[(bool, Option<f32>)], sizes: &mut [Option<f32>], mut add: impl FnMut(&mut Ui, usize)) {
    let area = ui.available_rect_before_wrap();
    let open: Vec<f32> = panes.iter().enumerate().map(|(i, p)| reveal(ui, id.with(("reveal", i)), p.0)).collect();
    let wants: Vec<Option<f32>> = panes.iter().zip(sizes.iter()).map(|(p, size)| size.or(p.1)).collect();
    let avail = (area.height() - panes.len() as f32 * SECTION).max(0.0);
    let min = SECTION_MIN.min(avail / open.iter().sum::<f32>().max(1.0));
    let heights = stack_heights(avail, min, &open, &wants);
    let (mut tops, mut top) = (vec![], area.top());
    for (i, height) in heights.iter().enumerate() {
        let rect = Rect::from_min_size(egui::pos2(area.left(), top), egui::vec2(area.width(), SECTION + height));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt((id, i)), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            add(ui, i);
        });
        tops.push(top);
        top = rect.bottom();
    }
    for i in 1..panes.len() {
        let Some(prev) = panes[..i].iter().rposition(|p| p.0).filter(|_| panes[i].0) else { continue };
        let line = Rect::from_x_y_ranges(area.x_range(), tops[i] - 0.5..=tops[i] + 0.5);
        let resp = splitter(ui, theme, id.with(("split", i)), line, false);
        if resp.double_clicked() {
            (sizes[prev], sizes[i]) = (None, None);
        } else if resp.dragged() {
            stack_resize(sizes, &heights, &open, &wants, (prev, i), resp.drag_delta().y, min);
        }
    }
    ui.advance_cursor_after_rect(area);
}

pub fn stack_heights(avail: f32, min: f32, open: &[f32], wants: &[Option<f32>]) -> Vec<f32> {
    let total = avail * open.iter().sum::<f32>().min(1.0);
    let flex: f32 = open.iter().zip(wants).filter(|(_, w)| w.is_none()).map(|(t, _)| t).sum();
    let fixed: f32 = open.iter().zip(wants).filter_map(|(t, w)| w.map(|w| w * t)).sum();
    let mut heights: Vec<f32> = open.iter().zip(wants).map(|(&t, w)| match w {
        Some(w) => w * t,
        None => ((total - fixed).max(0.0) * t / flex).max(min * t),
    }).collect();
    let sum: f32 = heights.iter().sum();
    if sum < total {
        let count: f32 = open.iter().sum();
        for (h, t) in heights.iter_mut().zip(open) {
            *h += (total - sum) * if sum > 0.0 { *h / sum } else { t / count };
        }
    } else if sum > total {
        let room: Vec<f32> = heights.iter().zip(open).map(|(h, t)| (h - min * t).max(0.0)).collect();
        let spare: f32 = room.iter().sum();
        if spare > 0.0 {
            let take = (sum - total).min(spare);
            heights.iter_mut().zip(&room).for_each(|(h, r)| *h -= r * take / spare);
        }
        let left: f32 = heights.iter().sum();
        if left > total {
            heights.iter_mut().for_each(|h| *h *= total / left);
        }
    }
    heights
}

fn stack_resize(sizes: &mut [Option<f32>], heights: &[f32], open: &[f32], wants: &[Option<f32>], (prev, next): (usize, usize), dy: f32, min: f32) {
    let dy = dy.clamp((min - heights[prev]).min(0.0), (heights[next] - min).max(0.0));
    if dy == 0.0 {
        return;
    }
    for (((size, &h), &t), want) in sizes.iter_mut().zip(heights).zip(open).zip(wants) {
        if t >= 1.0 && want.is_some_and(|w| w != h) {
            *size = Some(h);
        }
    }
    (sizes[prev], sizes[next]) = (Some(heights[prev] + dy), Some(heights[next] - dy));
}

pub fn direct_wheel(events: &mut Vec<egui::Event>, line: f32, smooth: bool) {
    use egui::{Event, MouseWheelUnit, TouchPhase};
    *events = std::mem::take(events)
        .into_iter()
        .flat_map(|event| match event {
            Event::MouseWheel { unit, delta, phase: TouchPhase::Move, modifiers }
                if (unit == MouseWheelUnit::Line && (!smooth || delta.x.fract() != 0.0 || delta.y.fract() != 0.0)) || (unit == MouseWheelUnit::Point && !smooth) =>
            {
                let delta = if unit == MouseWheelUnit::Line { delta * line } else { delta };
                let parts = (delta.length() / 7.0).ceil().clamp(1.0, 1000.0);
                vec![Event::MouseWheel { unit: MouseWheelUnit::Point, delta: delta / parts, phase: TouchPhase::Move, modifiers }; parts as usize]
            }
            other => vec![other],
        })
        .collect();
}

pub fn quiet_ime(events: &mut Vec<egui::Event>, composing: &mut bool) {
    events.retain(|event| match event {
        egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => std::mem::replace(composing, !text.is_empty()) || !text.is_empty(),
        _ => true,
    });
}

pub fn compose(ctx: &egui::Context, id: Id, events: &mut Vec<egui::Event>) -> String {
    let (id, pass) = (id.with("ime"), ctx.cumulative_pass_nr());
    let last = ctx.data(|d| d.get_temp::<(u64, String)>(id));
    let mut composing = last.filter(|(at, _)| at + 1 >= pass).map(|(_, text)| text).unwrap_or_default();
    events.retain_mut(|event| {
        let text = match event {
            egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                composing = std::mem::take(text);
                return false;
            }
            egui::Event::Ime(egui::ImeEvent::Commit(text)) => std::mem::take(text),
            egui::Event::Ime(_) => return false,
            _ => return true,
        };
        composing.clear();
        let typed = !matches!(text.as_str(), "" | "\n" | "\r");
        *event = egui::Event::Text(text);
        typed
    });
    ctx.data_mut(|d| d.insert_temp(id, (pass, composing.clone())));
    composing
}

pub fn ime(ui: &Ui, caret: Rect, composing: &str, font: &FontId, theme: &Theme) {
    let shown = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or_default() * caret;
    ui.output_mut(|o| {
        o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Normal, rect: shown, cursor_rect: shown, should_interrupt_composition: false });
    });
    if composing.is_empty() {
        return;
    }
    let galley = ui.painter().layout_no_wrap(composing.to_owned(), font.clone(), theme.text);
    let clip = ui.clip_rect();
    let left = caret.left().min(clip.right() - galley.size().x).max(clip.left());
    let area = Rect::from_min_size(egui::pos2(left, caret.top()), egui::vec2(galley.size().x, caret.height().max(galley.size().y)));
    ui.painter().rect_filled(area, CornerRadius::ZERO, theme.bg);
    ui.painter().galley(area.min, galley, theme.text);
    ui.painter().hline(area.x_range(), area.bottom() - 1.0, egui::Stroke::new(1.0, theme.accent));
}

pub fn option_text(events: &mut Vec<egui::Event>) {
    let mut at = 0;
    while at + 1 < events.len() {
        if matches!(&events[at..at + 2], [egui::Event::Key { pressed: true, modifiers, .. }, egui::Event::Text(text)]
            if modifiers.alt && !modifiers.ctrl && !modifiers.command && text.is_ascii())
        {
            events.remove(at);
        }
        at += 1;
    }
}

pub fn hold_releases(events: &mut Vec<egui::Event>, held: &mut Vec<egui::Event>) {
    let release = |e: &egui::Event| matches!(e, egui::Event::Key { pressed: false, modifiers, .. } if modifiers.is_none());
    if events.is_empty() {
        return;
    }
    let only = events.iter().all(release);
    held.append(events);
    if !only {
        std::mem::swap(events, held);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui::{Event, PointerButton, pos2};

    #[test]
    fn a_composition_is_shown_and_its_result_is_typed_once() {
        let ctx = egui::Context::default();
        let preedit = |text: &str| Event::Ime(egui::ImeEvent::Preedit { text: text.into(), active_range_chars: None });
        let commit = |text: &str| Event::Ime(egui::ImeEvent::Commit(text.into()));
        let step = |mut events: Vec<Event>| {
            let mut shown = String::new();
            ctx.run_ui(Default::default(), |ui| shown = compose(ui.ctx(), Id::new("t"), &mut events)).textures_delta.clear();
            (shown, events)
        };
        assert_eq!(step(vec![preedit("に")]), ("に".to_owned(), vec![]));
        assert_eq!(step(vec![]), ("に".to_owned(), vec![]));
        assert_eq!(step(vec![preedit(""), commit("日本")]), (String::new(), vec![Event::Text("日本".into())]));
        assert_eq!(step(vec![commit(""), commit("\n")]), (String::new(), vec![]));
        step(vec![preedit("に")]);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        assert_eq!(step(vec![]).0, "");

        let mut composing = false;
        let mut kept = |text: &str| {
            let mut events = vec![preedit(text)];
            quiet_ime(&mut events, &mut composing);
            events.len()
        };
        assert_eq!([kept(""), kept("に"), kept(""), kept("")], [0, 1, 1, 0]);
    }

    #[test]
    fn a_character_typed_with_option_is_not_a_shortcut() {
        let key = |modifiers| Event::Key { key: egui::Key::L, physical_key: None, pressed: true, repeat: false, modifiers };
        let kept = |modifiers, text: &str| {
            let mut events = vec![key(modifiers), Event::Text(text.into())];
            option_text(&mut events);
            events.len()
        };
        assert_eq!(kept(egui::Modifiers::ALT, "@"), 1);
        assert_eq!(kept(egui::Modifiers::ALT, "¬"), 2);
        assert_eq!(kept(egui::Modifiers::NONE, "l"), 2);
    }

    pub(crate) fn menu_keys(ctx: &egui::Context) -> Option<Vec<char>> {
        ctx.data(|d| d.get_temp::<(u64, Id, Vec<char>)>(Id::new("menu_keys_active").with(ctx.viewport_id()))).map(|a| a.2)
    }

    pub(crate) fn press(c: char) -> Vec<Event> {
        let key = egui::Key::from_name(&c.to_ascii_uppercase().to_string()).unwrap();
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }, Event::Text(c.to_string())]
    }

    #[test]
    fn lone_key_releases_wait_for_the_next_event_and_keep_their_order() {
        let key = |pressed, modifiers| Event::Key { key: egui::Key::A, physical_key: None, pressed, repeat: false, modifiers };
        let (down, up, ctrl_up) = (key(true, Default::default()), key(false, Default::default()), key(false, egui::Modifiers::COMMAND));
        let mut held = vec![];
        let mut feed = |events: &[&Event]| {
            let mut events = events.iter().map(|&e| e.clone()).collect();
            hold_releases(&mut events, &mut held);
            events
        };
        assert_eq!(feed(&[&down]), std::slice::from_ref(&down));
        assert!(feed(&[&up]).is_empty());
        assert!(feed(&[]).is_empty());
        assert_eq!(feed(&[&down]), [up.clone(), down.clone()]);
        assert_eq!(feed(&[&up, &down]), [up.clone(), down]);
        assert_eq!(feed(&[&ctrl_up]), [ctrl_up]);
    }

    struct Menu {
        ctx: egui::Context,
        items: Vec<(&'static str, bool)>,
        fired: Vec<String>,
        typed: Vec<Event>,
        sub: Option<Rect>,
    }

    impl Menu {
        fn open(items: &[(&'static str, bool)], on: bool, map: &[(&str, &str)]) -> Self {
            let ctx = egui::Context::default();
            configure_menu_keys(&ctx, on, &map.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
            let mut menu = Menu { ctx, items: items.to_vec(), fired: vec![], typed: vec![], sub: None };
            let pos = pos2(20.0, 10.0);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![], vec![]] {
                menu.frame(events);
            }
            menu
        }

        fn frame(&mut self, events: Vec<Event>) {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), events, focused: true, ..Default::default() };
            let (items, fired, typed, sub) = (&self.items, &mut self.fired, &mut self.typed, &mut self.sub);
            let mut out = self.ctx.run_ui(input, |ui| {
                typed.extend(ui.input(|i| i.events.iter().filter(|e| matches!(e, Event::Key { .. } | Event::Text(_))).cloned().collect::<Vec<_>>()));
                let target = ui.add(egui::Label::new("target target target").sense(Sense::click()));
                target.context_menu(|ui| {
                    for (label, enabled) in items {
                        if let Some(label) = label.strip_prefix('>') {
                            *sub = Some(ui.menu_button("More", |ui| if menu_item(ui, label).clicked() { fired.push(label.to_string()) }).response.rect);
                        } else if menu_item_with(ui, label, *label, *enabled, "").clicked() {
                            fired.push(label.to_string());
                        }
                    }
                });
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn a_menu_key_runs_its_item_once_and_closes_the_menu() {
        let mut menu = Menu::open(&[("Copy", true), ("Cut", true), ("Copy Path", true), ("Paste", true)], true, &[]);
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['c', 'u', 'o', 'p']));
        menu.frame(press('u'));
        assert_eq!(menu.fired, ["Cut"]);
        assert!(menu.typed.is_empty());
        menu.frame(vec![]);
        menu.frame(press('p'));
        assert_eq!(menu.fired, ["Cut"]);
        assert_eq!(menu_keys(&menu.ctx), None);
        assert!(matches!(menu.typed[..], [Event::Key { .. }, Event::Text(_)]));
    }

    #[test]
    fn overrides_take_a_key_and_free_the_old_one() {
        let menu = Menu::open(&[("Discard", true), ("Delete", true)], true, &[]);
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['d', 'e']));
        let mut menu = Menu::open(&[("Discard", true), ("Delete", true)], true, &[("Delete", "D")]);
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['i', 'd']));
        menu.frame(press('d'));
        assert_eq!(menu.fired, ["Delete"]);
        let menu = Menu::open(&[("Discard", true), ("Delete", true)], true, &[("Discard", "x")]);
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['x', 'd']));
        let menu = Menu::open(&[("Discard", true), ("Delete", true)], true, &[("Discard", "")]);
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['d']));
    }

    #[test]
    fn switched_off_and_disabled_items_ignore_their_keys() {
        let mut menu = Menu::open(&[("Cut", true), ("Copy", true)], false, &[]);
        assert_eq!(menu_keys(&menu.ctx), None);
        menu.frame(press('c'));
        assert!(menu.fired.is_empty());
        assert_eq!(menu.typed.len(), 2);
        let mut menu = Menu::open(&[("Cut", false), ("Copy", true)], true, &[]);
        menu.frame(press('c'));
        assert!(menu.fired.is_empty());
        assert!(menu.typed.is_empty());
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['c', 'o']));
        menu.frame(press('o'));
        assert_eq!(menu.fired, ["Copy"]);
    }

    #[test]
    fn keys_act_on_the_innermost_open_menu() {
        let mut menu = Menu::open(&[("Cut", true), (">Zoom", true)], true, &[]);
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['c']));
        let more = menu.sub.unwrap().center();
        for _ in 0..3 {
            menu.frame(vec![Event::PointerMoved(more)]);
        }
        assert_eq!(menu_keys(&menu.ctx), Some(vec!['z']));
        menu.frame(press('c'));
        assert!(menu.fired.is_empty());
        menu.frame(press('z'));
        assert_eq!(menu.fired, ["Zoom"]);
        menu.frame(vec![]);
        assert_eq!(menu_keys(&menu.ctx), None);
    }

    #[test]
    fn splits_touchpad_and_unsmoothed_wheel_input_into_direct_steps() {
        use egui::{Event, MouseWheelUnit as U, TouchPhase, vec2};
        let wheel = |unit, y| Event::MouseWheel { unit, delta: vec2(0.0, y), phase: TouchPhase::Move, modifiers: Default::default() };
        let sum = |events: &[Event]| events.iter().map(|e| if let Event::MouseWheel { unit: U::Point, delta, .. } = e { assert!(delta.length() < 8.0); delta.y } else { 0.0 }).sum::<f32>();
        let mut events = vec![wheel(U::Line, -0.35), wheel(U::Line, 1.0), wheel(U::Point, 30.0), Event::Copy];
        direct_wheel(&mut events, 40.0, true);
        assert_eq!((events.len(), sum(&events[..2])), (5, -14.0));
        assert!(matches!(events[2..], [Event::MouseWheel { unit: U::Line, .. }, Event::MouseWheel { unit: U::Point, .. }, Event::Copy]));
        let mut events = vec![wheel(U::Line, 1.0), wheel(U::Point, 30.0)];
        direct_wheel(&mut events, 40.0, false);
        assert_eq!((events.len(), sum(&events).round()), (11, 70.0));
    }

    #[test]
    fn draws_a_centered_logo() {
        let image = logo_image(64, true);
        let at = |x: usize, y: usize| image.pixels[y * 64 + x];
        assert_eq!(at(0, 0), Color32::TRANSPARENT);
        assert_eq!(at(42, 42), Color32::BLACK);
        assert_eq!(at(54, 32), Color32::from_rgb(191, 224, 240));
        assert_eq!(logo_image(64, false).pixels[42 * 64 + 42], Color32::WHITE);
        assert!((0..64 * 64).all(|i| at(i % 64, i / 64) == at(63 - i % 64, i / 64) && at(i % 64, i / 64) == at(i % 64, 63 - i / 64)));
    }

    fn shapes(theme: &Theme) -> usize {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 20.0));
            row_bg(ui, theme, rect, Id::new("row"), true, true);
            icon_button(ui, theme, icons::X, 20.0, true, "");
        });
        out.textures_delta.clear();
        out.shapes.len()
    }

    #[test]
    fn high_contrast_themes_draw_borders() {
        assert_eq!(shapes(&Theme::hc_dark()), shapes(&Theme::dark()) + 2);
        assert_eq!(shapes(&Theme::hc_light()), shapes(&Theme::light()) + 2);
    }

    #[test]
    fn stack_heights_fill_the_space_and_respect_the_minimum() {
        let sum = |h: &[f32]| h.iter().sum::<f32>();
        assert_eq!(stack_heights(400.0, 66.0, &[1.0; 3], &[Some(100.0), None, Some(50.0)]), [100.0, 250.0, 50.0]);
        assert_eq!(stack_heights(300.0, 66.0, &[1.0; 3], &[None; 3]), [100.0; 3]);
        let collapsed = stack_heights(400.0, 66.0, &[1.0, 0.0, 1.0], &[Some(100.0), None, Some(50.0)]);
        assert!((sum(&collapsed) - 400.0).abs() < 1e-3 && collapsed[1] == 0.0 && collapsed[0] > 2.0 * collapsed[2] - 1e-3);
        let squeezed = stack_heights(400.0, 66.0, &[1.0; 3], &[Some(300.0), None, Some(200.0)]);
        assert!((sum(&squeezed) - 400.0).abs() < 1e-3 && squeezed[1] == 66.0 && squeezed.iter().all(|&h| h >= 66.0));
        let tiny = stack_heights(60.0, 20.0, &[1.0; 3], &[Some(300.0), None, Some(200.0)]);
        assert!((sum(&tiny) - 60.0).abs() < 1e-3);
        assert_eq!(stack_heights(400.0, 66.0, &[1.0, 1.0], &[Some(0.0), None]), [0.0, 400.0]);
        assert_eq!(stack_heights(400.0, 66.0, &[0.0; 2], &[Some(10.0), None]), [0.0; 2]);
    }

    #[test]
    fn stack_resize_moves_one_border_and_clamps() {
        let (open, wants) = ([1.0; 3], [Some(100.0), None, None]);
        let heights = stack_heights(400.0, 66.0, &open, &wants);
        let mut sizes = [None; 3];
        stack_resize(&mut sizes, &heights, &open, &wants, (1, 2), 500.0, 66.0);
        assert_eq!(sizes, [None, Some(234.0), Some(66.0)]);
        let wants = [Some(100.0), sizes[1], sizes[2]];
        assert_eq!(stack_heights(400.0, 66.0, &open, &wants), [100.0, 234.0, 66.0]);
        stack_resize(&mut sizes, &stack_heights(400.0, 66.0, &open, &wants), &open, &wants, (1, 2), 66.0, 66.0);
        assert_eq!(sizes, [None, Some(234.0), Some(66.0)]);
    }

    fn run_stack(ctx: &egui::Context, open: &mut [bool; 3], sizes: &mut [Option<f32>], events: Vec<egui::Event>) -> Vec<f32> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(200.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut heights = vec![0.0; 3];
        let mut out = ctx.run_ui(input, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let panes = [(open[0], Some(60.0)), (open[1], None), (open[2], Some(100.0))];
            stack(ui, &Theme::dark(), Id::new("stack"), &panes, sizes, |ui, i| {
                section(ui, &Theme::dark(), "PANE", &mut open[i]);
                heights[i] = ui.max_rect().height();
            });
        });
        out.textures_delta.clear();
        heights
    }

    #[test]
    fn dragging_a_stack_border_resizes_its_neighbours() {
        let ctx = egui::Context::default();
        let (mut open, mut sizes) = ([true; 3], [None; 3]);
        let rest = |ctx: &egui::Context, open: &mut [bool; 3], sizes: &mut [Option<f32>]| (0..30).map(|_| run_stack(ctx, open, sizes, vec![])).last().unwrap();
        let start = rest(&ctx, &mut open, &mut sizes);
        assert_eq!(start, [84.0, 192.0, 124.0]);
        let total: f32 = start.iter().sum();
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let drag = |ctx: &egui::Context, open: &mut [bool; 3], sizes: &mut [Option<f32>], from: egui::Pos2, dy: f32| {
            let to = from + Vec2::new(0.0, dy);
            run_stack(ctx, open, sizes, vec![egui::Event::PointerMoved(from)]);
            run_stack(ctx, open, sizes, vec![button(from, true)]);
            run_stack(ctx, open, sizes, vec![egui::Event::PointerMoved(to)]);
            run_stack(ctx, open, sizes, vec![button(to, false)]);
        };
        let border = egui::pos2(100.0, start[0] + start[1]);
        drag(&ctx, &mut open, &mut sizes, border, -40.0);
        let moved = rest(&ctx, &mut open, &mut sizes);
        assert_eq!(moved, [84.0, 152.0, 164.0]);
        assert_eq!(moved.iter().sum::<f32>(), total);

        drag(&ctx, &mut open, &mut sizes, border - Vec2::new(0.0, 40.0), -500.0);
        let squeezed = rest(&ctx, &mut open, &mut sizes);
        assert_eq!(squeezed[1], SECTION + SECTION_MIN);
        assert_eq!(squeezed.iter().sum::<f32>(), total);

        open[2] = false;
        let collapsed = rest(&ctx, &mut open, &mut sizes);
        assert_eq!(collapsed[2], SECTION);
        assert!((collapsed.iter().sum::<f32>() - total).abs() < 0.01);
        open[2] = true;
        assert_eq!(rest(&ctx, &mut open, &mut sizes), squeezed);

        let line = egui::pos2(100.0, squeezed[0] + squeezed[1]);
        run_stack(&ctx, &mut open, &mut sizes, vec![egui::Event::PointerMoved(line)]);
        for _ in 0..2 {
            run_stack(&ctx, &mut open, &mut sizes, vec![button(line, true)]);
            run_stack(&ctx, &mut open, &mut sizes, vec![button(line, false)]);
        }
        assert_eq!(sizes, [None; 3]);
        assert_eq!(rest(&ctx, &mut open, &mut sizes), start);
    }

    #[test]
    fn font_atlas_stays_small_on_a_driver_with_huge_textures() {
        let ctx = egui::Context::default();
        ctx.plugin_or_default::<AtlasLimit>();
        let input = egui::RawInput { max_texture_side: Some(16384), ..Default::default() };
        ctx.run_ui(input, |ui| { ui.label("text"); }).textures_delta.clear();
        assert_eq!(ctx.fonts(|f| f.font_image_size()[0]), 4096);
    }

    #[test]
    fn tabs_without_room_move_into_a_menu_and_the_active_one_stays() {
        let widths = [80.0, 70.0, 120.0, 80.0, 60.0];
        assert_eq!(tabs_that_fit(&widths, 4, 410.0, 26.0), [0, 1, 2, 3, 4]);
        assert_eq!(tabs_that_fit(&widths, 0, 400.0, 26.0), [0, 1, 2, 3]);
        assert_eq!(tabs_that_fit(&widths, 4, 300.0, 26.0), [0, 1, 4]);
        assert_eq!(tabs_that_fit(&widths, 3, 40.0, 26.0), [3]);
        assert!(tabs_that_fit(&[], 0, 40.0, 26.0).is_empty());
    }

    #[test]
    fn eases_and_varies_skeleton_rows() {
        for ease in [back_out, cubic_out] {
            assert!(ease(0.0).abs() < 1e-5 && (ease(1.0) - 1.0).abs() < 1e-5);
            assert!(ease(0.1) > 0.0 && ease(-1.0) == ease(0.0) && ease(2.0) == ease(1.0));
        }
        assert!((0..20).any(|i| back_out(i as f32 / 20.0) > 1.05));
        assert!((0..20).all(|i| cubic_out(i as f32 / 20.0) <= cubic_out((i + 1) as f32 / 20.0)));
        assert!((0..50).all(|row| (0.35..=0.85).contains(&skeleton_fraction(row))));
        assert!((0..4).map(skeleton_fraction).any(|f| f != skeleton_fraction(0)));
    }

    #[test]
    fn text_that_does_not_fit_ends_in_an_ellipsis_with_a_tooltip() {
        let ctx = egui::Context::default();
        let long = "a very long file name that does not fit in the row.rs";
        let font = FontId::proportional(13.0);
        let mut rects = vec![];
        let mut cut = vec![];
        let frame = |events: Vec<Event>, rects: &mut Vec<Rect>, cut: &mut Vec<bool>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(400.0, 300.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                *rects = [(long, 400.0), (long, 120.0), (long, 0.0)].map(|(text, width)| fit(ui, pos2(10.0, 20.0), Align2::LEFT_CENTER, text, font.clone(), Color32::WHITE, width)).to_vec();
                *cut = [400.0, 120.0].map(|width| elide(ui, long, font.clone(), Color32::WHITE, width).elided).to_vec();
            });
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|s| match &s.shape { egui::Shape::Text(t) => Some(t.galley.text().to_owned()), _ => None }).collect::<Vec<_>>()
        };
        frame(vec![], &mut rects, &mut cut);
        assert_eq!(cut, [false, true]);
        assert!(rects[0].width() > 120.0 && rects[1].width() <= 120.0 && rects[2].width() == 0.0, "{rects:?}");

        let over = rects[1].center();
        let mut texts = frame(vec![Event::PointerMoved(over)], &mut rects, &mut cut);
        for _ in 0..120 {
            texts = frame(vec![], &mut rects, &mut cut);
        }
        assert_eq!(texts.iter().filter(|t| *t == long).count(), 3, "both rows and the tooltip with the whole text: {texts:?}");
    }
}
