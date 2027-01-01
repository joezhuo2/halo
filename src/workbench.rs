#[cfg(test)]
mod tests;

use crate::app::Halo;
use crate::command::Command;
use crate::terminal::PanelTab;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, CornerRadius, CursorIcon, FontId, Frame, Id, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Explorer,
    Search,
    SourceControl,
    RunAndDebug,
    Testing,
    Database,
    Outline,
    Timeline,
    Docker,
    Remote,
    Ai,
    Problems,
    Output,
    DebugConsole,
    TestResults,
    Terminal,
    Ports,
    LiveShare,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Primary,
    Secondary,
    Panel,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Center,
    Justify,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activity {
    Side,
    Top,
    Hidden,
}

use View::*;

pub const ALL: [View; 18] = [Explorer, Search, SourceControl, RunAndDebug, Testing, Database, Outline, Timeline, Docker, Remote, LiveShare, Ai, Problems, Output, DebugConsole, Terminal, Ports, TestResults];
pub const MOVABLE: [View; 16] = [Explorer, SourceControl, RunAndDebug, Testing, Database, Outline, Timeline, Docker, Remote, LiveShare, Ai, Problems, Output, DebugConsole, TestResults, Terminal];
pub const PLACES: [Place; 3] = [Place::Primary, Place::Secondary, Place::Panel];
pub const ACTIVITY: f32 = 46.0;
pub const STRIP: f32 = 34.0;
pub const PRIMARY: (f32, f32) = (170.0, 640.0);
pub const SECONDARY: (f32, f32) = (240.0, 800.0);
pub const PANEL: (f32, f32) = (90.0, 900.0);
pub const PANEL_WIDTH: (f32, f32) = (170.0, 900.0);
pub const RATIO: f32 = 0.62;

impl View {
    pub fn name(self) -> &'static str {
        match self {
            Explorer => "Explorer",
            Search => "Search",
            SourceControl => "Source Control",
            RunAndDebug => "Run and Debug",
            Testing => "Testing",
            Database => "Database",
            Outline => "Outline",
            Timeline => "Timeline",
            Docker => "Docker",
            Remote => "Remote",
            Ai => "AI",
            Problems => "Problems",
            Output => "Output",
            DebugConsole => "Debug Console",
            TestResults => "Test Results",
            Terminal => "Terminal",
            Ports => "Ports",
            LiveShare => "Live Share",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Explorer => icons::FILES,
            Search => icons::MAGNIFYING_GLASS,
            SourceControl => icons::GIT_BRANCH,
            RunAndDebug => icons::BUG,
            Testing => icons::FLASK,
            Database => icons::DATABASE,
            Outline => icons::LIST_BULLETS,
            Timeline => icons::CLOCK_COUNTER_CLOCKWISE,
            Docker => icons::SHIPPING_CONTAINER,
            Remote => icons::HARD_DRIVES,
            Ai => icons::ROBOT,
            Problems => icons::WARNING,
            Output => icons::TEXT_ALIGN_LEFT,
            DebugConsole => icons::BUG_BEETLE,
            TestResults => icons::CHECK_SQUARE,
            Terminal => icons::TERMINAL_WINDOW,
            Ports => icons::PLUGS,
            LiveShare => icons::USERS_THREE,
        }
    }

    pub fn home(self) -> Place {
        match self {
            Ai => Place::Secondary,
            Problems | Output | DebugConsole | TestResults | Terminal | Ports => Place::Panel,
            _ => Place::Primary,
        }
    }

    pub fn tab(self) -> Option<PanelTab> {
        Some(match self {
            Problems => PanelTab::Problems,
            Output => PanelTab::Output,
            DebugConsole => PanelTab::Debug,
            TestResults => PanelTab::Tests,
            Terminal => PanelTab::Terminal,
            Ports => PanelTab::Ports,
            _ => return None,
        })
    }

    fn tip(self) -> &'static str {
        match self {
            Explorer => "Explorer (Ctrl+Shift+E)",
            Search => "Search (Ctrl+Shift+F)",
            SourceControl => "Source Control (Ctrl+Shift+G)",
            RunAndDebug => "Run and Debug (Ctrl+Shift+D)",
            view => view.name(),
        }
    }
}

impl Place {
    pub fn name(self) -> &'static str {
        match self {
            Place::Primary => "Primary Side Bar",
            Place::Secondary => "Secondary Side Bar",
            Place::Panel => "Panel",
        }
    }
}

impl Edge {
    pub fn parse(text: &str) -> Self {
        match text {
            "left" => Edge::Left,
            "right" => Edge::Right,
            "top" => Edge::Top,
            _ => Edge::Bottom,
        }
    }

    pub fn side(text: &str) -> Self {
        if text == "right" { Edge::Right } else { Edge::Left }
    }

    pub fn flip(self) -> Self {
        match self {
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
            Edge::Top => Edge::Bottom,
            Edge::Bottom => Edge::Top,
        }
    }

    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

impl Align {
    pub fn parse(text: &str) -> Self {
        match text {
            "justify" => Align::Justify,
            "left" => Align::Left,
            "right" => Align::Right,
            _ => Align::Center,
        }
    }
}

impl Activity {
    pub fn parse(text: &str) -> Self {
        match text {
            "top" | "bottom" => Activity::Top,
            "hidden" => Activity::Hidden,
            _ => Activity::Side,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Zen {
    pub shown: [bool; 3],
    pub fullscreen: bool,
    pub centered: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Workbench {
    pub moved: Vec<(View, Place)>,
    pub detached: Vec<(View, Option<[f32; 4]>)>,
    pub active: [Option<View>; 3],
    pub panel_at: Option<Edge>,
    pub panel_max: bool,
    pub primary_size: f32,
    pub secondary_size: f32,
    pub panel_size: f32,
    pub panel_width: f32,
    pub fullscreen: bool,
    pub centered: bool,
    pub centered_ratio: f32,
    pub zen: Option<Zen>,
}

impl Default for Workbench {
    fn default() -> Self {
        Self {
            moved: vec![],
            detached: vec![],
            active: [None, None, Some(Terminal)],
            panel_at: None,
            panel_max: false,
            primary_size: 260.0,
            secondary_size: 380.0,
            panel_size: 240.0,
            panel_width: 420.0,
            fullscreen: false,
            centered: false,
            centered_ratio: RATIO,
            zen: None,
        }
    }
}

impl Workbench {
    pub fn place(&self, view: View) -> Place {
        self.moved.iter().find(|m| m.0 == view).map_or(view.home(), |m| m.1)
    }

    pub fn views(&self, place: Place) -> Vec<View> {
        ALL.into_iter().filter(|v| self.place(*v) == place && !self.is_detached(*v)).collect()
    }

    pub fn tops(&self, place: Place) -> Vec<View> {
        let views = self.views(place);
        let explorer = views.contains(&Explorer);
        views.into_iter().filter(|v| !(explorer && matches!(v, Outline | Timeline))).collect()
    }

    pub fn shown(&self, place: Place) -> Option<View> {
        let tops = self.tops(place);
        self.active[place as usize].filter(|v| tops.contains(v)).or(tops.first().copied())
    }

    pub fn activate(&mut self, view: View) -> Place {
        let place = self.place(view);
        let host = if self.tops(place).contains(&view) { view } else { Explorer };
        self.active[place as usize] = Some(host);
        place
    }

    pub fn move_view(&mut self, view: View, place: Place) -> bool {
        if !MOVABLE.contains(&view) || self.place(view) == place {
            return false;
        }
        self.moved.retain(|m| m.0 != view);
        if place != view.home() {
            self.moved.push((view, place));
        }
        true
    }

    pub fn is_detached(&self, view: View) -> bool {
        self.detached.iter().any(|d| d.0 == view)
    }

    pub fn detach(&mut self, view: View) -> bool {
        if self.is_detached(view) {
            return false;
        }
        self.detached.push((view, None));
        true
    }

    pub fn attach(&mut self, view: View) -> bool {
        let before = self.detached.len();
        self.detached.retain(|d| d.0 != view);
        before != self.detached.len()
    }

    pub fn reset_views(&mut self) {
        self.moved.clear();
        self.detached.clear();
        self.active = Self::default().active;
    }

    pub fn enter_zen(&mut self, shown: [bool; 3], full: bool, center: bool) -> [bool; 3] {
        self.zen = Some(Zen { shown, fullscreen: self.fullscreen, centered: self.centered });
        self.fullscreen |= full;
        self.centered |= center;
        [false; 3]
    }

    pub fn leave_zen(&mut self) -> Option<[bool; 3]> {
        let zen = self.zen.take()?;
        (self.fullscreen, self.centered) = (zen.fullscreen, zen.centered);
        Some(zen.shown)
    }
}

pub struct Spec {
    pub side: Edge,
    pub panel_at: Edge,
    pub align: Align,
    pub activity: Activity,
    pub primary: Option<f32>,
    pub secondary: Option<f32>,
    pub panel: Option<f32>,
    pub max: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rects {
    pub activity: Option<Rect>,
    pub primary: Option<Rect>,
    pub secondary: Option<Rect>,
    pub panel: Option<Rect>,
    pub editor: Rect,
}

fn cut(rest: &mut Rect, edge: Edge, size: f32) -> Rect {
    let mut piece = *rest;
    match edge {
        Edge::Left => {
            rest.min.x = (rest.min.x + size).min(rest.max.x);
            piece.max.x = rest.min.x;
        }
        Edge::Right => {
            rest.max.x = (rest.max.x - size).max(rest.min.x);
            piece.min.x = rest.max.x;
        }
        Edge::Top => {
            rest.min.y = (rest.min.y + size).min(rest.max.y);
            piece.max.y = rest.min.y;
        }
        Edge::Bottom => {
            rest.max.y = (rest.max.y - size).max(rest.min.y);
            piece.min.y = rest.max.y;
        }
    }
    piece
}

pub fn place(area: Rect, s: &Spec) -> Rects {
    let mut rest = area;
    let side = if s.side == Edge::Right { Edge::Right } else { Edge::Left };
    let bar = (s.activity == Activity::Side).then(|| cut(&mut rest, side, ACTIVITY));
    let align = if s.panel_at == Edge::Bottom && !s.max { s.align } else { Align::Center };
    let early = |edge: Edge| match align {
        Align::Justify => true,
        Align::Left => edge == Edge::Left,
        Align::Right => edge == Edge::Right,
        Align::Center => false,
    };
    let bars = [(side, s.primary), (side.flip(), s.secondary)];
    let mut out = [None, None];
    for (slot, (edge, size)) in bars.iter().enumerate().filter(|(_, (edge, _))| !early(*edge)) {
        out[slot] = size.map(|w| cut(&mut rest, *edge, w));
    }
    let panel = s.panel.map(|size| cut(&mut rest, s.panel_at, if s.max { f32::INFINITY } else { size }));
    for (slot, (edge, size)) in bars.iter().enumerate().filter(|(_, (edge, _))| early(*edge)) {
        out[slot] = size.map(|w| cut(&mut rest, *edge, w));
    }
    let [mut primary, secondary] = out;
    let activity = match s.activity {
        Activity::Side => bar,
        Activity::Top => primary.as_mut().map(|p| cut(p, Edge::Top, STRIP)),
        Activity::Hidden => None,
    };
    Rects { activity, primary, secondary, panel, editor: rest }
}

pub fn centered(editor: Rect, ratio: f32) -> Rect {
    Rect::from_center_size(editor.center(), vec2(editor.width() * ratio.clamp(0.2, 1.0), editor.height()))
}

fn edge_line(rect: Rect, edge: Edge) -> Rect {
    match edge {
        Edge::Left => Rect::from_x_y_ranges(rect.left() - 0.5..=rect.left() + 0.5, rect.y_range()),
        Edge::Right => Rect::from_x_y_ranges(rect.right() - 0.5..=rect.right() + 0.5, rect.y_range()),
        Edge::Top => Rect::from_x_y_ranges(rect.x_range(), rect.top() - 0.5..=rect.top() + 0.5),
        Edge::Bottom => Rect::from_x_y_ranges(rect.x_range(), rect.bottom() - 0.5..=rect.bottom() + 0.5),
    }
}

fn splitter(ui: &mut Ui, theme: &Theme, id: Id, rect: Rect, edge: Edge) -> Response {
    ui::splitter(ui, theme, id, edge_line(rect, edge), edge.vertical())
}

fn resize(ui: &mut Ui, theme: &Theme, id: &str, rect: Rect, edge: Edge, size: &mut f32, range: (f32, f32)) {
    let d = splitter(ui, theme, Id::new(id), rect, edge).drag_delta();
    let grow = match edge {
        Edge::Right => d.x,
        Edge::Left => -d.x,
        Edge::Bottom => d.y,
        Edge::Top => -d.y,
    };
    *size = (*size + grow).clamp(range.0, range.1);
}

fn activity_item(ui: &mut Ui, theme: &Theme, icon: &str, active: bool, tip: &str, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    ui::item(ui, &resp, ui::Role::Tab, tip, active);
    let h = ui::anim(ui, resp.id.with("hover"), resp.hovered());
    let a = ui::anim(ui, resp.id.with("active"), active);
    if ui.is_rect_visible(rect) {
        ui::focus_ring(ui, theme, rect, resp.id);
        let painter = ui.painter();
        if a > 0.0 {
            let bar = match size.x > size.y {
                true => Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.max).shrink2(vec2(8.0 * (1.0 - a), 0.0)),
                false => Rect::from_min_max(rect.min, pos2(rect.left() + 2.0, rect.bottom())).shrink2(vec2(0.0, 8.0 * (1.0 - a))),
            };
            painter.rect_filled(bar, CornerRadius::ZERO, ui::with_alpha(theme.accent, a));
        }
        let color = ui::mix(theme.text_dim, theme.text, h.max(a));
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(size.y * 0.52), color);
    }
    resp.on_hover_text(tip)
}

fn side_menu(ui: &mut Ui, right: bool, cmds: &mut Vec<Command>) {
    ui::menu_pad(ui);
    let items = [
        (if right { "Move Primary Side Bar Left" } else { "Move Primary Side Bar Right" }, Command::ToggleSidebarPosition),
        ("Hide Primary Side Bar", Command::ToggleSidebar),
        ("Move View...", Command::MoveView),
        ("Move View into New Window...", Command::MoveViewToNewWindow),
        ("Reset View Locations", Command::ResetViewLocations),
    ];
    for (label, cmd) in items {
        if ui::menu_item(ui, label).clicked() {
            cmds.push(cmd);
            ui.close();
        }
    }
}

impl Halo {
    pub(crate) fn visible(&mut self, place: Place) -> &mut bool {
        match place {
            Place::Primary => &mut self.session.sidebar,
            Place::Secondary => &mut self.session.ai,
            Place::Panel => &mut self.session.panel,
        }
    }

    fn is_visible(&self, place: Place) -> bool {
        [self.session.sidebar, self.session.ai, self.session.panel][place as usize]
    }

    pub(crate) fn showing(&self, view: View) -> bool {
        let place = self.session.layout.place(view);
        self.is_visible(place) && self.session.layout.shown(place) == Some(view)
    }

    pub(crate) fn reveal(&mut self, view: View) {
        let place = self.session.layout.activate(view);
        *self.visible(place) = true;
    }

    pub(crate) fn toggle_view(&mut self, view: View) {
        let place = self.session.layout.place(view);
        let before = (*self.visible(place), self.session.layout.shown(place));
        self.session.layout.activate(view);
        let same = before.1 == self.session.layout.shown(place);
        *self.visible(place) = !(before.0 && same);
    }

    pub(crate) fn panel_at(&self) -> Edge {
        self.session.layout.panel_at.unwrap_or_else(|| Edge::parse(&self.settings.panel_location))
    }

    pub(crate) fn toggle_zen(&mut self) {
        let shown = match self.session.layout.leave_zen() {
            Some(shown) => shown,
            None => {
                let now = [self.session.sidebar, self.session.ai, self.session.panel];
                self.session.layout.enter_zen(now, self.settings.zen_full_screen, self.settings.zen_center_layout)
            }
        };
        (self.session.sidebar, self.session.ai, self.session.panel) = (shown[0], shown[1], shown[2]);
    }

    pub(crate) fn layout_command(&mut self, cmd: Command) {
        use Command::*;
        let layout = &mut self.session.layout;
        match cmd {
            ToggleFullScreen => layout.fullscreen ^= true,
            ToggleZenMode => self.toggle_zen(),
            ToggleCenteredLayout => layout.centered ^= true,
            ToggleSecondarySidebar => self.session.ai ^= true,
            ToggleMaximizedPanel => {
                layout.panel_max ^= true;
                self.session.panel |= self.session.layout.panel_max;
            }
            MovePanelLeft | MovePanelRight | MovePanelBottom | MovePanelTop | TogglePanelPosition => {
                let at = match cmd {
                    MovePanelLeft => Edge::Left,
                    MovePanelRight => Edge::Right,
                    MovePanelTop => Edge::Top,
                    MovePanelBottom => Edge::Bottom,
                    _ if self.panel_at().vertical() => Edge::Bottom,
                    _ => Edge::Right,
                };
                (self.session.layout.panel_at, self.session.panel) = (Some(at), true);
            }
            ToggleSidebarPosition | AlignPanelCenter | AlignPanelJustify | AlignPanelLeft | AlignPanelRight | ActivityBarSide | ActivityBarTop
            | ActivityBarHidden => {
                let s = &mut self.settings;
                match cmd {
                    ToggleSidebarPosition => s.sidebar_location = if Edge::side(&s.sidebar_location) == Edge::Left { "right" } else { "left" }.into(),
                    AlignPanelCenter => s.panel_alignment = "center".into(),
                    AlignPanelJustify => s.panel_alignment = "justify".into(),
                    AlignPanelLeft => s.panel_alignment = "left".into(),
                    AlignPanelRight => s.panel_alignment = "right".into(),
                    ActivityBarSide => s.activity_bar_location = "default".into(),
                    ActivityBarTop => s.activity_bar_location = "top".into(),
                    _ => s.activity_bar_location = "hidden".into(),
                }
                s.save();
            }
            MoveView => {
                let items = MOVABLE.map(|v| (v.name().to_owned(), self.session.layout.place(v).name().to_owned(), MoveViewTo(v)));
                self.search.pick("Select a view to move", items.into());
            }
            MoveViewTo(view) => {
                let from = self.session.layout.place(view);
                let items = PLACES.into_iter().filter(|p| *p != from).map(|p| (p.name().to_owned(), String::new(), MoveViewPlace(view, p))).collect();
                self.search.pick(&format!("Select where to move {}", view.name()), items);
            }
            MoveViewPlace(view, place) => {
                if self.session.layout.move_view(view, place) {
                    self.reveal(view);
                }
            }
            MoveViewToNewWindow => {
                let items = ALL.into_iter().filter(|v| !layout.is_detached(*v)).map(|v| (v.name().to_owned(), layout.place(v).name().to_owned(), DetachView(v))).collect();
                self.search.pick("Select a view to move into a new window", items);
            }
            MoveViewBackToMain => match layout.detached.as_slice() {
                [] => {}
                [(view, _)] => self.cmds.push(AttachView(*view)),
                list => {
                    let items = list.iter().map(|(v, _)| (v.name().to_owned(), String::new(), AttachView(*v))).collect();
                    self.search.pick("Select a view to move back to the main window", items);
                }
            },
            DetachView(view) => drop(layout.detach(view)),
            AttachView(view) => {
                if layout.attach(view) {
                    self.reveal(view);
                }
            }
            ResetViewLocations => layout.reset_views(),
            _ => {}
        }
    }

    pub(crate) fn reconcile_panel(&mut self) {
        let tab = self.bottom.tab;
        if self.seen_panel.0 != tab
            && let Some(view) = ALL.into_iter().find(|v| v.tab() == Some(tab))
        {
            if self.session.layout.place(view) != Place::Panel && !self.seen_panel.1 {
                self.session.panel = false;
            }
            self.reveal(view);
        }
        self.bottom.tab = self.session.layout.shown(Place::Panel).and_then(View::tab).unwrap_or(PanelTab::Ports);
        self.seen_panel = (self.bottom.tab, self.session.panel);
    }

    pub(crate) fn workbench(&mut self, ui: &mut Ui) {
        self.bottom.blur();
        self.reconcile_panel();
        egui::CentralPanel::default().frame(Frame::new().fill(self.theme.bg)).show(ui, |ui| {
            let layout = &self.session.layout;
            let panel_at = self.panel_at();
            let spec = Spec {
                side: Edge::side(&self.settings.sidebar_location),
                panel_at,
                align: Align::parse(&self.settings.panel_alignment),
                activity: if layout.zen.is_some() { Activity::Hidden } else { Activity::parse(&self.settings.activity_bar_location) },
                primary: self.session.sidebar.then_some(layout.primary_size),
                secondary: (self.session.ai && !layout.views(Place::Secondary).is_empty()).then_some(layout.secondary_size),
                panel: self.session.panel.then_some(if panel_at.vertical() { layout.panel_width } else { layout.panel_size }),
                max: layout.panel_max,
            };
            let r = place(ui.max_rect(), &spec);
            crate::a11y::region(ui.ctx(), Some(crate::a11y::Region::Editor));
            self.editor_area(ui, r.editor);
            crate::a11y::region(ui.ctx(), None);
            if let Some(rect) = r.activity {
                self.icon_strip(ui, rect, Place::Primary, spec.activity == Activity::Side);
            }
            let mut targets: Vec<(Place, Rect)> = r.activity.map(|a| (Place::Primary, a)).into_iter().collect();
            for (place, rect) in [(Place::Primary, r.primary), (Place::Secondary, r.secondary), (Place::Panel, r.panel)] {
                if let Some(rect) = rect {
                    let region = match place {
                        Place::Primary => Some(crate::a11y::Region::Sidebar),
                        Place::Panel => Some(crate::a11y::Region::Panel),
                        _ => None,
                    };
                    crate::a11y::region(ui.ctx(), region);
                    self.container(ui, place, rect);
                    crate::a11y::region(ui.ctx(), None);
                    targets.push((place, rect));
                }
            }
            let theme = self.theme.clone();
            let layout = &mut self.session.layout;
            if let Some(rect) = r.primary {
                let rect = r.activity.filter(|_| spec.activity == Activity::Top).map_or(rect, |a| a.union(rect));
                resize(ui, &theme, "primary_split", rect, spec.side.flip(), &mut layout.primary_size, PRIMARY);
            }
            if let Some(rect) = r.secondary {
                resize(ui, &theme, "secondary_split", rect, spec.side, &mut layout.secondary_size, SECONDARY);
            }
            if let Some(rect) = r.panel.filter(|_| !spec.max) {
                let (size, range) = if panel_at.vertical() { (&mut layout.panel_width, PANEL_WIDTH) } else { (&mut layout.panel_size, PANEL) };
                resize(ui, &theme, "panel_split", rect, panel_at.flip(), size, range);
            }
            self.drop_view(ui, &targets);
        });
        if !self.showing(Ai) {
            self.ai.blur();
        }
    }

    fn editor_area(&mut self, ui: &mut Ui, area: Rect) {
        if area.width() < 1.0 || area.height() < 1.0 {
            return;
        }
        let layout = &self.session.layout;
        let zen = layout.zen.is_some();
        let center = layout.centered && self.editors.columns() == 1;
        let rect = if center { centered(area, layout.centered_ratio) } else { area };
        let frame = if zen && self.settings.zen_show_tabs == "none" && !self.editors.is_empty() { rect.with_min_y(rect.top() - 34.0) } else { rect };
        let plain = (zen && self.settings.zen_hide_line_numbers).then(|| {
            let mut s = self.settings.clone();
            s.line_numbers = "off".into();
            s.langs.values_mut().for_each(|l| l.line_numbers = "off".into());
            s
        });
        let ai = self.showing(Ai);
        ui.scope_builder(UiBuilder::new().max_rect(frame).id_salt("editor_area"), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            self.editors.poll_background(ui.ctx());
            if self.startup.as_ref().is_some_and(|s| s.tabs) {
                ui.add_space(42.0);
                ui::skeleton(ui, &self.theme, 12);
            } else if self.editors.is_empty() {
                self.welcome(ui);
            } else {
                self.editors.ai_open = ai;
                self.editors.ui(ui, &self.theme, plain.as_ref().unwrap_or(&self.settings), &self.git, &mut self.cmds);
                if self.editors.take_commit() {
                    self.reveal(View::SourceControl);
                    ui.memory_mut(|m| m.request_focus(Id::new("scm_message")));
                }
            }
            self.drop_files(ui, rect);
        });
        if center {
            let theme = self.theme.clone();
            for (edge, sign) in [(Edge::Left, -1.0), (Edge::Right, 1.0)] {
                let resp = splitter(ui, &theme, Id::new(("centered_margin", sign as i32)), rect, edge);
                let ratio = &mut self.session.layout.centered_ratio;
                *ratio = (*ratio + sign * 2.0 * resp.drag_delta().x / area.width()).clamp(0.2, 1.0);
                if resp.double_clicked() {
                    *ratio = RATIO;
                }
            }
        }
    }

    fn container(&mut self, ui: &mut Ui, place: Place, rect: Rect) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, self.theme.panel);
        let tops = self.session.layout.tops(place);
        let Some(mut view) = self.session.layout.shown(place) else { return };
        let mut body = rect;
        if place == Place::Panel {
            let names: Vec<String> = tops.iter().map(|v| v.name().to_uppercase()).collect();
            let labels: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut index = tops.iter().position(|v| *v == view).unwrap_or(0);
            let cwd = self.session.folder.clone();
            let (rest, dragged) = ui
                .scope_builder(UiBuilder::new().max_rect(rect).id_salt("panel_header"), |ui| {
                    self.bottom.header(ui, &self.theme, &self.settings, cwd.as_deref(), &labels, &mut index, view.tab(), &mut self.cmds)
                })
                .inner;
            (body, view) = (rest, tops[index]);
            self.session.layout.active[Place::Panel as usize] = Some(view);
            if let Some(dragged) = dragged.map(|i| tops[i]).filter(|v| MOVABLE.contains(v)) {
                self.dragging = Some(dragged);
            }
        } else if place == Place::Secondary && tops.len() > 1 {
            let strip = Rect::from_min_size(rect.min, vec2(rect.width(), STRIP));
            body.min.y = strip.bottom();
            self.icon_strip(ui, strip, place, false);
        }
        self.view_ui(ui, view, body);
    }

    fn icon_strip(&mut self, ui: &mut Ui, rect: Rect, place: Place, vertical: bool) {
        let theme = self.theme.clone();
        let tops = self.session.layout.tops(place);
        let fixed = if place != Place::Primary { 0 } else if cfg!(windows) { 3 } else { 2 };
        let room = if vertical { rect.height() } else { rect.width() } / (tops.len() + fixed).max(1) as f32;
        let size = if vertical { vec2(ACTIVITY, room.clamp(20.0, 44.0)) } else { vec2(room.clamp(20.0, 36.0), STRIP) };
        let shown = self.session.layout.shown(place).filter(|_| self.is_visible(place));
        let primary = place == Place::Primary;
        let right = Edge::side(&self.settings.sidebar_location) == Edge::Right;
        ui.painter().rect_filled(rect, CornerRadius::ZERO, if vertical { theme.bar } else { theme.panel });
        if primary {
            ui.interact(rect, Id::new("activity_bar"), Sense::click()).context_menu(|ui| side_menu(ui, right, &mut self.cmds));
        }
        let mut clicked = None;
        let layout = if vertical { Layout::top_down(egui::Align::Center) } else { Layout::left_to_right(egui::Align::Center) };
        ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout).id_salt(("icon_strip", place as u8)), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for view in &tops {
                let resp = activity_item(ui, &theme, view.icon(), shown == Some(*view), view.tip(), size);
                if resp.drag_started() && MOVABLE.contains(view) {
                    self.dragging = Some(*view);
                }
                if resp.clicked() {
                    clicked = Some(*view);
                }
                resp.context_menu(|ui| {
                    if ui::menu_item(ui, "Move into New Window").clicked() {
                        self.cmds.push(Command::DetachView(*view));
                        ui.close();
                    }
                    if primary {
                        ui.separator();
                        side_menu(ui, right, &mut self.cmds);
                    }
                });
            }
            if !primary {
                return;
            }
            ui.with_layout(if vertical { Layout::bottom_up(egui::Align::Center) } else { Layout::right_to_left(egui::Align::Center) }, |ui| {
                if activity_item(ui, &theme, icons::GEAR, false, "Settings (Ctrl+,)", size).clicked() {
                    self.cmds.push(Command::OpenSettings);
                }
                let accounts = activity_item(ui, &theme, icons::USER_CIRCLE, false, "Accounts", size);
                egui::Popup::menu(&accounts).show(|ui| self.accounts.menu(ui));
                if cfg!(windows) {
                    let folder = self.session.folder.clone();
                    let in_wsl = folder.as_deref().and_then(crate::wsl::parse).is_some();
                    let button = activity_item(ui, &theme, icons::LINUX_LOGO, in_wsl, "Switch to WSL", size);
                    egui::Popup::menu(&button).show(|ui| self.wsl.menu(ui, folder.as_deref(), &mut self.cmds));
                }
            });
        });
        match clicked {
            Some(Search) => self.cmds.push(Command::FindInFiles),
            Some(view) if primary => self.toggle_view(view),
            Some(view) => self.reveal(view),
            None => {}
        }
    }

    pub(crate) fn view_ui(&mut self, ui: &mut Ui, view: View, rect: Rect) {
        let cwd = self.session.folder.clone();
        let active = self.editors.active_path();
        ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(("view", view as u8)), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            match view {
                Explorer => self.explorer_view(ui, active.as_deref()),
                Search => self.find.ui(ui, &self.theme, &self.session.workspace.prefixed(), &mut self.editors, &mut self.cmds),
                SourceControl => self.scm.ui(ui, &self.theme, &mut self.git, &mut self.cmds),
                RunAndDebug => self.debug_view(ui),
                Testing => self.testing_view(ui),
                Database => self.database_view(ui),
                Outline => self.outline_view(ui),
                Timeline => self.timeline.ui(ui, &self.theme, active.as_deref(), &mut self.session.timeline, &mut self.cmds),
                Docker => self.docker_view(ui),
                Remote => self.remote_view(ui),
                LiveShare => self.live_share_view(ui),
                Ai => {
                    self.ai.review().unsaved = self.editors.unsaved_paths();
                    self.ai.ui(ui, &self.theme, &mut self.settings, cwd.as_deref(), &mut self.session.agent_changes, &mut self.cmds);
                }
                _ if self.startup.is_some() && view.tab() == Some(PanelTab::Terminal) => {
                    ui.add_space(8.0);
                    ui::skeleton(ui, &self.theme, 3);
                }
                _ => {
                    let rect = if view == Ports { self.remote_ports(ui, rect) } else { rect };
                    let files = self.tasks.files();
                    let tab = view.tab().unwrap_or(PanelTab::Ports);
                    let active = self.editors.active_path();
                    self.bottom.body(ui, rect, tab, &self.theme, &self.settings, cwd.as_deref(), &self.editors.lsp, &files, active.as_deref(), &mut self.cmds);
                }
            }
        });
    }

    fn outline_view(&mut self, ui: &mut Ui) {
        let (active, loading) = (!self.editors.is_empty(), self.editors.outline_loading());
        crate::app::outline(ui, &self.theme, self.editors.outline(), active, loading, &mut self.session, &mut self.cmds);
    }

    fn explorer_view(&mut self, ui: &mut Ui, active: Option<&std::path::Path>) {
        if self.startup.as_ref().is_some_and(|s| s.arg.is_some() || self.session.folder.is_some()) {
            ui.add_space(ui::SECTION + 8.0);
            return ui::skeleton(ui, &self.theme, 8);
        }
        let views = if self.session.layout.is_detached(Explorer) { vec![] } else { self.session.layout.views(self.session.layout.place(Explorer)) };
        let (has_outline, has_timeline) = (views.contains(&Outline), views.contains(&Timeline));
        let full = ui.available_rect_before_wrap().height();
        let timeline_open = has_timeline && self.session.timeline;
        let mut slots = vec![0, 1];
        let mut others = vec![];
        if has_outline {
            slots.push(2);
            others.push((Outline, self.session.outline, full * if timeline_open { 0.3 } else { 0.4 } - ui::SECTION));
        }
        if has_timeline {
            slots.push(3);
            others.push((Timeline, self.session.timeline, full * 0.3 - ui::SECTION));
        }
        let panes: Vec<_> = others.iter().map(|&(_, open, size)| (open, Some(size.max(0.0)))).collect();
        let mut sizes: Vec<_> = slots.iter().map(|&k| self.session.explorer_sizes[k]).collect();
        let tabs = self.editors.open_tabs();
        self.explorer.problems = self.editors.severities();
        let (theme, editors, session, timeline, dragging) = (&self.theme, &self.editors, &mut self.session, &mut self.timeline, &mut self.dragging);
        self.explorer.ui(ui, theme, &self.git, active, &self.settings, &tabs, &mut self.cmds, &panes, &mut sizes, |ui, i, cmds| {
            let view = others[i].0;
            // registered under the header so its click still toggles; only a real drag moves the view
            let header = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), ui::SECTION));
            let handle = ui.interact(header, Id::new(("view_drag", view as u8)), Sense::drag());
            if handle.dragged() && dragging.is_none() && ui.input(|i| i.pointer.is_decidedly_dragging()) {
                *dragging = Some(view);
            }
            match view {
                Outline => crate::app::outline(ui, theme, editors.outline(), !editors.is_empty(), editors.outline_loading(), session, cmds),
                _ => timeline.ui(ui, theme, active, &mut session.timeline, cmds),
            }
        });
        for (&k, size) in slots.iter().zip(sizes) {
            self.session.explorer_sizes[k] = size;
        }
    }

    fn drop_view(&mut self, ui: &Ui, targets: &[(Place, Rect)]) {
        let Some(view) = self.dragging else { return };
        let ctx = ui.ctx().clone();
        ctx.set_cursor_icon(CursorIcon::Grabbing);
        let pos = ctx.pointer_latest_pos();
        let target = pos.and_then(|p| targets.iter().find(|(_, r)| r.contains(p))).copied();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("view_drop")));
        let theme = &self.theme;
        if let Some((_, rect)) = target {
            painter.rect(rect, CornerRadius::ZERO, ui::with_alpha(theme.accent, 0.12), Stroke::new(1.0, theme.accent), StrokeKind::Inside);
        }
        if let Some(p) = pos {
            let galley = painter.layout_no_wrap(view.name().to_owned(), FontId::proportional(ui::BODY), theme.text);
            let label = Rect::from_min_size(p + vec2(14.0, 10.0), galley.size() + vec2(14.0, 8.0));
            painter.rect(label, CornerRadius::same(4), theme.raised, Stroke::new(1.0, theme.border), StrokeKind::Inside);
            painter.galley(label.min + vec2(7.0, 4.0), galley, theme.text);
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.dragging = None;
            if let Some((place, _)) = target
                && self.session.layout.move_view(view, place)
            {
                self.reveal(view);
            }
        }
    }
}
