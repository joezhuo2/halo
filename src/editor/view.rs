use super::*;

pub(super) fn links(text: &str) -> Vec<(usize, usize)> {
    let (mut out, mut from) = (vec![], 0);
    let (mut byte, mut column) = (0, 0);
    while let Some(at) = text[from..].find("http").map(|found| from + found) {
        let rest = &text[at..];
        let scheme = if rest.starts_with("https://") { 8 } else { 7 };
        let end = rest.find(|c: char| c.is_whitespace() || "\"'<>`()[]{}|\\^".contains(c)).unwrap_or(rest.len());
        let len = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']).len();
        if len > scheme && (scheme == 8 || rest.starts_with("http://")) {
            let start = column + text[byte..at].chars().count();
            (byte, column) = (at + len, start + text[at..at + len].chars().count());
            out.push((start, column));
        }
        from = at + len.max(4);
    }
    out
}

pub(super) fn line_links(ctx: &egui::Context, id: Id, text: &str, dir: Option<&Path>) -> Vec<Link> {
    let (key, want) = (id.with("line_links"), (text.to_owned(), dir.map(Path::to_path_buf)));
    if let Some((_, found)) =ctx.data(|d| d.get_temp::<((String, Option<PathBuf>), Vec<Link>)>(key)).filter(|cached| cached.0 == want) {
        return found;
    }
    let found = crate::terminal_links::find(text, dir, None, Path::is_file);
    ctx.data_mut(|d| d.insert_temp(key, (want, found.clone())));
    found
}

pub(super) fn visible_text(buf: &Document, line: usize) -> String {
    if buf.line_len(line) <= MAX_COLS {
        return buf.line_text(line);
    }
    let start = buf.line_start(line);
    buf.text_of(start, start + MAX_COLS)
}

pub(super) fn build_rows(buf: &Document, wrap: Option<usize>, folds: &[(usize, usize)], lens: &[(usize, usize)], pads: &[(usize, u32)]) -> Vec<u32> {
    let mut starts = Vec::with_capacity(buf.lines() + 1);
    let (mut at, mut f, mut l, mut hide_to) = (0u32, 0, 0, 0);
    let mut text = wrap.map(|cols| (cols, buf.rope.lines()));
    for line in 0..buf.lines() {
        let slice = text.as_mut().and_then(|(cols, lines)| Some((*cols, lines.next()?)));
        if let Ok(found) = pads.binary_search_by_key(&line, |p| p.0) {
            at += pads[found].1;
        }
        starts.push(at);
        while f < folds.len() && folds[f].0 < line {
            hide_to = hide_to.max(folds[f].1);
            f += 1;
        }
        while l < lens.len() && lens[l].0 < line {
            l += 1;
        }
        if line > 0 && line <= hide_to {
            continue;
        }
        at += (l < lens.len() && lens[l].0 == line) as u32 + 1;
        if let Some((cols, slice)) = slice.filter(|(cols, slice)| slice.len_bytes() * 4 > *cols) {
            buffer::wrap(slice.chars().filter(|c| *c != '\n').take(MAX_COLS), cols, |_| at += 1);
        }
    }
    starts.push(at + pads.iter().filter(|p| p.0 >= buf.lines()).map(|p| p.1).sum::<u32>());
    starts
}

pub(super) const HTTP_LENS: usize = usize::MAX - 1;
pub(super) const CELL_LENS: usize = usize::MAX - 2;

pub(super) fn lens_row(starts: &[u32], lens: &[(usize, usize)], line: usize) -> Option<usize> {
    let found = lens.binary_search_by_key(&line, |row| row.0).ok().map(|at| lens[at].1);
    found.filter(|_| starts[line + 1] > starts[line])
}

pub(super) fn locate_row(starts: &[u32], lens: &[(usize, usize)], row: usize) -> (usize, Option<usize>, usize) {
    let line = starts[..starts.len() - 1].partition_point(|start| *start as usize <= row).saturating_sub(1);
    match lens_row(starts, lens, line) {
        Some(found) if row == starts[line] as usize => (line, Some(found), 0),
        found => (line, None, row.saturating_sub(starts[line] as usize + found.is_some() as usize)),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn job(
    text: &str,
    range: std::ops::Range<usize>,
    spans: Option<&Spans>,
    font: &FontId,
    color: Color32,
    over: &[(usize, usize, Color32)],
    inserts: &[(usize, &str, Option<&TextFormat>)],
    hint: &TextFormat,
) -> LayoutJob {
    let spans = spans.filter(|s| !s.is_empty());
    if spans.is_none() && over.is_empty() && inserts.is_empty() {
        return LayoutJob::simple_singleline(text[range].to_owned(), font.clone(), color);
    }
    let mut cuts = vec![range.start, range.end];
    let mut base: Vec<(usize, Color32)> = vec![];
    let mut at = 0;
    for (len, c) in spans.into_iter().flat_map(|s| s.iter()) {
        at = (at + len).min(text.len());
        base.push((at, *c));
        cuts.push(at);
    }
    cuts.extend(over.iter().flat_map(|o| [o.0, o.1]));
    cuts.extend(inserts.iter().map(|i| i.0));
    cuts.retain(|cut| range.contains(cut) || *cut == range.end);
    cuts.retain(|cut| text.is_char_boundary(*cut));
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = LayoutJob::default();
    let swatch = TextFormat { color: Color32::TRANSPARENT, background: Color32::TRANSPARENT, ..hint.clone() };
    let format = |(_, label, own): (usize, &str, Option<&TextFormat>)| if label == decor::SWATCH { swatch.clone() } else { own.unwrap_or(hint).clone() };
    let (mut b, mut o, mut i) = (0, 0, 0);
    for pair in cuts.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        while i < inserts.len() && inserts[i].0 <= from {
            job.append(inserts[i].1, 0.0, format(inserts[i]));
            i += 1;
        }
        while b < base.len() && base[b].0 <= from {
            b += 1;
        }
        while o < over.len() && over[o].1 <= from {
            o += 1;
        }
        let shade = match over.get(o) {
            Some(found) if found.0 <= from => found.2,
            _ => base.get(b).map_or(color, |span| span.1),
        };
        let solid = Color32::from_rgb(shade.r(), shade.g(), shade.b());
        let look = match shade.a() {
            highlight::KEYWORD => TextFormat { background: ui::with_alpha(solid, 0.18), ..TextFormat::simple(font.clone(), solid) },
            highlight::STRUCK => TextFormat { strikethrough: Stroke::new(1.0, solid), ..TextFormat::simple(font.clone(), solid) },
            _ => TextFormat::simple(font.clone(), shade),
        };
        job.append(&text[from..to], 0.0, look);
    }
    for insert in &inserts[i..] {
        job.append(insert.1, 0.0, format(*insert));
    }
    job
}

pub(super) fn evict(buf: &Document, folds: &[(usize, usize)], sels: &mut Vec<Sel>) {
    for s in sels.iter_mut() {
        if let Some(fold) = hidden(folds, buf.line_of(s.head.min(buf.len()))) {
            *s = Sel::caret(buf.line_end(folds[fold].0));
        }
    }
    merge_sels(sels);
}

pub(super) fn grow(tab: &mut Tab, mut wider: Vec<Sel>) {
    if tab.grown.last().is_some_and(|step| !buffer::same(&step.1, &tab.sels)) {
        tab.grown.clear();
    }
    merge_sels(&mut wider);
    tab.grown.push((std::mem::replace(&mut tab.sels, wider.clone()), wider));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn settle(
    buf: &mut Document,
    hl: &mut Highlighter,
    lang: &mut Lang,
    lsp: &mut Lsp,
    folds: &mut Vec<(usize, usize)>,
    ranges: &mut folding::Cache,
) -> Option<(usize, isize)> {
    let line = buf.dirty_from.take()?;
    hl.invalidate(line);
    let hints = lang.moved_hints(buf);
    let delta = lang.edited(line, buf.lines());
    if let Some(hints) = hints {
        (lang.hints, lang.hints_at) = (hints, buf.version);
    }
    if delta != 0 {
        ranges.0 = None;
    }
    let ranges = folding::cached(buf, lang, ranges);
    folds.retain_mut(|f| {
        let touched = f.0 <= line && line <= f.1;
        if f.0 > line {
            *f = ((f.0 as isize + delta).max(0) as usize, (f.1 as isize + delta).max(0) as usize);
        }
        !touched && ranges.binary_search_by_key(&f.0, |r| r.0).is_ok_and(|at| ranges[at].1 == f.1)
    });
    if let Some(path) = &buf.path {
        lsp.shift_diagnostics(path, line, delta);
    }
    Some((line, delta))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_event(
    buf: &mut Document,
    tab: &mut Tab,
    event: &Event,
    settings: &Settings,
    page: usize,
    wrap: Option<usize>,
    folds: &[(usize, usize)],
) -> bool {
    let (spaces, size, unit) = indent_unit(buf, settings);
    let sels = &mut tab.sels;
    let typing = matches!(event, Event::Text(_) | Event::Paste(_) | Event::Key { key: Key::Tab | Key::Delete, pressed: true, .. });
    if typing {
        buf.fill_virtual(sels, (!spaces).then_some(size));
    }
    if let Event::Key { key: Key::Backspace, pressed: true, .. } = event
        && sels.iter().any(|s| s.virt > 0)
    {
        sels.iter_mut().for_each(|s| s.virt = s.virt.saturating_sub(1));
        return true;
    }
    match event {
        Event::Text(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => {
                    let pairs = if matches!(c, '"' | '\'' | '`') { settings.auto_close_quotes } else { settings.auto_close };
                    buf.type_char(sels, c, pairs, settings.auto_surround)
                }
                _ => buf.insert_text(sels, text),
            };
        }
        Event::Cut => { buf.cut(sels); }
        Event::Paste(text) => {
            buf.insert_text(sels, &text.replace("\r\n", "\n").replace('\r', "\n"));
        }
        Event::Key { key, pressed: true, modifiers, .. } => {
            let (extend, word) = (modifiers.shift, modifiers.command);
            let motion = match key {
                Key::ArrowLeft => Some(if word { Motion::WordLeft } else { Motion::Left }),
                Key::ArrowRight => Some(if word { Motion::WordRight } else { Motion::Right }),
                Key::ArrowUp => Some(Motion::Up),
                Key::ArrowDown => Some(Motion::Down),
                Key::Home => Some(if word { Motion::DocStart } else { Motion::Home }),
                Key::End => Some(if word { Motion::DocEnd } else { Motion::End }),
                Key::PageUp => Some(Motion::PageUp(page)),
                Key::PageDown => Some(Motion::PageDown(page)),
                _ => None,
            };
            if let Some(motion) = motion {
                match motion {
                    Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_) if wrap.is_some() || !folds.is_empty() => {
                        let count = if matches!(motion, Motion::Up | Motion::Down) { 1 } else { page };
                        buf.move_rows(sels, matches!(motion, Motion::Down | Motion::PageDown(_)), count, extend, wrap, folds);
                    }
                    _ => buf.move_sels(sels, motion, extend),
                }
                return true;
            }
            match key {
                Key::Enter => buf.newline(sels, &unit, &settings.auto_indent),
                Key::Tab if modifiers.shift => buf.outdent(sels, size),
                Key::Tab => buf.tab(sels, size, spaces),
                Key::Backspace => buf.backspace(sels, word, settings.auto_close),
                Key::Delete => buf.delete(sels, word),
                Key::Escape => {
                    let first = sels[0];
                    *sels = vec![Sel::caret(first.head)];
                    true
                }
                _ => return false,
            };
        }
        _ => return false,
    }
    true
}

impl Editors {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn view(
        &mut self,
        ui: &mut Ui,
        g: usize,
        body: Rect,
        theme: &Theme,
        settings: &Settings,
        git: &Git,
        pending: &mut Vec<Command>,
        doc: &mut Doc,
        tab: &mut Tab,
    ) {
        let zoomed;
        let mut settings = settings.of(doc.buf.path.as_deref());
        let zoom = self.groups[g].zoom;
        if zoom != 0 {
            zoomed = Settings { font_size: settings.font_size * 1.1f32.powi(zoom), ..settings.clone() };
            settings = &zoomed;
        }
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        let doc_id = tab.doc;
        let id = Id::new(("editor_view", g, doc_id));
        let is_active = g == self.active;
        let font = FontId::monospace(settings.font_size);
        let (glyph_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let style = typography::FontStyle::new(settings, glyph_w);
        let char_w = glyph_w + style.spacing;
        let line_h = prefs::line_height(settings.line_height, row_h, settings.font_size);
        doc.refresh_cells();
        let peers = doc.share.map(|m| self.peers.iter().filter(|p| p.doc == m.doc).map(|p| (theme.mark_styles[p.color % theme.mark_styles.len()], p.name.clone(), p.sels.clone())).collect::<Vec<_>>()).unwrap_or_default();
        let Doc { buf, hl, max_cols, lang, folds, ranges, depths, secret_lines, search_sources, syntax, cells, .. } = doc;
        syntax.forget_stale(buf.version);
        if !settings.smooth_scrolling {
            ui.style_mut().scroll_animation = egui::style::ScrollAnimation::none();
        }
        if settings.mouse_wheel_zoom && ui.rect_contains_pointer(body) {
            let zoom = ui.input(|i| i.zoom_delta());
            if zoom != 1.0 {
                ctx.set_zoom_factor((ctx.zoom_factor() * zoom).clamp(0.5, 3.0));
            }
        }
        if let (Some((line, delta)), Some(path)) = (settle(buf, hl, lang, &mut self.lsp, folds, ranges), &buf.path) {
            self.profile.shift(path, line, delta, buf);
            self.bookmarks.shift(path, line, delta);
            self.tests.edited(path, line, delta);
        }
        self.marks.follow(doc_id, buf);
        buf.clamp(&mut tab.sels);
        let mut shown = tab.diff.take();
        let mut merging = tab.merge.take();
        let diffed = shown.is_some() || merging.is_some();

        ui.painter().rect_filled(body, CornerRadius::ZERO, theme.bg);
        let minimap_w = if shown.is_some() { diff_view::RULER } else if settings.minimap && !crate::a11y::optimized() && !diffed && !buf.large && body.width() > 420.0 { 78.0 } else { 0.0 };
        let left_map = settings.minimap_side == "left" && shown.is_none() && !diffed;
        let text_rect = match left_map {
            true => Rect::from_min_max(pos2(body.left() + minimap_w, body.top()), body.max),
            false => Rect::from_min_max(body.min, pos2(body.right() - minimap_w, body.bottom())),
        };
        let gutter_of = |lines: usize| (lines.to_string().len().max(3) as f32 + 5.0) * glyph_w + 6.0;
        let fits = (((text_rect.width() - gutter_of(buf.lines()) - 16.0) / char_w) as usize).max(20);
        let wrap_cols = prefs::wrap_columns(if crate::a11y::optimized() { "off" } else { &settings.word_wrap }, settings.word_wrap_column, fits).filter(|_| !diffed && !buf.large);
        buf.virtual_space = settings.virtual_space && wrap_cols.is_none() && !diffed;

        if self.want_focus && is_active && self.goto.is_none() {
            ui.memory_mut(|m| m.request_focus(id));
            self.want_focus = false;
        }
        let has_focus = ui.memory(|m| m.has_focus(id)) && self.grid.os_focus;
        let (mut typed_move, mut composing) = (false, String::new());
        if has_focus {
            self.focused = true;
            self.active = g;
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, EventFilter { tab: !crate::a11y::tab_moves_focus(), horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
            let keys = command::context();
            for binding in command::bindings().iter().filter(|b| b.scope == Scope::Editor && b.chord.is_none() && b.active(&keys)) {
                if ui.input_mut(|i| command::consume(i, &binding.shortcut)) {
                    pending.push(binding.command.clone());
                }
            }
            let page = ((text_rect.height() / line_h) as usize).saturating_sub(2).max(1);
            let mut events = ui.input(|i| i.events.clone());
            composing = ui::compose(&ctx, id, &mut events);
            events.retain(|e| !crate::a11y::tab_moves_focus() || !matches!(e, Event::Key { key: Key::Tab, .. }));
            if let Some(jump) = self.jump.as_mut().filter(|j| j.0 == doc_id) {
                let cancel = events.iter().any(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true, .. }));
                jump.1.extend(events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.to_lowercase()) } else { None }));
                match jump::pick(&jump.1, &jump.2) {
                    jump::Pick::Wait if !cancel => {}
                    jump::Pick::Go(pos) => {
                        tab.sels = vec![Sel::caret(pos)];
                        self.jump = None;
                    }
                    _ => self.jump = None,
                }
                events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_)));
            }
            let unit = indent_unit(buf, settings).2;
            self.intel.unit = unit.clone();
            self.popup_keys(&mut events, doc_id, buf, tab);
            self.ai_keys(&mut events, doc_id, buf, tab);
            self.peek_escape(&mut events, doc_id);
            if settings.vim && !diffed {
                self.vim.place(doc_id, ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt));
                let out = self.vim.keys(&mut events, buf, syntax, &mut tab.sels, &unit, settings.tab_size);
                pending.extend(out.cmds);
                if let Some(text) = out.copy {
                    ctx.copy_text(text);
                }
                if out.paste {
                    ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                }
                if out.moved {
                    self.last_input = now;
                    tab.reveal = self.vim.reveal(&tab.sels);
                }
            }
            let release = |e: &Event| matches!(e, Event::Key { key: Key::V, pressed: false, modifiers, .. } if modifiers.matches_exact(egui::Modifiers::COMMAND));
            if hl.language == "Markdown" && !diffed && !buf.read_only && events.iter().any(release) {
                md_insert::paste_image(buf, &mut tab.sels);
                tab.reveal = tab.sels.last().map(|s| s.head);
            }
            let (mut typed, mut pasted, mut entered) = (None, None, false);
            self.escaped |= (!settings.vim || diffed) && !self.find.open && self.intel.picker.is_none() && tab.snippet.is_none() && tab.sels.len() == 1 && tab.sels[0].is_empty()
                && events.iter().any(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true, modifiers, .. } if modifiers.is_none()));
            for event in &events {
                if search_editor::enter_reruns(buf, &tab.sels, event) {
                    pending.push(Command::RerunSearchEditorSearch);
                    continue;
                }
                let from = tab.sels.first().map_or(0, |s| s.start());
                if matches!(event, Event::Copy | Event::Cut) {
                    clipboard::copy(&ctx, buf, &tab.sels, hl, lang, theme, settings);
                    if matches!(event, Event::Copy) { continue; }
                }
                let md = hl.language == "Markdown" && !diffed && !buf.read_only;
                let stepped = match event {
                    Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => {
                        snippet::step(&mut tab.snippet, &mut tab.sels, !modifiers.shift) || (!modifiers.shift && emmet_expand(buf, tab, &unit, true))
                            || (md && markdown_edit::tab(buf, &mut tab.sels, modifiers.shift, &unit, settings.markdown_list_continuation))
                    }
                    Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if md && modifiers.is_none() && settings.markdown_list_continuation => markdown_edit::enter(buf, &mut tab.sels),
                    Event::Key { key: Key::Escape, pressed: true, .. } => tab.snippet.take().is_some() && false,
                    _ => false,
                };
                let spread =tab.link.spread(buf, &tab.sels, event).filter(|_| settings.linked_editing && !diffed);
                let before = buf.len();
                if let Some((sels, _)) = &spread {
                    tab.sels = sels.clone();
                }
                let handled = stepped || handle_event(buf, tab, event, settings, page, wrap_cols, if diffed { &[] } else { &folds[..] });
                if let Some((_, at)) = spread {
                    tab.link.follow(buf, &mut tab.sels, at, before);
                }
                if handled {
                    typed_move = matches!(event, Event::Text(_) | Event::Paste(_));
                    snippet::track(&mut tab.snippet, buf.len(), &tab.sels);
                    self.last_input = now;
                    tab.reveal = tab.sels.last().map(|s| s.head);
                    match event {
                        Event::Text(text) if tab.sels.len() == 1 => typed = text.chars().next().filter(|_| text.chars().count() == 1),
                        Event::Paste(_) if tab.sels.len() == 1 => pasted = Some((from, tab.sels[0].head)),
                        Event::Key { key: Key::Enter, .. } => entered = tab.sels.len() == 1,
                        _ => {}
                    }
                }
            }
            if let (Some((line, delta)), Some(path)) = (settle(buf, hl, lang, &mut self.lsp, folds, ranges), &buf.path) {
                self.profile.shift(path, line, delta, buf);
                self.bookmarks.shift(path, line, delta);
            self.tests.edited(path, line, delta);
            }
            self.marks.follow(doc_id, buf);
            intel::sync(&mut self.lsp, buf, lang, &ctx);
            if let Some(c) = typed {
                let prose = matches!(hl.language.as_str(), "Plain Text" | "Markdown");
                self.typed(c, doc_id, buf, lang, tab, prose, &ctx);
            }
            if let Some(c) = typed.or(entered.then_some('\n')).filter(|_| settings.format_on_type) {
                self.format_on_type(c, doc_id, buf, lang, tab.sels[0].head, settings, &ctx);
            }
            if let Some(head) = tab.link.stale(buf, &tab.sels).filter(|_| settings.linked_editing && !diffed) {
                self.ask_linked(doc_id, buf, lang, tab, head, &ctx);
            }
            if let Some((from, to)) = pasted.filter(|_| settings.format_on_paste) {
                self.format_range(doc_id, buf, lang, from, to, settings, &ctx);
            }
        }
        let vim_block = settings.vim && !diffed && self.vim.mode != vim::Mode::Insert;
        let find_open = self.find.open && is_active;
        if find_open {
            self.refresh_matches(doc_id, buf, tab);
        }
        folds.retain(|f| !tab.sels.iter().any(|s| (f.0 + 1..=f.1).contains(&buf.line_of(s.head))));
        tab.preview &= !buf.is_dirty();

        let total = buf.lines();
        if max_cols.0 != buf.version {
            *max_cols = (buf.version, buf.widest(max_cols.0, max_cols.1).min(MAX_COLS));
        }
        let search = search_editor::Marks::of(buf);
        if settings.hide_secrets && search.is_some() { search_sources.update(buf); }
        // shortcut: nesting counts brackets in strings and comments too, upgrade to syntax scopes if the colors drift
        let colored = settings.bracket_colors && buf.rope.len_bytes() < 1_000_000 && search.is_none();
        if colored && depths.0 != buf.version {
            buf.nest(depths.0, &mut depths.1);
            depths.0 = buf.version;
        }
        let depths: &[u32] = if colored { &depths.1 } else { &[] };
        let hex = |rgb: u32| Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let brackets = if theme.dark { [0xFFD700, 0xDA70D6, 0x179FFF] } else { [0x0431FA, 0x319331, 0x7B3814] }.map(hex);
        let lead_cols = |buf: &Document, line: usize| {
            let lead = buf.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t');
            lead.fold(0, |width, c| width + if c == '\t' { 4 } else { 1 })
        };
        let head = tab.sels[0].head;
        if tab.pair.0 != (buf.version, head) {
            tab.pair = ((buf.version, head), buf.enclosing(head, head));
        }
        let pair_lines = tab.pair.1.map(|(open, close)| (buf.line_of(open), buf.line_of(close))).filter(|(open, close)| close > open);
        let active_guide = pair_lines.map(|(open, close)| (open, close, lead_cols(buf, open)));
        let guide_step = match indent_unit(buf, settings) {
            (true, size, _) => size.max(1),
            _ => 4,
        };
        let stuck = tab.stuck;
        let mut lens_rows: Vec<(usize, usize)> = match settings.code_lens && !crate::a11y::optimized() && lang.attached && !diffed {
            true => {
                let own = lang.lens.iter().enumerate().map(|(index, lens)| (lens.symbol.line.min(total - 1), index));
                own.chain(lang.code_lens.iter().map(|lens| (lens.0.line.min(total - 1), usize::MAX))).collect()
            }
            false => vec![],
        };
        if !diffed && buf.path.as_deref().is_some_and(crate::http_client::is_http) {
            lens_rows.extend(crate::http_client::request_lines(&buf.rope.to_string()).into_iter().filter(|l| *l < total).map(|l| (l, HTTP_LENS)));
        }
        if !diffed && cells.0 == buf.version {
            lens_rows.extend(cells.1.iter().filter(|l| **l < total).map(|l| (*l, CELL_LENS)));
        }
        lens_rows.sort_unstable();
        lens_rows.dedup_by_key(|row| row.0);
        let mut pads = match (&shown, merging.as_mut()) {
            (Some(d), _) => d.pads(),
            (None, Some(m)) => {
                m.sync(buf);
                m.pads.clone()
            }
            _ => vec![],
        };
        let diff_folds = shown.as_ref().map_or(vec![], |d| d.hidden(total));
        let row_folds: &[(usize, usize)] = if shown.is_some() { &diff_folds } else if diffed { &[] } else { folds };
        let fixed = ((text_rect.height() * 0.4 / line_h) as u32).clamp(4, 18);
        let peek_line = self.peek_line(g, doc_id, buf);
        let change = if diffed || peek_line.is_some() { None } else { self.change_anchor(doc_id, buf, g) };
        let zone = match (peek_line, change) {
            (Some(line), _) => Some((line, fixed, usize::MAX)),
            (None, Some((line, lines, index))) => Some((line, (lines as u32 + 3).min(fixed), index)),
            _ => None,
        };
        let zone = zone.filter(|z| z.0 < total && hidden(row_folds, z.0).is_none());
        if let Some((line, size, _)) = zone {
            match pads.binary_search_by_key(&(line + 1), |p| p.0) {
                Ok(at) => pads[at].1 += size,
                Err(at) => pads.insert(at, (line + 1, size)),
            }
        }
        let ai = if is_active && !diffed { self.ai.shown(doc_id, buf, &tab.sels) } else { None };
        ai_inline::pad(&mut pads, ai.as_ref());
        if !diffed {
            self.chat_pads(doc_id, buf, &mut pads);
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (wrap_cols.map(|cols| (cols, buf.version)), total, row_folds, &lens_rows, &pads).hash(&mut hasher);
        if tab.rows.0 != hasher.finish() || tab.rows.1.len() != total + 1 {
            tab.rows = (hasher.finish(), build_rows(buf, wrap_cols, row_folds, &lens_rows, &pads));
        }
        let starts = std::mem::take(&mut tab.rows.1);
        let rows = starts[total] as usize;
        let lens_at = |line: usize| lens_row(&starts, &lens_rows, line);
        let top_of = |line: usize| starts[line] as usize + lens_at(line).is_some() as usize;
        let locate = |row: usize| locate_row(&starts, &lens_rows, row);
        let gutter_w = gutter_of(total) + shown.as_ref().map_or(0.0, |d| diff_view::old_gutter(d, total, glyph_w));
        let spare = if lang.hints.is_empty() { 10.0 } else { 40.0 };
        let wide = if wrap_cols.is_some() { 0.0 } else { gutter_w + (max_cols.1 as f32 + spare) * char_w };
        let beyond = if settings.scroll_beyond_last_line { (text_rect.height() * 0.5).max(line_h) } else { line_h };
        let content = vec2(wide, rows as f32 * line_h + beyond);
        let idle = now - self.last_input;
        let blinking = if ctx.input(|i| i.focused) { crate::a11y::blinking(&settings.cursor_blinking) } else { "solid" };
        let caret_alpha = if has_focus { prefs::caret_alpha(blinking, idle) } else { 0.35 };
        if has_focus && let Some(wait) = prefs::caret_wait(blinking, idle) {
            ctx.request_repaint_after(wait);
        }

        let matches: &[(usize, usize)] = if find_open { &self.find.matches } else { &[] };
        let scope = self.find.scope.filter(|_| find_open);
        let path = buf.path.clone();
        let problems = match &path {
            Some(path) if settings.diagnostics => self.lsp.diagnostics(path),
            _ => &[],
        };
        let hover_word = self.intel.hover.as_ref().filter(|h| h.doc == doc_id && h.group == g).map(|h| h.word);
        let marks = path.as_deref().map(|p| (self.marks.of(p).to_vec(), self.marks.stopped_lines(p), self.marks.live));
        let list = match &path {
            Some(p) => self.style_marks.get(p).map(Vec::as_slice).unwrap_or_default(),
            None => &doc.transient_marks,
        };
        let styled = doc.style_cache.get(buf, list, &settings.word_separators, &ctx);
        let bookmarked = path.as_deref().map(|p| self.bookmarks.lines(p)).unwrap_or_default();
        let stopped = path.as_deref().and_then(|p| self.marks.stopped_line(p));
        let heat = self.profile.lines(path.as_deref(), buf).to_vec();
        let band = self.marks.band.as_ref().filter(|b| path.is_none() && buf.read_only && b.0 == buf.title).map(|b| b.1);
        let (linking, paired, mut linked_over) = (self.asm.on, std::mem::take(&mut self.asm.now), None);
        let (mut bp_action, bp_w) = (None, glyph_w * 2.2 + 2.0);
        let (test_marks, mut test_click) = (path.as_deref().and_then(|p| self.tests.of(p)).cloned(), None);
        let test_at = |line: usize| test_marks.as_ref()?.tests.iter().find(|t| t.0 == line && !marks.as_ref().is_some_and(|m| m.0.iter().any(|b| b.line == line)));
        let hint_format = TextFormat {
            font_id: FontId::monospace((settings.font_size * 0.9).round()),
            color: theme.text_dim,
            background: ui::mix(theme.bg, theme.hover, 0.6),
            valign: Align::Center,
            ..Default::default()
        };
        let ghost_format = ai_inline::ghost_format(&font, theme);
        let lens_font = FontId::proportional((settings.font_size * 0.88).round());
        let (builtin, swatch_s) = (decor::builtin(path.as_deref()), (settings.font_size * 0.7).round());
        let unicode = (settings.unicode_invisible, settings.unicode_ambiguous && !decor::prose(path.as_deref()));
        let pick_caret = is_active && std::mem::take(&mut self.intel.pick_caret);
        let mut picked = None;
        let offered = path.as_deref().filter(|_| !lang.code_lens.is_empty()).map_or(serde_json::Value::Null, |p| self.lsp.provider(p, "executeCommandProvider"));
        let cursor_at = (buf.version, buf.line_of(tab.sels[0].head));
        let bulb_line = lang.bulb.as_ref().filter(|_| settings.lightbulb && is_active && lang.bulb_at == Some(cursor_at)).map(|bulb| (cursor_at.1, bulb.0));
        let mut bulb_click = false;
        let (mut activated, mut touched, mut pressed_text) = (false, false, false);
        let (mut caret_at, mut hover_at, mut zone_y, mut over_word, mut lens_open) = (None, None, None, None, None);
        let (mut over_problem, mut ctrl_span, mut over_spell) = (None, None, None);
        let spelling = settings.spell_check && !buf.large && !diffed;
        let spell_plain = spell::plain(&hl.language, buf.path.as_deref());
        let mut toggle_fold = None;
        let folded: &[(usize, usize)] = if shown.is_some() { &diff_folds } else if diffed { &[] } else { folds };
        if has_focus {
            let at = (doc_id, buf.line_of(tab.sels.first().map_or(0, |s| s.head)), buf.version);
            crate::sound::cursor(settings, at, problems, marks.as_ref().map_or(&[], |m| &m.0), folded);
        }
        let ranges: &[lsp::FoldRange] = if diffed { &[] } else { folding::cached(buf, lang, ranges) };
        let opens = |line: usize| ranges.binary_search_by_key(&line, |r| r.0).ok();
        let changes = path.as_deref().filter(|_| !diffed && !buf.large).and_then(|p| git.line_changes(p, &buf.rope));
        let mut change_click = None;
        let mut visible = (0, 0);
        let jumping = self.jump.as_ref().filter(|j| j.0 == doc_id && is_active).map(|j| j.1.clone());
        let mut jump_targets = vec![];
        let mut area = ScrollArea::both().id_salt(id.with("scroll")).auto_shrink(false);
        let (version, anchor, row, offset) = tab.anchor;
        if let Some(pos) = buf.mapped(version, anchor).filter(|_| version != buf.version && offset > 0.0 && tab.set_scroll.is_none())
            && starts[buf.line_of(pos)] != row
        {
            tab.set_scroll = Some(offset + (starts[buf.line_of(pos)] as f32 - row as f32) * line_h);
        }
        let lens_lines: Vec<usize> = lens_rows.iter().map(|row| row.0).collect();
        if version == buf.version && tab.lens_lines != lens_lines && (offset > 0.0 || buf.edited.is_some()) && tab.set_scroll.is_none() {
            let caret = buf.line_of(head);
            let seen = (offset..offset + text_rect.height()).contains(&(top_of(caret) as f32 * line_h));
            let line = if seen { caret } else { buf.line_of(anchor) };
            let above = |lines: &[usize]| lines.iter().filter(|l| **l <= line && starts.get(**l + 1) > starts.get(**l)).count() as f32;
            tab.set_scroll = Some(offset + (above(&lens_lines) - above(&tab.lens_lines)) * line_h);
        }
        tab.lens_lines = lens_lines;
        if let Some(y) = tab.set_scroll.take() {
            area = area.vertical_scroll_offset(y.max(0.0));
        }
        if let Some((line, size, _)) = zone
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let top = text_rect.top() - tab.anchor.3 + (starts[line + 1] - size) as f32 * line_h;
            if text_rect.contains(pos) && (top..top + size as f32 * line_h).contains(&pos.y) {
                area = area.scroll_source(ScrollSource { mouse_wheel: false, ..Default::default() });
            }
        }
        let dropping = hl.language == "Markdown" && !diffed && !buf.read_only && ctx.input(|i| !i.raw.dropped_files.is_empty());
        let drop_pos = dropping.then(|| md_insert::drop_pos(&ctx)).flatten().filter(|p| text_rect.contains(*p));
        let mut drop_at = None;
        let secret = settings.hide_secrets.then(|| path.as_deref().and_then(crate::secrets::kind).or(doc.virtual_secret).or_else(|| shown.as_ref()?.secret())).flatten();
        if crate::secrets::contextual(secret) && secret_lines.as_ref().is_none_or(|p| (p.0, p.1) != (buf.version, secret)) {
            *secret_lines = Some((buf.version, secret, crate::secrets::line_states(secret, buf.rope.lines().map(|line| line.to_string()))));
        }
        let protected = |buf: &Document, line: usize, sels: &[Sel]| {
            let (start, end) = (buf.line_start(line), buf.line_end(line));
            !sels.iter().any(|s| s.start() <= end && s.end() >= start)
        };
        let masked = |buf: &Document, line: usize, sels: &[Sel]| -> Option<String> {
            if !settings.hide_secrets || (secret.is_none() && search.is_none()) || !protected(buf, line, sels) { return None }
            if let Some(search) = &search { return search.masked(buf, line, search_sources) }
            let kind = secret?;
            let text = buf.line_text(line);
            let inside = secret_lines.as_ref().and_then(|p| p.2.get(line)).copied().unwrap_or(false);
            match crate::secrets::mask(Some(kind), &text, inside) {
                std::borrow::Cow::Owned(mask) => Some(mask),
                _ => None,
            }
        };
        let buf_ref: &Document = buf;
        let lang_ref: &Lang = lang;
        let mut drawn = std::mem::take(&mut tab.drawn);
        drawn.begin(ctx.fonts_mut(|f| f.layout_no_wrap("m".into(), font.clone(), theme.text)));
        let drawn = std::cell::RefCell::new(drawn);
        let look = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (&font, theme.text, theme.text_dim, hint_format.background, brackets, theme.semantic).hash(&mut hasher);
            (theme.syntax.string, theme.syntax.comment, theme.syntax.type_name, theme.syntax.function, theme.syntax.constant).hash(&mut hasher);
            (settings.font_ligatures, style.spacing.to_bits(), wrap_cols, settings.semantic_highlighting, settings.color_decorators, builtin, unicode).hash(&mut hasher);
            (settings.inlay_hints && !crate::a11y::optimized()).hash(&mut hasher);
            hasher.finish()
        };
        let out = ui
            .scope_builder(UiBuilder::new().max_rect(text_rect), |ui| {
                area.show_viewport(ui, |ui, viewport| {
                    let (content_rect, _) = ui.allocate_exact_size(vec2(content.x.max(viewport.width()), content.y), Sense::hover());
                    let origin = content_rect.min;
                    let clip = ui.clip_rect();
                    let resp = ui.interact(clip, id, Sense::click_and_drag());
                    let caret = tab.sels.last().map_or((0, 0), |s| (s.anchor, s.head));
                    let said = shown.as_ref().map(|d| diff_view::caret_prefix(d, buf_ref.line_of(caret.1))).or_else(|| merging.as_ref().map(|m| merge_view::caret_prefix(m, buf_ref.line_of(caret.1))));
                    crate::a11y::text_node(ui, id, &buf_ref.title, &buf_ref.rope, caret, said.unwrap_or_default());
                    let text_x = origin.x + gutter_w;
                    let row_at = |y: f32| locate((((y - origin.y) / line_h).floor().max(0.0) as usize).min(rows - 1));
                    let first = row_at(origin.y + viewport.min.y).0;
                    let last = (row_at(origin.y + viewport.max.y + line_h).0 + 1).min(total);
                    visible = (first, last);
                    if jumping.is_some() {
                        let shown = (first..last).filter(|line| starts[line + 1] > starts[*line]);
                        let words = shown.flat_map(|line| jump::words(&buf_ref.line_text(line)).into_iter().map(move |c| (line, c)));
                        jump_targets = words.map(|(line, c)| buf_ref.line_start(line) + c).take(jump::MAX).collect();
                    }
                    hl.set_spell(spelling);
                    if !hl.ensure(&buf_ref.rope, first..last, theme, Duration::from_millis(8)) {
                        ui.ctx().request_repaint();
                    }
                    let hl: &Highlighter = hl;
                    if spelling {
                        doc.spell.ensure(buf_ref, hl, first..last, spell_plain);
                    }
                    let elastic = (settings.elastic_tabstops && wrap_cols.is_none()).then(|| {
                        let measure = |s: &str| ui.painter().layout_job(style.apply(LayoutJob::simple_singleline(s.into(), font.clone(), theme.text))).size().x;
                        let has = |l: usize| !elastic::cells(&visible_text(buf_ref, l)).1.is_empty();
                        let (mut a, mut b) = (first, last);
                        // shortcut: blocks are scanned at most 200 lines past the view, so a longer block may align differently while scrolling.
                        while a > 0 && first - a < 200 && has(a - 1) { a -= 1; }
                        while b < total && b - last < 200 && has(b) { b += 1; }
                        let lines: Vec<(usize, Vec<f32>)> = (a..b).map(|l| {
                            let text = visible_text(buf_ref, l);
                            let (indent, cells) = elastic::cells(&text);
                            (indent, cells.into_iter().map(measure).collect())
                        }).collect();
                        (a, elastic::pads(&lines, measure("	")))
                    });
                    let initial_sels = if secret.is_some() || search.is_some() { tab.sels.clone() } else { vec![] };
                    let row_key = |line: usize| -> Option<u64> {
                        if secret.is_some() || search.is_some() || elastic.is_some() || ai.as_ref().is_some_and(|s| s.line == line) {
                            return None;
                        }
                        let from = lang_ref.hints.partition_point(|h| h.line < line);
                        let hints: Vec<_> = lang_ref.hints[from..].iter().take_while(|h| h.line == line).map(|h| (h.col, &h.label)).collect();
                        let (text, spans, tokens) = (buf_ref.rope.line(line), hl.get(line), lang_ref.tokens.get(&line));
                        Some(egui::epaint::util::hash((look, line == 0, text, depths.get(line), spans, tokens, hints, decor::stamp(line, lang_ref))))
                    };
                    let make = |painter: &egui::Painter, line: usize, sels: &[Sel]| -> Row {
                        let text = visible_text(buf_ref, line);
                        let links = if buf_ref.line_len(line) >= 10 { links(&text) } else { vec![] };
                        if let Some(mask) = masked(buf_ref, line, sels) {
                            let len = text.chars().count();
                            let mut cuts = vec![0];
                            if let Some(cols) = wrap_cols { buffer::wrap(text.chars(), cols, |at| cuts.push(at)); }
                            let mut chars = mask.chars();
                            let pieces = cuts.iter().enumerate().map(|(i, &start)| {
                                let end = cuts.get(i + 1).copied().unwrap_or(len);
                                let shown = chars.by_ref().take(end - start).collect();
                                let galley = painter.layout_job(style.apply(LayoutJob::simple_singleline(shown, font.clone(), theme.text)));
                                Piece { start, galley, hints: vec![] }
                            }).collect();
                            return Row { len, pieces, swatches: vec![], odd: vec![], links };
                        }
                        let mut over = lang_ref.tokens.get(&line).filter(|_| settings.semantic_highlighting)
                            .map(|tokens| intel::semantic_colors(&text, tokens, theme)).unwrap_or_default();
                        if let Some(mut depth) = depths.get(line).copied() {
                            let spans = hl.get(line).map(|spans| spans.as_slice()).unwrap_or_default();
                            let (mut index, mut end) = (0, 0);
                            for (at, c) in text.char_indices().filter(|c| "([{)]}".contains(c.1)) {
                                let open = "([{".contains(c);
                                depth = if open { depth } else { depth.saturating_sub(1) };
                                let shade = brackets[depth as usize % 3];
                                depth += open as u32;
                                while index < spans.len() && end + spans[index].0 <= at {
                                    end += spans[index].0;
                                    index += 1;
                                }
                                let syntax = spans.get(index).map(|span| span.1);
                                if syntax != Some(theme.syntax.string) && syntax != Some(theme.syntax.comment) {
                                    over.push((at, at + 1, shade));
                                }
                            }
                            over.sort_unstable_by_key(|o| o.0);
                            over.dedup_by(|next, kept| next.0 < kept.1);
                        }
                        over.extend(search.as_ref().and_then(|s| s.color(&text, line, theme)));
                        let (mut inserts, mut hints) = (vec![], vec![]);
                        let swatches = if settings.color_decorators { decor::swatches(&text, line, lang_ref, builtin) } else { vec![] };
                        for s in &swatches {
                            inserts.push((text.char_indices().nth(s.0).map_or(text.len(), |c| c.0), decor::SWATCH, None));
                            hints.push((s.0, decor::SWATCH.len()));
                        }
                        let ghost = ai.as_ref().filter(|s| s.line == line && !s.first.is_empty());
                        if let Some(s) = ghost {
                            inserts.push((text.char_indices().nth(s.col).map_or(text.len(), |c| c.0), s.first.as_str(), Some(&ghost_format)));
                            hints.push((s.col, s.first.chars().count()));
                        }
                        let from = lang_ref.hints.partition_point(|h| h.line < line);
                        for hint in lang_ref.hints[from..].iter().take_while(|h| h.line == line && settings.inlay_hints && !crate::a11y::optimized()) {
                            let col = lsp::utf16_to_char(text.chars(), hint.col);
                            inserts.push((text.char_indices().nth(col).map_or(text.len(), |c| c.0), hint.label.as_str(), None));
                            hints.push((col, hint.label.chars().count()));
                        }
                        inserts.sort_by_key(|i| i.0);
                        hints.sort_by_key(|h| h.0);
                        let odd = if unicode.0 || unicode.1 { decor::flags(&text, unicode.0, unicode.1, line == 0) } else { vec![] };
                        let len = text.chars().count();
                        let mut cuts = vec![0];
                        if let Some(cols) = wrap_cols {
                            buffer::wrap(text.chars(), cols, |at| cuts.push(at));
                        }
                        let byte = |col: usize| if col >= len { text.len() } else { text.char_indices().nth(col).map_or(text.len(), |c| c.0) };
                        let pieces = (0..cuts.len())
                            .map(|i| {
                                let (start, end, last) = (cuts[i], cuts.get(i + 1).copied().unwrap_or(len), i + 1 == cuts.len());
                                let span = byte(start)..byte(end);
                                let within: Vec<(usize, &str, Option<&TextFormat>)> = inserts.iter().filter(|x| x.0 >= span.start && (x.0 < span.end || last)).copied().collect();
                                let hints = hints.iter().filter(|h| h.0 >= start && (h.0 < end || last)).map(|h| (h.0 - start, h.1)).collect();
                                let mut laid = style.apply(job(&text, span, hl.get(line), &font, theme.text, &over, &within, &hint_format));
                                if let Some(pads) = elastic.as_ref().and_then(|(a, pads)| pads.get(line.checked_sub(*a)?)).filter(|p| !p.is_empty()) {
                                    laid = elastic::apply(laid, pads);
                                }
                                let galley = painter.layout_job(laid);
                                Piece { start, galley, hints }
                            })
                            .collect();
                        Row { len, pieces, swatches, odd, links }
                    };
                    let layout = |painter: &egui::Painter, line: usize, sels: &[Sel]| -> Arc<Row> {
                        let Some(key) = row_key(line) else { return Arc::new(make(painter, line, sels)) };
                        if let Some(row) = drawn.borrow_mut().get(key) {
                            return row;
                        }
                        let row = Arc::new(make(painter, line, sels));
                        drawn.borrow_mut().keep(key, &row);
                        row
                    };
                    let hit = |painter: &egui::Painter, pos: Pos2| -> usize {
                        let (line, lens, piece) = row_at(pos.y);
                        if lens.is_some() {
                            return buf_ref.line_start(line);
                        }
                        buf_ref.line_start(line) + layout(painter, line, &initial_sels).hit(piece, pos.x - text_x)
                    };
                    let vhit = |painter: &egui::Painter, pos: Pos2| -> (usize, usize) {
                        let p = hit(painter, pos);
                        let (line, lens, _) = row_at(pos.y);
                        if !buf_ref.virtual_space || lens.is_some() || p != buf_ref.line_end(line) {
                            return (p, 0);
                        }
                        let end = text_x + layout(painter, line, &initial_sels).x(0, buf_ref.line_len(line));
                        (p, ((pos.x - end) / char_w).round().max(0.0) as usize)
                    };
                    let swatch_box = |x: f32, y: f32| Rect::from_min_size(pos2(x + 2.0, y + ((line_h - swatch_s) / 2.0).round()), vec2(swatch_s, swatch_s));
                    let swatch_at = |painter: &egui::Painter, pos: Pos2| {
                        let (line, lens, piece) = row_at(pos.y);
                        let row = layout(painter, line, &initial_sels);
                        let start = buf_ref.line_start(line);
                        row.swatches.iter().filter(|_| lens.is_none()).find_map(|s| {
                            let at = row.piece(s.0);
                            let r = swatch_box(text_x + row.x(at, s.0), origin.y + (top_of(line) + at) as f32 * line_h);
                            (at == piece && r.expand(2.0).contains(pos)).then_some((start + s.0, start + s.1, s.2, r))
                        })
                    };

                    let painter = ui.painter().clone();
                    zone_y = zone.map(|(line, size, _)| origin.y + (starts[line + 1] - size) as f32 * line_h);
                    let over_zone = |pos: &Pos2| zone_y.zip(zone).is_some_and(|(top, (_, size, _))| {
                        text_rect.contains(*pos) && (top..top + size as f32 * line_h).contains(&pos.y)
                    });
                    drop_at = drop_pos.filter(|p| !over_zone(p)).map(|pos| hit(&painter, pos));
                    let pointer = ui.input(|i| i.pointer.interact_pos()).filter(|p| !over_zone(p));
                    let (pressed, mods, down) = ui.input(|i| (i.pointer.primary_pressed(), i.modifiers, i.pointer.any_down()));
                    let on_lens = pointer.is_some_and(|pos| row_at(pos.y).1.is_some());
                    let ctrl_adds = settings.multi_cursor_modifier == "ctrlCmd";
                    let (adds_cursor, follows_link) = if ctrl_adds { (mods.command, mods.alt) } else { (mods.alt, mods.command) };
                    let fold_x = clip.left() + gutter_w - 12.0 - glyph_w;
                    let over_gutter = resp.hovered() && pointer.is_some_and(|pos| pos.x < clip.left() + gutter_w);
                    let can_fold = |line: usize| folded.iter().any(|f| f.0 == line) || opens(line).is_some();
                    let mut lens_press = false;
                    let line_span = |p: usize| (buf_ref.line_start(buf_ref.line_of(p)), buf_ref.line_start(buf_ref.line_of(p) + 1).min(buf_ref.len()));
                    if let Some(pos) = pointer {
                        if pressed && resp.is_pointer_button_down_on() {
                            resp.request_focus();
                            activated = true;
                            touched = true;
                            pressed_text = true;
                            let (p, v) = vhit(&painter, pos);
                            let boxed = (mods.alt && mods.shift && !on_lens).then(|| tab.sels.last().map_or((p, v), |s| (s.anchor, 0)));
                            tab.box_anchor = boxed;
                            tab.drag_unit = None;
                            if let Some(anchor) = boxed {
                                tab.sels = buf_ref.box_sels(anchor, (p, v));
                                tab.drag_anchor = None;
                            } else if on_lens {
                                lens_press = true;
                                tab.drag_anchor = None;
                            } else if let Some(found) = swatch_at(&painter, pos) {
                                picked = Some(found);
                                tab.drag_anchor = None;
                            } else if let Some(test) = test_at(row_at(pos.y).0).filter(|_| pos.x < clip.left() + bp_w) {
                                test_click = Some((test.2, test.3.clone(), mods.command));
                                tab.drag_anchor = None;
                            } else if marks.is_some() && pos.x < clip.left() + bp_w {
                                bp_action = Some(crate::debug::Gutter::Toggle(row_at(pos.y).0));
                                tab.drag_anchor = None;
                            } else if (clip.left() + gutter_w - 11.0..clip.left() + gutter_w - 2.0).contains(&pos.x)
                                && changes.as_ref().is_some_and(|c| c.iter().any(|change| change.0 == buf_ref.line_of(p)))
                            {
                                change_click = Some(buf_ref.line_of(p));
                                tab.drag_anchor = None;
                            } else if pos.x >= fold_x && pos.x < clip.left() + gutter_w && can_fold(buf_ref.line_of(p)) {
                                toggle_fold = Some(buf_ref.line_of(p));
                                tab.drag_anchor = None;
                            } else if adds_cursor {
                                tab.sels.push(Sel::caret(p));
                                merge_sels(&mut tab.sels);
                                tab.drag_anchor = Some(p);
                            } else if settings.column_selection && !follows_link {
                                let anchor = if mods.shift { tab.sels.last().map_or((p, v), |s| (s.anchor, 0)) } else { (p, v) };
                                tab.box_anchor = Some(anchor);
                                tab.sels = buf_ref.box_sels(anchor, (p, v));
                                tab.drag_anchor = None;
                            } else if mods.shift && let Some(s) = tab.sels.last_mut() {
                                s.head = p;
                                s.goal = None;
                                s.virt = v;
                                tab.drag_anchor = Some(s.anchor);
                            } else {
                                tab.sels = vec![Sel { virt: v, ..Sel::caret(p) }];
                                tab.drag_anchor = Some(p);
                                let count = ui::press_count(ui, id, pos);
                                if !follows_link && count > 1 {
                                    let (a, b) = if count == 2 { buf_ref.word_at(p) } else { line_span(p) };
                                    tab.sels = vec![Sel::new(a, b)];
                                    tab.drag_unit = Some((count, a, b));
                                }
                                if follows_link {
                                    let line = buf_ref.line_of(p);
                                    let (column, dir) = (p - buf_ref.line_start(line), buf_ref.path.as_deref().and_then(Path::parent));
                                    match line_links(ui.ctx(), id, &buf_ref.line_text(line), dir).into_iter().find(|l| l.start <= column && column < l.end).map(|l| l.target) {
                                        Some(Target::Url(url)) => ui::open_url(&url),
                                        Some(Target::File(path, place)) => {
                                            pending.push(Command::OpenPath(path));
                                            pending.extend(place.map(|(line, col)| Command::GoTo(line, col)));
                                        }
                                        None => pending.push(Command::GoToDefinition),
                                    }
                                }
                            }
                        } else if resp.dragged_by(PointerButton::Primary) {
                            let (p, v) = vhit(&painter, pos);
                            if let Some(anchor) = tab.box_anchor {
                                tab.sels = buf_ref.box_sels(anchor, (p, v));
                            } else if let Some((count, a, b)) = tab.drag_unit {
                                let (c, d) = if count == 2 { buf_ref.word_at(p) } else { line_span(p) };
                                tab.sels = vec![if c < a { Sel::new(b, c) } else { Sel::new(a, d.max(b)) }];
                            } else if let Some(anchor) = tab.drag_anchor
                                && let Some(s) = tab.sels.iter_mut().find(|s| s.anchor == anchor)
                            {
                                s.head = p;
                                s.goal = None;
                                s.virt = v;
                            }
                            touched = true;
                            ui::drag_scroll(ui, clip, pos);
                        }
                        if resp.double_clicked() && !on_lens {
                            let (a, b) = buf_ref.word_at(hit(&painter, pos));
                            tab.sels = vec![Sel::new(a, b)];
                            if search.is_some() && search_editor::target(buf_ref, buf_ref.line_of(a)).is_some() {
                                pending.push(Command::GoToDefinition);
                            }
                        }
                        if resp.triple_clicked() && !on_lens {
                            let (a, b) = line_span(hit(&painter, pos));
                            tab.sels = vec![Sel::new(a, b)];
                        }
                        if resp.secondary_clicked() && !on_lens {
                            let line = (marks.is_some() && pos.x < clip.left() + bp_w).then(|| row_at(pos.y).0);
                            let p = hit(&painter, pos);
                            ui.data_mut(|d| {
                                d.insert_temp(id.with("bp_menu"), line);
                                d.insert_temp(id.with("cursor_menu"), p);
                            });
                            if !tab.sels.iter().any(|s| s.start() <= p && p <= s.end()) {
                                tab.sels = vec![Sel::caret(p)];
                            }
                        }
                        if resp.hovered() && pos.x > clip.left() + gutter_w && !on_lens {
                            ui.ctx().set_cursor_icon(CursorIcon::Text);
                        }
                        if resp.hovered() && !down && !on_lens && pos.x > text_x && pos.y < origin.y + rows as f32 * line_h {
                            let p = hit(&painter, pos);
                            let (a, b) = buf_ref.word_at(p);
                            let (line, _, piece) = row_at(pos.y);
                            linked_over = Some(line);
                            let row = layout(&painter, line, &tab.sels);
                            let inside = row.pieces.get(piece).is_some_and(|part| pos.x - text_x <= part.galley.size().x);
                            if inside && a < b && buf_ref.rope.get_char(a).is_some_and(is_word) {
                                over_word = Some((a, b));
                            }
                            let start = buf_ref.line_start(line);
                            let column = p - start;
                            let under = if inside && column > 0 && row.x(piece, column) > pos.x - text_x { p - 1 } else { p };
                            if inside && intel::problem_at(problems, intel::to_lsp(buf_ref, under)) {
                                over_problem = Some((under, under + 1));
                            }
                            if inside && spelling {
                                over_spell = doc.spell.hover(buf_ref, under);
                            }
                            if follows_link && inside {
                                let dir = buf_ref.path.as_deref().and_then(Path::parent);
                                ctrl_span = match line_links(ui.ctx(), id, &buf_ref.line_text(line), dir).into_iter().find(|l| l.start <= column && column < l.end) {
                                    Some(link) => Some((start + link.start, start + link.end)),
                                    None => over_word.filter(|_| lang_ref.attached),
                                };
                            }
                            if ctrl_span.is_some() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        merge_sels(&mut tab.sels);
                    }
                    resp.context_menu(|ui| {
                        use Command::*;
                        if let (Some(line), Some((list, ..))) = (ui.data(|d| d.get_temp::<Option<usize>>(id.with("bp_menu"))).flatten(), &marks) {
                            bp_action = crate::debug::gutter_menu(ui, list, line).or(bp_action);
                            return;
                        }
                        ui.set_min_width(230.0);
                        ui::menu_pad(ui);
                        if path.is_some() && !diffed && self.marks.cursor.allows(&RunToCursor) {
                            for cmd in [RunToCursor, JumpToCursor] {
                                if self.marks.cursor.allows(&cmd) && ui::menu_item(ui, cmd.label()).clicked() {
                                    if let Some(p) = ui.data(|d| d.get_temp::<usize>(id.with("cursor_menu"))) {
                                        tab.sels = vec![Sel::caret(p.min(buf_ref.len()))];
                                    }
                                    activated = true;
                                    resp.request_focus();
                                    pending.push(cmd);
                                    ui.close();
                                }
                            }
                            ui.separator();
                        }
                        if let Some(file) = path.as_ref().filter(|p| crate::live_server::is_html(p))
                            && ui::menu_item(ui, "Open with Live Server").clicked()
                        {
                            pending.push(OpenWithLiveServerAt(file.clone()));
                            ui.close();
                        }
                        let word = tab.sels.first().filter(|_| spelling).and_then(|sel| spell::menu_entry(buf_ref, &doc.spell, sel));
                        if let Some((cmd, label)) = word {
                            if ui::menu_item(ui, &label).clicked() {
                                pending.push(cmd);
                                ui.close();
                            }
                            ui.separator();
                        }
                        let lines = diff_view::line_commands(shown.as_deref(), changes.as_ref(), buf_ref, &tab.sels);
                        for cmd in &lines {
                            let keys = command::shortcut_text(ui.ctx(), cmd).unwrap_or_default();
                            if ui::menu_item_with(ui, cmd.label(), cmd.label(), true, &keys).clicked() {
                                pending.push(cmd.clone());
                                ui.close();
                            }
                        }
                        if !lines.is_empty() {
                            ui.separator();
                        }
                        for item in crate::menus::resolve("editor.context", &settings.menus) {
                            let cmd = match item {
                                crate::menus::Entry::Cmd(cmd) => cmd,
                                crate::menus::Entry::Special(crate::menus::MARK_STYLE) => {
                                    if let Some(cmd) = mark_style::menu(ui, theme) {
                                        activated = true;
                                        resp.request_focus();
                                        pending.push(cmd);
                                        ui.close();
                                    }
                                    continue;
                                }
                                crate::menus::Entry::Special(_) => continue,
                                crate::menus::Entry::Sep => {
                                    ui.separator();
                                    continue;
                                }
                            };
                            let keys = command::shortcut_text(ui.ctx(), &cmd).unwrap_or_default();
                            if ui::menu_item_with(ui, cmd.label(), cmd.label(), true, &keys).clicked() {
                                pending.push(cmd);
                                ui.close();
                            }
                        }
                        if hl.language == "Markdown" && !diffed && !buf_ref.read_only {
                            ui.separator();
                            for cmd in [MarkdownToggleBold, MarkdownToggleItalic, MarkdownFormatTable, MarkdownCreateToc, MarkdownUpdateToc] {
                                let keys = command::shortcut_text(ui.ctx(), &cmd).unwrap_or_default();
                                if ui::menu_item_with(ui, cmd.label(), cmd.label(), true, &keys).clicked() {
                                    pending.push(cmd);
                                    ui.close();
                                }
                            }
                        }
                    });

                    let single = tab.sels.len() == 1 && tab.sels[0].is_empty();
                    let current_line = single.then(|| buf_ref.line_of(tab.sels[0].head));
                    let bracket = if single && settings.match_brackets != "never" { buf_ref.matching_bracket(tab.sels[0].head) } else { None };
                    let cursor_line = buf_ref.line_of(tab.sels[0].head);
                    let same = tab.sels.first().filter(|s| settings.selection_highlight && tab.sels.len() == 1 && !s.is_empty() && s.end() - s.start() <= 200);
                    let same = same.map(|s| (s.start(), buf_ref.rope.slice(s.start()..s.end()).to_string())).filter(|(_, t)| !t.contains('\n') && !t.trim().is_empty());
                    let linked = tab.link.shown(buf_ref, &tab.sels);
                    let uses: &[(usize, usize)] = if single && lang_ref.marked == Some((buf_ref.version, tab.sels[0].head)) { &lang_ref.marks } else { &[] };

                    if tab.carets.len() != tab.sels.len() { tab.carets.clear(); }
                    tab.carets.resize(tab.sels.len(), None);
                    let mut targets = vec![None; tab.sels.len()];
                    for column in &settings.rulers {
                        painter.vline(text_x + *column as f32 * char_w, clip.y_range(), Stroke::new(1.0, ui::with_alpha(theme.border, 0.8)));
                    }
                    for line in (first..last).filter(|line| starts[line + 1] > starts[*line]) {
                        let y = origin.y + top_of(line) as f32 * line_h;
                        let start = buf_ref.line_start(line);
                        let row = layout(&painter, line, &tab.sels);
                        let len = row.len;
                        if wrap_cols.is_none() {
                            ui.expand_to_include_x(text_x + row.x(0, len) + spare * char_w);
                        }
                        let bottom = y + row.pieces.len() as f32 * line_h;
                        let at = |column: usize| {
                            let piece = row.piece(column.min(len));
                            pos2(text_x + row.x(piece, column.min(len)), y + piece as f32 * line_h)
                        };
                        let spans = |from: usize, to: usize| -> Vec<(f32, f32, f32)> {
                            let part = |piece: usize| {
                                let (a, b) = (from.max(row.pieces[piece].start), to.min(row.end(piece)));
                                (a < b).then(|| (text_x + row.x(piece, a), text_x + row.x(piece, b), y + piece as f32 * line_h))
                            };
                            (0..row.pieces.len()).filter_map(part).collect()
                        };
                        let indent = buf_ref.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').count();
                        if let Some(index) = lens_at(line) {
                            let lens = lang_ref.lens.get(index);
                            let server: Vec<(usize, &lsp::CodeLens)> =
                                lang_ref.code_lens.iter().enumerate().filter(|(_, l)| l.0.line.min(total - 1) == line).map(|(at, l)| (at, &l.0)).collect();
                            let interface = lens.is_some_and(|lens| lens.symbol.kind == 11);
                            let mut items: Vec<(String, bool, Option<intel::LensClick>, bool)> = vec![];
                            for (found, noun, impls) in lens.into_iter().flat_map(|lens| [(&lens.refs, "reference", false), (&lens.impls, "implementation", true)]) {
                                if (impls && !interface) || server.iter().any(|(_, l)| l.title.contains(noun)) {
                                    continue;
                                }
                                let text = match found.as_ref().map(Vec::len) {
                                    Some(1) => format!("1 {noun}"),
                                    Some(count) => format!("{count} {noun}s"),
                                    None => format!("... {noun}s"),
                                };
                                items.push((text, found.is_some(), found.is_some().then_some(intel::LensClick::Own(index, impls)), true));
                            }
                            for (at, l) in &server {
                                let ready = !l.title.is_empty();
                                let click = (ready && intel::runs_lens(&l.command, &offered)).then_some(intel::LensClick::Server(*at));
                                items.push((if ready { l.title.clone() } else { "...".into() }, ready, click, l.raw["command"].is_null()));
                            }
                            if index == HTTP_LENS {
                                let busy = self.http.running();
                                items.push((if busy { "Sending... (Ctrl+Alt+R to resend)".into() } else { "Send Request".into() }, true, Some(intel::LensClick::Http(line)), false));
                            }
                            if index == CELL_LENS {
                                items.extend([("Run Cell", 0u8), ("Run Above", 1), ("Run Below", 2)].map(|(text, which)| (text.to_owned(), true, Some(intel::LensClick::Cell(line, which)), false)));
                            }
                            let mut x = at(indent).x;
                            for (n, (text, ready, click, counts)) in items.into_iter().enumerate() {
                                if n > 0 {
                                    x = painter.text(pos2(x, y - line_h / 2.0 + 1.0), Align2::LEFT_CENTER, " | ", lens_font.clone(), ui::with_alpha(theme.text_dim, 0.5)).right();
                                }
                                let galley = painter.layout_no_wrap(text, lens_font.clone(), Color32::PLACEHOLDER);
                                let r = Rect::from_min_size(pos2(x, y - line_h + (line_h - galley.size().y) / 2.0 + 1.0), galley.size());
                                let over = click.is_some() && on_lens && resp.hovered() && pointer.is_some_and(|p| r.expand(3.0).contains(p));
                                if over {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    if lens_press {
                                        lens_open = click;
                                    }
                                }
                                x = r.right();
                                if !ready {
                                    ui::shimmer_text(&painter, theme, r.min, galley);
                                    continue;
                                }
                                let color = if over { theme.accent } else { ui::with_alpha(theme.text_dim, 0.85) };
                                let phase = (now - lang_ref.swept) / intel::SWEEP;
                                if counts && !over && (0.0..1.0).contains(&phase) {
                                    ui::sweep_text(&painter, theme, r.min, galley, color, phase as f32);
                                    continue;
                                }
                                painter.galley(r.min, galley, color);
                            }
                        }
                        if current_line == Some(line) && matches!(settings.render_line_highlight.as_str(), "line" | "all") {
                            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom));
                            painter.rect_filled(band, CornerRadius::ZERO, ui::mix(theme.bg, theme.hover, 0.4));
                            ui::contrast_border(&painter, theme, band, theme.border);
                        }
                        if marks.as_ref().is_some_and(|m| m.1.contains(&line)) || band == Some(line) {
                            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom));
                            painter.rect_filled(band, CornerRadius::ZERO, ui::with_alpha(theme.warning, 0.14));
                        }
                        if paired.binary_search(&line).is_ok() {
                            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom));
                            painter.rect_filled(band, CornerRadius::ZERO, ui::with_alpha(theme.accent, 0.16));
                        }
                        if let Some(d) = &shown {
                            diff_view::tint(&painter, theme, d, line, Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom)), &|column| at(column).x);
                        }
                        if let Some(m) = &merging {
                            merge_view::tint(&painter, theme, m, line, Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom)));
                        }
                        if settings.guides {
                            let blank = |l: &usize| buf_ref.indent_of(*l) >= buf_ref.line_len(*l);
                            let model = if blank(&line) { (line + 1..(line + 40).min(total)).find(|l| !blank(l)) } else { Some(line) };
                            for column in (0..model.map_or(0, |l| lead_cols(buf_ref, l))).step_by(guide_step) {
                                let lit = active_guide.is_some_and(|(open, close, at)| line > open && line < close && at == column);
                                let color = if lit { ui::with_alpha(theme.accent, 0.7) } else { ui::with_alpha(theme.border, 0.7) };
                                painter.vline(text_x + column as f32 * char_w, y..=bottom, Stroke::new(1.0, color));
                            }
                        }
                        for (x0, x1, y) in scope.into_iter().flat_map(|(a, b)| spans(a.saturating_sub(start), b.saturating_sub(start))) {
                            painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::ZERO, ui::with_alpha(theme.accent, 0.09));
                        }
                        if let Some(marked) = styled.lines.get(&line) {
                            for &(a, b, style) in marked {
                                let color = ui::mix(theme.bg, theme.mark_styles[style as usize], if theme.contrast { 0.30 } else { 0.38 });
                                for (x0, x1, y) in spans(a, b) {
                                    painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::same(2), color);
                                }
                                if b > len {
                                    painter.rect_filled(Rect::from_min_size(at(len), vec2(char_w * 0.6, line_h)), CornerRadius::same(2), color);
                                }
                            }
                        }
                        let from = matches.partition_point(|m| m.1 <= start);
                        let found = search.as_ref().map(|s| s.found(&buf_ref.line_text(line), line)).unwrap_or_default();
                        let found = found.into_iter().map(|(a, b)| (start + a, start + b));
                        for m in matches[from..].iter().take_while(|m| m.0 <= start + len).copied().chain(found) {
                            for (x0, x1, y) in spans(m.0.saturating_sub(start), m.1 - start) {
                                let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h));
                                painter.rect_filled(r, CornerRadius::same(2), ui::with_alpha(theme.accent, 0.25));
                            }
                        }
                        for s in tab.sels.iter().filter(|s| !s.is_empty() && s.end() >= start && s.start() <= start + len) {
                            for (x0, x1, y) in spans(s.start().saturating_sub(start), s.end() - start) {
                                painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::same(2), theme.selection);
                                ui::contrast_border(&painter, theme, Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), theme.accent);
                            }
                            if s.end() > start + len {
                                painter.rect_filled(Rect::from_min_size(at(len), vec2(char_w * 0.6, line_h)), CornerRadius::same(2), theme.selection);
                            } else if s.virt > 0 && s.head == start + len {
                                painter.rect_filled(Rect::from_min_size(at(len), vec2(char_w * s.virt as f32, line_h)), CornerRadius::same(2), theme.selection);
                            }
                        }
                        if let Some((at_sel, needle)) = &same {
                            let text = visible_text(buf_ref, line);
                            let (mut byte, mut column) = (0, 0);
                            for (at, _) in text.match_indices(needle.as_str()) {
                                column += text[byte..at].chars().count();
                                byte = at;
                                if start + column == *at_sel {
                                    continue;
                                }
                                for (x0, x1, y) in spans(column, column + needle.chars().count()) {
                                    let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h));
                                    painter.rect_filled(r, CornerRadius::same(2), ui::with_alpha(theme.selection, 0.5));
                                }
                            }
                        }
                        for (a, b) in uses.iter().filter(|(a, b)| *b > start && *a <= start + len) {
                            for (x0, x1, y) in spans(a.saturating_sub(start), b - start) {
                                painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::same(2), ui::with_alpha(theme.selection, 0.5));
                            }
                        }
                        for (a, b) in linked.iter().filter(|(a, b)| *b > start && *a <= start + len) {
                            for (x0, x1, y) in spans(a.saturating_sub(start), b - start) {
                                let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h));
                                painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, ui::with_alpha(theme.accent, 0.6)), StrokeKind::Inside);
                            }
                        }
                        if let Some((a, b)) = bracket {
                            for p in [a, b].into_iter().filter(|p| *p >= start && *p < start + len) {
                                for (x0, x1, y) in spans(p - start, p - start + 1) {
                                    let r = Rect::from_min_max(pos2(x0, y + 1.0), pos2(x1, y + line_h - 1.0));
                                    painter.rect(r, CornerRadius::same(2), ui::with_alpha(theme.accent, 0.12), Stroke::new(1.0, ui::with_alpha(theme.accent, 0.7)), StrokeKind::Inside);
                                }
                            }
                        }
                        if let Some(s) = &ai {
                            ai_inline::paint_line(ui, theme, s, line, (start, len, bottom), (first, last, line_h), &at, &spans, (&font, style));
                        }
                        for (index, piece) in row.pieces.iter().enumerate() {
                            let top = y + index as f32 * line_h + (line_h - piece.galley.size().y) / 2.0;
                            painter.galley(pos2(text_x, top), piece.galley.clone(), theme.text);
                        }
                        if let Some(typed) = &jumping {
                            let from = jump_targets.partition_point(|p| *p < start);
                            for (index, pos) in jump_targets.iter().enumerate().skip(from).take_while(|(_, p)| **p <= start + len) {
                                jump::paint(&painter, theme, at(pos - start), &jump::label(index), typed, &font, line_h);
                            }
                        }
                        let over = |r: Rect| resp.hovered() && pointer.is_some_and(|p| r.expand(2.0).contains(p));
                        for s in &row.swatches {
                            let piece = row.piece(s.0);
                            let r = swatch_box(text_x + row.x(piece, s.0), y + piece as f32 * line_h);
                            decor::paint_swatch(&painter, theme, r, s.2);
                            if over(r) {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if pick_caret && (start + s.0..=start + s.1).contains(&tab.sels[0].head) {
                                picked = Some((start + s.0, start + s.1, s.2, r));
                            }
                        }
                        for (column, c, ascii) in &row.odd {
                            let piece = row.piece(*column);
                            let (x0, x1) = (text_x + row.x(piece, *column), text_x + row.x(piece, column + 1));
                            let half = ((x1 - x0) / 2.0).max(2.0);
                            let top = y + piece as f32 * line_h;
                            let r = Rect::from_min_max(pos2((x0 + x1) / 2.0 - half, top + 1.0), pos2((x0 + x1) / 2.0 + half, top + line_h - 1.0));
                            painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, theme.warning), StrokeKind::Inside);
                            if over(r) {
                                resp.clone().on_hover_text_at_pointer(decor::describe(*c, *ascii));
                            }
                        }
                        let last = row.pieces.last().unwrap();
                        let mut after = pos2(text_x + last.galley.size().x + char_w * 3.0, bottom - line_h / 2.0);
                        if secret.is_none() && !diffed && settings.inline_values && stopped.is_some_and(|stop| (stop.saturating_sub(50)..=stop).contains(&line)) {
                            let label = self.marks.inline_label(&buf_ref.line_text(line));
                            if !label.is_empty() {
                                after.x = painter.text(after, Align2::LEFT_CENTER, label, font.clone(), theme.text_dim).right() + char_w * 3.0;
                                if wrap_cols.is_none() {
                                    ui.expand_to_include_x(after.x);
                                }
                            }
                        }
                        if settings.inline_diagnostics && !diffed && secret.is_none() && ai.as_ref().is_none_or(|s| !s.points_from(line))
                            && let Some((severity, message)) = line_errors::worst(problems, line)
                        {
                            if folded.iter().any(|f| f.0 == line) {
                                after.x += char_w;
                            }
                            let room = clip.right() - after.x - char_w;
                            if room > char_w * 6.0 {
                                let drawn = ui::fit(ui, after, Align2::LEFT_CENTER, &message, FontId::proportional(settings.font_size), intel::severity_color(theme, severity), room);
                                after.x = drawn.right() + char_w * 3.0;
                            }
                        }
                        if is_active && settings.inline_blame && !buf_ref.large && buf_ref.line_of(tab.sels[0].head) == line
                            && let Some(label) = doc.blame.inline(line)
                        {
                            let room = clip.right() - after.x - char_w;
                            if room > char_w * 6.0 {
                                let color = ui::with_alpha(theme.text_dim, 0.75);
                                let galley = ui::elide(ui, &label, FontId::proportional(settings.font_size), color, room);
                                let drawn = Align2::LEFT_CENTER.anchor_size(after, galley.size());
                                after.x = drawn.right() + char_w * 3.0;
                                if matches!(doc.blame.line(line), Some(Some(_))) {
                                    ui.interact(drawn, id.with("blame_card"), Sense::hover()).on_hover_ui(|ui| doc.blame.card(ui, theme, line, pending));
                                } else {
                                    ui::elided_tip(ui, drawn, &galley, &label);
                                }
                                painter.galley(drawn.min, galley, color);
                            }
                        }
                        if let Some((_, message)) = test_marks.as_ref().and_then(|m| m.failures.iter().find(|f| f.0 == line)) {
                            painter.rect_filled(Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom)), CornerRadius::ZERO, ui::with_alpha(theme.error, 0.08));
                            painter.text(after, Align2::LEFT_CENTER, message, FontId::proportional(settings.font_size), theme.error);
                        }
                        for (x0, x1, y) in row.links.iter().flat_map(|link| spans(link.0, link.1)) {
                            painter.hline(x0..=x1, y + line_h - 2.0, Stroke::new(1.0, ui::with_alpha(theme.accent, 0.7)));
                        }
                        if let Some((from, to)) = ctrl_span.filter(|span| span.0 >= start && span.1 <= start + len) {
                            for (x0, x1, y) in spans(from - start, to - start) {
                                painter.hline(x0..=x1, y + line_h - 2.0, Stroke::new(1.0, theme.accent));
                            }
                        }
                        if settings.render_whitespace != "none" && masked(buf_ref, line, &tab.sels).is_none() {
                            let dim = Stroke::new(1.0, ui::with_alpha(theme.text_dim, 0.5));
                            let chars: Vec<char> = buf_ref.rope.line(line).chars().take(len).collect();
                            let selected = |column: usize| tab.sels.iter().any(|s| s.start() <= start + column && start + column < s.end());
                            let shown = |column: usize| prefs::show_whitespace(&settings.render_whitespace, &chars, column, selected(column));
                            for (column, c) in chars.iter().copied().enumerate().filter(|c| (c.1 == ' ' || c.1 == '\t') && shown(c.0)) {
                                let piece = row.piece(column);
                                let (x0, x1) = (text_x + row.x(piece, column), text_x + row.x(piece, column + 1));
                                let mid = y + piece as f32 * line_h + line_h / 2.0;
                                if c == ' ' {
                                    painter.circle_filled(pos2((x0 + x1) / 2.0, mid), 1.0, dim.color);
                                } else {
                                    painter.hline(x0 + 2.0..=x1 - 2.0, mid, dim);
                                    painter.line_segment([pos2(x1 - 5.0, mid - 3.0), pos2(x1 - 2.0, mid)], dim);
                                    painter.line_segment([pos2(x1 - 5.0, mid + 3.0), pos2(x1 - 2.0, mid)], dim);
                                }
                            }
                        }
                        if folded.iter().any(|f| f.0 == line) {
                            let end = at(len);
                            let mark = Rect::from_min_size(pos2(end.x + char_w * 0.5, end.y + 3.0), vec2(char_w * 2.5, line_h - 6.0));
                            painter.rect_filled(mark, CornerRadius::same(3), ui::mix(theme.bg, theme.hover, 0.9));
                            painter.text(mark.center(), Align2::CENTER_CENTER, icons::DOTS_THREE, FontId::proportional(settings.font_size), theme.text_dim);
                        }
                        if spelling {
                            for &(from, to) in doc.spell.get(line) {
                                for (x0, x1, y) in spans(from, to) {
                                    painter.extend(egui::Shape::dotted_line(&[pos2(x0, y + line_h - 2.0), pos2(x1, y + line_h - 2.0)], theme.spell, 3.0, 0.8));
                                }
                            }
                        }
                        for (color, name, sels) in &peers {
                            for (i, &(anchor, head)) in sels.iter().enumerate() {
                                let (from, to) = (anchor.min(head), anchor.max(head));
                                if from < start + len && to > start {
                                    for (x0, x1, y) in spans(from.max(start) - start, to.min(start + len) - start) {
                                        painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::ZERO, ui::with_alpha(*color, 0.25));
                                    }
                                }
                                if head >= start && head <= start + len {
                                    let p = at(head - start);
                                    painter.vline(p.x, p.y..=p.y + line_h, Stroke::new(2.0, *color));
                                    if i == 0 {
                                        let label = ui::elide(ui, name, FontId::proportional(ui::SMALL), theme.bg, 160.0);
                                        let r = Rect::from_min_size(pos2(p.x, p.y - label.size().y), label.size() + vec2(6.0, 0.0));
                                        painter.rect_filled(r, CornerRadius::same(2), *color);
                                        painter.galley(pos2(r.left() + 3.0, r.top()), label, theme.bg);
                                    }
                                }
                            }
                        }
                        let upto = problems.partition_point(|d| d.start.0 <= line);
                        for problem in problems[..upto].iter().filter(|d| d.end.0 >= line) {
                            let column = |at: lsp::Pos| lsp::utf16_to_char(buf_ref.rope.line(line).chars(), at.1).min(len);
                            let from = if problem.start.0 == line { column(problem.start) } else { indent.min(len) };
                            let to = if problem.end.0 == line { column(problem.end) } else { len };
                            let first = at(from);
                            let color = intel::severity_color(theme, problem.severity);
                            match problem.severity {
                                4.. if problem.start.0 == line => intel::squiggle(&painter, first.x, first.x + 5.0, first.y + line_h - 2.5, color),
                                4.. => {}
                                _ if to <= from => intel::squiggle(&painter, first.x, first.x + char_w, first.y + line_h - 2.5, color),
                                _ => spans(from, to).into_iter().for_each(|(x0, x1, y)| intel::squiggle(&painter, x0, x1, y + line_h - 2.5, color)),
                            }
                        }
                        for (i, s) in tab.sels.iter().enumerate().filter(|(_, s)| s.head >= start && s.head <= start + len) {
                            targets[i] = Some(at(s.head - start) + vec2(s.virt as f32 * char_w, 0.0));
                        }
                        let within = |pos: usize| pos >= start && pos <= start + len;
                        if let Some(head) = tab.sels.first().map(|s| s.head).filter(|head| within(*head)) {
                            caret_at = Some(at(head - start));
                        }
                        if let Some((word, _)) = hover_word.filter(|word| within(word.0)) {
                            hover_at = Some(at(word - start));
                        }
                    }

                    for ((slot, sel), target) in tab.carets.iter_mut().zip(&tab.sels).zip(targets) {
                        let Some(target) = target else { *slot = None; continue };
                        let mode = settings.cursor_smooth_caret_animation.as_str();
                        let mode = if mode == "explicit" && typed_move && !pressed_text { "off" } else { mode };
                        let p = origin + typography::Caret::position_for(slot, &ctx, target - origin, sel.head, buf_ref.version, mode, now);
                        let color = ui::with_alpha(theme.accent, caret_alpha);
                        match prefs::caret_rect(if vim_block { "block" } else { &settings.cursor_style }, p.x, p.y, line_h, char_w) {
                            (caret, true) if caret.width() > 2.0 && caret.height() > 3.0 => painter.rect_filled(caret, CornerRadius::ZERO, ui::with_alpha(color, 0.6)),
                            (caret, true) => painter.rect_filled(caret, CornerRadius::ZERO, color),
                            (caret, false) => painter.rect_stroke(caret, CornerRadius::ZERO, Stroke::new(1.0, color), StrokeKind::Inside),
                        };
                    }
                    let gutter = Rect::from_min_max(clip.min, pos2(clip.left() + gutter_w - 4.0, clip.bottom()));
                    painter.rect_filled(gutter, CornerRadius::ZERO, theme.bg);
                    if let Some(line) = current_line.filter(|l| (first..last).contains(l) && matches!(settings.render_line_highlight.as_str(), "gutter" | "all")) {
                        let y = origin.y + top_of(line) as f32 * line_h;
                        let band = Rect::from_min_max(pos2(gutter.left(), y), pos2(gutter.right(), y + line_h));
                        painter.rect_filled(band, CornerRadius::ZERO, ui::mix(theme.bg, theme.hover, 0.4));
                    }
                    let number_font = FontId::monospace(settings.font_size - 1.0);
                    let bp_hover = pointer.filter(|pos| resp.hovered() && pos.x < clip.left() + bp_w).map(|pos| row_at(pos.y).0);
                    let inline_x = (gutter.right() - 10.0 - glyph_w - (total.to_string().len().max(3) + 1) as f32 * glyph_w, fold_x + glyph_w / 2.0);
                    for line in (first..last).filter(|line| starts[line + 1] > starts[*line]) {
                        let y = origin.y + top_of(line) as f32 * line_h + line_h / 2.0;
                        if let Some(hits) = test_marks.as_ref().and_then(|m| m.coverage.as_ref()?.get(&line)) {
                            let tint = Rect::from_min_max(pos2(clip.left() + bp_w, y - line_h / 2.0), pos2(gutter.right() - 8.0, y + line_h / 2.0));
                            painter.rect_filled(tint, CornerRadius::ZERO, ui::with_alpha(if *hits > 0 { theme.added } else { theme.deleted }, 0.22));
                        }
                        if let Ok(at) = heat.binary_search_by_key(&line, |h| h.line) {
                            let tint = Rect::from_min_max(pos2(clip.left() + bp_w, y - line_h / 2.0), pos2(gutter.right() - 8.0, y + line_h / 2.0));
                            painter.rect_filled(tint, CornerRadius::ZERO, heat[at].color(theme));
                        }
                        let test = test_at(line);
                        let bulb = bulb_line.filter(|b| b.0 == line && test.is_none() && !marks.as_ref().is_some_and(|m| m.0.iter().any(|bp| bp.line == line)));
                        if bookmarked.contains(&line) {
                            let at = pos2(clip.left() + bp_w / 2.0 + 1.0, y);
                            painter.text(at, Align2::CENTER_CENTER, icons::BOOKMARK_SIMPLE, FontId::proportional(settings.font_size - 1.0), theme.accent);
                        }
                        if let Some((list, stopped, live)) = &marks {
                            let center = pos2(clip.left() + bp_w / 2.0 + 1.0, y);
                            crate::debug::paint_gutter(&painter, theme, list, *live, stopped.contains(&line), line, center, (line_h * 0.26).min(glyph_w * 0.8), bp_hover == Some(line) && test.is_none() && bulb.is_none());
                        }
                        if let Some((_, quick)) = bulb {
                            let size = line_h.min(bp_w);
                            let mut slot = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(pos2(clip.left() + bp_w / 2.0 + 1.0, y), vec2(size, size))));
                            let tip = command::shortcut_text(ui.ctx(), &Command::QuickFix).map_or("Show Code Actions".into(), |keys| format!("Show Code Actions ({keys})"));
                            bulb_click |= ui::icon_button(&mut slot, theme, icons::LIGHTBULB, size, quick, &tip).clicked();
                        }
                        if let Some(test) = test {
                            crate::testing::paint_glyph(&painter, theme, test.1, pos2(clip.left() + bp_w / 2.0 + 1.0, y), (line_h * 0.62).min(glyph_w * 1.6));
                        }
                        let color = if current_line == Some(line) { theme.text } else { ui::with_alpha(theme.text_dim, 0.75) };
                        if let Some(number) = prefs::line_label(&settings.line_numbers, line, cursor_line) {
                            painter.text(pos2(gutter.right() - 10.0 - glyph_w, y), Align2::RIGHT_CENTER, number, number_font.clone(), color);
                        }
                        if let Some(d) = shown.as_ref().filter(|d| d.inline) {
                            diff_view::inline_number(&painter, theme, d, line, (inline_x.0, inline_x.1, y), &number_font, color);
                        }
                        let closed = folded.iter().any(|f| f.0 == line);
                        if closed || (over_gutter && opens(line).is_some()) {
                            let icon = if closed { icons::CARET_RIGHT } else { icons::CARET_DOWN };
                            painter.text(pos2(fold_x + glyph_w / 2.0, y), Align2::CENTER_CENTER, icon, FontId::proportional(settings.font_size - 2.0), theme.text_dim);
                        }
                    }
                    let hot = pointer.filter(|_| over_gutter).map(|pos| row_at(pos.y).0).and_then(|line| heat.iter().find(|h| h.line == line));
                    if let Some(hot) = hot {
                        resp.clone().on_hover_text_at_pointer(hot.tip());
                    }
                    if let Some(line) = ai.as_ref().and_then(|s| s.arrow).filter(|l| (first..last).contains(l)) {
                        let y = origin.y + top_of(line) as f32 * line_h + line_h / 2.0;
                        painter.text(pos2(clip.left() + bp_w / 2.0 + 1.0, y), Align2::CENTER_CENTER, icons::ARROW_RIGHT, FontId::proportional(settings.font_size), theme.accent);
                    }
                    if let Some(d) = shown.as_mut() {
                        let pad_top = |line: usize| {
                            let size = pads.iter().find(|p| p.0 == line).map_or(0, |p| p.1);
                            origin.y + (starts[line.min(total)] as f32 - size as f32) * line_h
                        };
                        let numbers = (text_x, inline_x.0, inline_x.1);
                        diff_view::paint_pads(&painter, theme, d, &pads, &pad_top, (first, last), clip, numbers, &font, style, line_h, settings.hide_secrets);
                    }
                    if merging.is_some() {
                        merge_view::paint_pads(&painter, theme, &pads, &starts, (first, last), origin.y, clip, line_h);
                    }
                    if let Some(changes) = &changes {
                        let from = changes.partition_point(|c| c.0 < first);
                        for (line, kind, staged) in changes[from..].iter().take_while(|c| c.0 <= last) {
                            let (top, end) = if *line < total { (top_of(*line), starts[line + 1] as usize) } else { (rows, rows) };
                            let (y, below) = (origin.y + top as f32 * line_h, origin.y + end as f32 * line_h);
                            let x = gutter.right() - 6.0;
                            if end <= top && *line < total {
                                continue;
                            }
                            let (r, color) = match kind {
                                LineChange::Added => (Rect::from_min_max(pos2(x, y), pos2(x + 3.0, below)), theme.added),
                                LineChange::Modified => (Rect::from_min_max(pos2(x, y), pos2(x + 3.0, below)), theme.modified),
                                LineChange::Deleted => (Rect::from_min_max(pos2(x, y - 2.0), pos2(x + 6.0, y + 2.0)), theme.deleted),
                            };
                            painter.rect_filled(r, CornerRadius::ZERO, if *staged { ui::with_alpha(color, 0.4) } else { color });
                        }
                    }

                    if let Some(pos) = tab.reveal.take() {
                        let line = buf_ref.line_of(pos);
                        let column = pos - buf_ref.line_start(line);
                        let row = layout(&painter, line, &tab.sels);
                        let piece = row.piece(column);
                        let x = text_x + row.x(piece, column);
                        let top = origin.y + (top_of(line) + piece) as f32 * line_h;
                        let around = settings.cursor_surrounding_lines as f32;
                        let spare = if tab.anchor.0 != 0 && tab.anchor.0 != buf_ref.version { around } else { around + 1.0 };
                        let above = top - line_h * (stuck as f32 + spare);
                        let target = Rect::from_min_max(pos2(x - gutter_w - char_w * 3.0, above), pos2(x + char_w * 4.0, top + line_h * (1.0 + spare)));
                        ui.scroll_to_rect(target, None);
                    }
                    if let (Some(y), Some((_, size, key))) = (zone_y, zone)
                        && tab.zone != Some(key)
                    {
                        ui.scroll_to_rect(Rect::from_min_max(pos2(clip.left(), y - line_h), pos2(clip.left() + 1.0, y + size as f32 * line_h)), None);
                    }
                })
            })
            .inner;
        tab.drawn = drawn.into_inner();
        tab.zone = zone.map(|z| z.2);
        if let Some(jump) = self.jump.as_mut().filter(|j| j.0 == doc_id && jumping.is_some()) {
            jump.2 = jump_targets;
        }
        let scroll_y = out.state.offset.y;
        doc.top = visible.0;
        tab.anchor = (buf.version, buf.line_start(visible.0), starts[visible.0], scroll_y);
        if let Some(d) = shown.as_mut() {
            (d.scroll, d.text_top, d.line_h) = (scroll_y, text_rect.top(), line_h);
        }
        if let Some(m) = merging.as_mut() {
            (m.scroll, m.text_top, m.line_h) = (scroll_y, text_rect.top(), line_h);
        }
        // shortcut: sticky scopes follow indentation, upgrade to document symbols if a language indents oddly
        tab.stuck = 0;
        if settings.sticky_scroll && scroll_y > 0.0 && !diffed {
            let lead = |line: &str| line.trim_end_matches('\n').find(|c| c != ' ' && c != '\t');
            let mut scopes = |at: usize, from: usize| {
                let known = &mut tab.scopes[at];
                if known.1 != from || !buf.unchanged(known.0, lead) {
                    known.2 = buf.scopes(from);
                }
                (known.0, known.1) = (buf.version, from);
                known.2.clone()
            };
            let top_row = (scroll_y / line_h) as usize;
            let covered = scopes(0, visible.0).len();
            let chain = scopes(1, locate((top_row + covered).min(rows - 1)).0);
            let number_font = FontId::monospace(settings.font_size - 1.0);
            for (index, line) in chain.iter().enumerate() {
                let r = Rect::from_min_size(pos2(text_rect.left(), text_rect.top() + index as f32 * line_h), vec2(text_rect.width() - 14.0, line_h));
                let resp = ui.interact(r, id.with(("sticky", index)), Sense::click());
                hl.ensure(&buf.rope, *line..line + 1, theme, Duration::from_millis(2));
                let p = ui.painter().with_clip_rect(r);
                p.rect_filled(r, CornerRadius::ZERO, ui::mix(theme.bg, theme.hover, if resp.hovered() { 0.8 } else { 0.3 }));
                let text = masked(buf, *line, &tab.sels).map(|s| s.chars().take(MAX_COLS).collect()).unwrap_or_else(|| visible_text(buf, *line));
                let galley = p.layout_job(style.apply(job(&text, 0..text.len(), hl.get(*line), &font, theme.text, &[], &[], &hint_format)));
                let left = r.left() + gutter_w;
                p.with_clip_rect(r.with_min_x(left - 4.0)).galley(pos2(left - out.state.offset.x, r.center().y - galley.size().y / 2.0), galley, theme.text);
                p.text(pos2(left - 14.0 - glyph_w, r.center().y), Align2::RIGHT_CENTER, line + 1, number_font.clone(), ui::with_alpha(theme.text_dim, 0.75));
                if resp.clicked() {
                    tab.sels = vec![Sel::caret(buf.line_start(*line))];
                    tab.set_scroll = Some(top_of(*line).saturating_sub(index) as f32 * line_h);
                    self.want_focus = true;
                }
            }
            if !chain.is_empty() {
                let y = text_rect.top() + chain.len() as f32 * line_h;
                ui.painter().hline(text_rect.left()..=text_rect.right() - 14.0, y, Stroke::new(1.0, theme.border));
            }
            tab.stuck = chain.len();
        }
        if activated {
            self.active = g;
        }
        if touched {
            self.last_input = now;
        }

        for (index, runs) in styled.runs.iter().enumerate() {
            let x = text_rect.right() - 8.0 + index as f32;
            let scale = text_rect.height() / content.y.max(text_rect.height());
            for &(first, end) in runs {
                let y = text_rect.top() + top_of(first) as f32 * line_h * scale;
                let bottom = text_rect.top() + (top_of(end - 1) + 1) as f32 * line_h * scale;
                ui.painter().rect_filled(Rect::from_min_max(pos2(x, y), pos2(x + 2.0, bottom.max(y + 2.0))), CornerRadius::ZERO, theme.mark_styles[index]);
            }
        }
        if minimap_w > 0.0 && !diffed {
            let mm = match left_map {
                true => Rect::from_min_max(body.min, pos2(text_rect.left(), body.bottom())),
                false => Rect::from_min_max(pos2(text_rect.right(), body.top()), body.max),
            };
            let resp = ui.interact(mm, id.with("minimap"), Sense::click_and_drag());
            let p = ui.painter().with_clip_rect(mm);
            p.vline(mm.left(), mm.y_range(), Stroke::new(1.0, ui::with_alpha(theme.border, 0.6)));
            let scale = (mm.height() / total as f32).min(2.0);
            let (count, step) = if scale >= 1.0 { (total, scale) } else { (mm.height() as usize, 1.0) };
            let color = ui::with_alpha(theme.text_dim, 0.4);
            let column_w = 0.75 * char_w / glyph_w;
            let map = Id::new(("minimap_bars", g));
            let key = (secret.is_none() && styled.lines.is_empty()).then(|| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (buf.version, color, [mm.min.x, mm.min.y, mm.max.x, mm.max.y, column_w, ctx.pixels_per_point()].map(f32::to_bits)).hash(&mut hasher);
                hasher.finish()
            });
            let known = ctx.data(|d| d.get_temp::<(Option<u64>, Arc<egui::Mesh>)>(map)).filter(|(at, _)| key.is_some() && *at == key);
            let mut bars = vec![];
            for i in 0..if known.is_some() { 0 } else { count } {
                let line = if scale >= 1.0 { i } else { (i as f32 / scale) as usize };
                if line >= total {
                    break;
                }
                let (mut indent, mut len) = (0, 0);
                let slice = buf.rope.line(line);
                let display = secret.and_then(|_| masked(buf, line, &tab.sels));
                let marked = styled.lines.get(&line);
                let mut columns = [0; 91];
                let mut shown_chars = 0;
                let mut raw = slice.chars();
                let mut bullets = display.as_deref().map(str::chars);
                for c in std::iter::from_fn(|| match &mut bullets { Some(chars) => chars.next(), None => raw.next() }).take_while(|c| *c != '\n').take(90) {
                    let width = buffer::column_width(c);
                    if indent == len && c.is_whitespace() { indent += width; }
                    len += width;
                    if marked.is_some() {
                        shown_chars += 1;
                        columns[shown_chars] = len;
                    }
                }
                if let Some(marked) = marked {
                    let x = mm.left() + 6.0;
                    let y = mm.top() + i as f32 * step;
                    for &(a, b, style) in marked {
                        let (a, b) = (columns[a.min(shown_chars)], columns[b.min(shown_chars)]);
                        if a == b { continue }
                        let r = Rect::from_min_max(pos2(x + a as f32 * column_w, y), pos2(x + b as f32 * column_w, y + step.max(1.0)));
                        bars.push(Shape::rect_filled(r, CornerRadius::ZERO, theme.mark_styles[style as usize]));
                    }
                }
                if indent >= len {
                    continue;
                }
                let y = mm.top() + i as f32 * step;
                let bar = Rect::from_min_max(pos2(mm.left() + 6.0 + indent as f32 * column_w, y), pos2(mm.left() + 6.0 + len as f32 * column_w, y + (step - 0.5).max(1.0)));
                bars.push(Shape::rect_filled(bar, CornerRadius::ZERO, color));
            }
            match (known, key) {
                (Some((_, mesh)), _) => drop(p.add(mesh)),
                (None, None) => p.extend(bars),
                (None, Some(_)) => {
                    let mut mesh = egui::Mesh::default();
                    let mut tessellator = egui::epaint::Tessellator::new(ctx.pixels_per_point(), ctx.tessellation_options(|o| *o), [0, 0], vec![]);
                    bars.into_iter().for_each(|bar| tessellator.tessellate_shape(bar, &mut mesh));
                    mesh.vertices.shrink_to_fit();
                    mesh.indices.shrink_to_fit();
                    let mesh = Arc::new(mesh);
                    ctx.data_mut(|d| d.insert_temp(map, (key, mesh.clone())));
                    p.add(mesh);
                }
            }
            for (line, kind, staged) in changes.iter().flat_map(|c| c.iter()) {
                let color = match kind {
                    LineChange::Added => theme.added,
                    LineChange::Modified => theme.modified,
                    LineChange::Deleted => theme.deleted,
                };
                let color = if *staged { ui::with_alpha(color, 0.4) } else { color };
                let y = mm.top() + *line as f32 * scale;
                let (top, bottom) = if *kind == LineChange::Deleted { (y - 1.0, y + 1.0) } else { (y, y + scale.max(2.0)) };
                p.rect_filled(Rect::from_min_max(pos2(mm.left() + 1.0, top), pos2(mm.left() + 4.0, bottom)), CornerRadius::ZERO, color);
                p.rect_filled(Rect::from_min_max(pos2(mm.right() - 10.0, top), pos2(mm.right() - 6.0, bottom)), CornerRadius::ZERO, color);
            }
            for problem in problems.iter().filter(|d| d.severity <= 2) {
                let y = mm.top() + problem.start.0 as f32 * scale;
                let mark = Rect::from_min_max(pos2(mm.right() - 5.0, y), pos2(mm.right() - 1.0, y + 2.0));
                p.rect_filled(mark, CornerRadius::ZERO, intel::severity_color(theme, problem.severity));
            }
            for (index, runs) in styled.runs.iter().enumerate() {
                let x = mm.right() - 16.0 + index as f32;
                for &(first, end) in runs {
                    let y = mm.top() + first as f32 * scale;
                    let bottom = mm.top() + end as f32 * scale;
                    p.rect_filled(Rect::from_min_max(pos2(x, y), pos2(x + 2.0, bottom.max(y + 2.0))), CornerRadius::ZERO, theme.mark_styles[index]);
                }
            }
            let visible_lines = text_rect.height() / line_h;
            let top_row = scroll_y / line_h;
            let top = mm.top() + (locate((top_row as usize).min(rows - 1)).0 as f32 + top_row.fract()) * scale;
            let slider = Rect::from_min_max(pos2(mm.left() + 1.0, top), pos2(mm.right(), top + (visible_lines * scale).max(12.0)));
            let h = ui::anim(ui, id.with("minimap_hover"), resp.hovered() || resp.dragged());
            p.rect_filled(slider, CornerRadius::ZERO, ui::with_alpha(theme.text, 0.06 + 0.08 * h));
            if (resp.clicked() || resp.dragged())
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let line = (((pos.y - mm.top()) / scale - visible_lines / 2.0).max(0.0) as usize).min(total - 1);
                tab.set_scroll = Some(top_of(line) as f32 * line_h);
            }
        }
        tab.rows.1 = starts;
        if tab.seen.0 != buf.version {
            tab.trail.clear();
            tab.seen = (buf.version, tab.sels.clone());
        } else if !ctx.input(|i| i.pointer.any_down()) && !buffer::same(&tab.seen.1, &tab.sels) {
            let before = std::mem::replace(&mut tab.seen.1, tab.sels.clone());
            tab.trail.push(before);
            let extra = tab.trail.len().saturating_sub(100);
            tab.trail.drain(..extra);
        }
        if let (Some(action), Some(path)) = (bp_action, &path) {
            self.marks.apply(path, action);
        }
        self.tests.clicked = test_click.or(self.tests.clicked.take());
        if let (Some(line), Some(d)) = (toggle_fold, shown.as_mut()) {
            d.opened.push(line);
        } else if let Some(line) = toggle_fold {
            match folds.iter().position(|f| f.0 == line) {
                Some(at) => drop(folds.remove(at)),
                None => folds.extend(opens(line).map(|at| (line, ranges[at].1))),
            }
            folds.sort_unstable();
            evict(buf, folds, &mut tab.sels);
        }

        lang.visible = visible;
        if pressed_text {
            self.intel.dismiss();
        }
        if let Some(path) = &buf.path {
            self.watch_changes(doc_id, path, changes.as_ref().map(|c| c.is_empty()), git.line_base(path), &ctx);
        }
        if let Some(line) = change_click {
            self.open_change_peek(doc_id, buf, tab, line, &ctx);
        }
        if let Some(at) = drop_at {
            let files: Vec<PathBuf> = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)).iter().map(|f| f.path().to_path_buf()).collect();
            tab.sels = vec![Sel::caret(at)];
            buf.insert_text(&mut tab.sels, &md_insert::links(buf.path.as_deref().and_then(Path::parent), &files));
            tab.reveal = tab.sels.last().map(|s| s.head);
        }
        if let Some(intel::LensClick::Server(index)) = lens_open
            && let Some((lens, _)) = lang.code_lens.get(index)
        {
            self.intel.queued.push(Queued::Lens(doc_id, lens.clone()));
        }
        if let Some(intel::LensClick::Cell(line, which)) = lens_open {
            tab.sels = vec![Sel::caret(buf.line_start(line))];
            pending.push(match which {
                0 => Command::InteractiveRunCell,
                1 => Command::InteractiveRunAbove,
                _ => Command::InteractiveRunBelow,
            });
        }
        if let Some(intel::LensClick::Http(line)) = lens_open {
            tab.sels = vec![Sel::caret(buf.line_start(line))];
            pending.push(Command::RestRequest);
        }
        if bulb_click && let Some((_, actions)) = &lang.bulb {
            self.intel.show_actions(doc_id, actions.clone());
            self.want_focus = true;
        }
        if let Some(intel::LensClick::Own(index, impls)) = lens_open
            && let Some(lens) = lang.lens.get(index)
            && let Some(found) = if impls { &lens.impls } else { &lens.refs }
        {
            let title = if impls { "Implementations" } else { "References" };
            self.intel.queued.push(Queued::Peek(doc_id, from_lsp(buf, (lens.symbol.line, lens.symbol.col)), title, found.clone()));
        }
        if linking {
            self.asm.over(doc_id, linked_over, &ctx);
        }
        self.track_hover(over_spell.or(over_word).or(over_problem), over_spell, g, doc_id, buf, lang, now, &ctx);
        let debug_word = over_word.filter(|(a, _)| masked(buf, buf.line_of(*a), &tab.sels).is_none()).and_then(|(a, b)| {
            let line = buf.line_of(a);
            let start = buf.line_start(line);
            crate::debug::hover_expression(&buf.line_text(line), a - start, b - start)
        });
        crate::debug::hover_ui(&ctx, theme, &mut self.marks, (g, doc_id), debug_word, now);
        let hover_line = self.intel.hover.as_ref().filter(|h| h.doc == doc_id).and_then(|h| masked(buf, buf.line_of(h.word.0.min(buf.len())), &tab.sels));
        self.hover_ui(&ctx, theme, &font, g, doc_id, hover_at, line_h, hover_line.as_deref());
        if pick_caret && picked.is_none() {
            self.banner = notice("There is no color value at the cursor.".into());
        }
        self.picker_ui(&ctx, theme, (g, doc_id), buf, tab, picked, lang.colors.is_some());
        if is_active {
            self.popups(ui, theme, doc_id, buf, tab, caret_at, line_h, &font);
        }
        if let Some(at) = caret_at.filter(|_| has_focus && !vim_block) {
            ui::ime(ui, Rect::from_min_size(at, vec2(char_w, line_h)), &composing, &font, theme);
        }
        self.chat_ui(ui, theme, (doc_id, is_active), buf, tab, text_rect, (out.state.offset, gutter_w, line_h), (&font, style));
        if let (Some(top), Some((_, size, _))) = (zone_y, zone) {
            let rect = Rect::from_min_size(pos2(text_rect.left(), top), vec2(text_rect.width(), size as f32 * line_h));
            ui.scope_builder(UiBuilder::new().max_rect(text_rect), |ui| {
                ui.set_clip_rect(text_rect.intersect(ui.clip_rect()));
                match peek_line {
                    Some(_) => self.peek_ui(ui, theme, (&font, style), rect, doc_id),
                    None => self.change_peek_ui(ui, theme, &font, style, rect, doc_id, buf, pending),
                }
            });
        }

        let find_t = ui::anim(ui, Id::new(("editor_find", g)), find_open);
        if find_t > 0.0 && is_active {
            self.find_ui(ui, text_rect, find_t, theme, buf, tab);
        }

        if is_active && let Some(mut text) = self.goto.take() {
            let rect = Rect::from_min_size(pos2(text_rect.center().x - 160.0, body.top() + 8.0), vec2(320.0, 34.0));
            ui.painter().rect(rect, CornerRadius::same(6), theme.raised, Stroke::new(1.0, theme.accent), StrokeKind::Inside);
            let hint = format!("Go to line (1 - {total}), optional :column");
            let resp = ui.put(rect.shrink(6.0), TextEdit::singleline(&mut text).hint_text(hint).frame(egui::Frame::NONE).desired_width(f32::INFINITY));
            if self.goto_focus {
                resp.request_focus();
                self.goto_focus = false;
            }
            if resp.has_focus() {
                self.focused = true;
            }
            if resp.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    let mut parts = text.split(':').map(|p| p.trim().parse::<usize>().ok());
                    if let Some(Some(line)) = parts.next() {
                        let line = line.clamp(1, total) - 1;
                        let column = parts.next().flatten().unwrap_or(1).max(1) - 1;
                        let pos = buf.line_start(line) + column.min(buf.line_len(line));
                        tab.sels = vec![Sel::caret(pos)];
                        tab.reveal = Some(pos);
                    }
                }
                self.want_focus = true;
            } else {
                self.goto = Some(text);
            }
        }

        self.bars(ui, theme, (body, text_rect.right()), is_active, (doc, tab), pending);
        tab.diff = shown;
        tab.merge = merging;
    }
}
