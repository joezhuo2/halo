use super::*;

pub(super) fn outline_order(symbols: &[lsp::Symbol], sort: u8) -> Vec<usize> {
    let key = |i: usize| {
        let s = &symbols[i];
        match sort {
            1 => (0, s.name.to_lowercase(), i),
            2 => (s.kind, s.name.to_lowercase(), i),
            _ => (0, String::new(), i),
        }
    };
    let mut stack = vec![];
    let paths: Vec<Vec<_>> = symbols
        .iter()
        .enumerate()
        .map(|(i, s)| {
            stack.truncate(s.depth);
            stack.push(i);
            stack.iter().map(|&j| key(j)).collect()
        })
        .collect();
    let mut order: Vec<usize> = (0..symbols.len()).collect();
    order.sort_by(|a, b| paths[*a].cmp(&paths[*b]));
    order
}

pub(crate) fn outline(
    ui: &mut Ui,
    theme: &Theme,
    symbols: Option<(&[lsp::Symbol], usize)>,
    active: bool,
    loading: bool,
    session: &mut Session,
    cmds: &mut Vec<Command>,
) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let rect = ui::section(ui, theme, "OUTLINE", &mut session.outline).on_hover_text("Symbols of the active file, from its language server").rect;
    if session.outline {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(20.0, 20.0))));
        child.spacing_mut().button_padding = vec2(3.0, 2.0);
        child
            .menu_button(RichText::new(ui::icons::SORT_ASCENDING).size(ui::BODY).color(theme.text_dim), |ui| {
                ui.set_min_width(160.0);
                ui::menu_pad(ui);
                for (value, label) in [(0, "Sort By: Position"), (1, "Sort By: Name"), (2, "Sort By: Kind")] {
                    if ui.radio(session.outline_sort == value, label).clicked() {
                        session.outline_sort = value;
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text("Sort Outline");
    }
    if loading {
        ui::spinner(ui, pos2(rect.right() - 36.0, rect.center().y), 5.0, theme.text_dim);
    }
    if ui.available_height() < 1.0 {
        return;
    }
    let Some((symbols, line)) = symbols else {
        return match (active, loading) {
            (false, _) => note(ui, theme, "No active editor."),
            (true, true) => ui::skeleton(ui, theme, 4),
            _ => note(ui, theme, "No symbols found in this file."),
        };
    };
    let current = symbols.iter().rposition(|s| s.line <= line && line <= s.end_line);
    let order = outline_order(symbols, session.outline_sort);
    let followed = Id::new("outline_followed");
    let seen = current.map(|c| (c, symbols.len()));
    let reveal = current.filter(|_| ui.data(|d| d.get_temp(followed)) != seen);
    ui.data_mut(|d| d.insert_temp(followed, seen));
    ScrollArea::vertical().id_salt("outline").auto_shrink(false).show_rows(ui, 22.0, symbols.len(), |ui, range| {
        if let Some(row) = reveal.and_then(|c| order.iter().position(|&i| i == c)) {
            let top = ui.cursor().top() + (row as f32 - range.start as f32) * 22.0;
            ui.scroll_to_rect(egui::Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(1.0, 22.0)), None);
        }
        for (index, symbol) in order[range.clone()].iter().map(|&i| (i, &symbols[i])) {
            let (r, row) = ui::row(ui, theme, 22.0, Sense::click(), current == Some(index));
            ui::tree_item(ui, &row, &symbol.name, current == Some(index), symbol.depth, None);
            let x = r.left() + 12.0 + symbol.depth as f32 * 12.0;
            ui.painter().with_clip_rect(r).text(pos2(x, r.center().y), Align2::LEFT_CENTER, lsp::symbol_icon(symbol.kind), FontId::proportional(ui::BODY), theme.accent);
            ui::fit(ui, pos2(x + 20.0, r.center().y), Align2::LEFT_CENTER, &symbol.name, FontId::proportional(ui::BODY), theme.text, r.right() - 12.0 - x - 20.0);
            if row.clicked() {
                cmds.push(Command::GoTo(symbol.line + 1, symbol.col + 1));
            }
        }
    });
}
