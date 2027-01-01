use super::{Config, Vars, substitute};
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, Align2, EventFilter, FontId, Id, Key, Modifiers, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, pos2, vec2};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

const ROW: f32 = 24.0;
const SHOWN: f32 = 8.0;

pub type Answers = HashMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text { default: String, password: bool },
    Pick { options: Vec<(String, String)>, at: usize },
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    id: String,
    description: String,
    kind: Kind,
}

impl Input {
    pub fn name(&self) -> String {
        format!("input:{}", self.id)
    }

    pub fn secret(&self) -> bool {
        matches!(self.kind, Kind::Text { password: true, .. })
    }
}

pub fn parse(inputs: &Value) -> Vec<Input> {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Number(_) | Value::Bool(_) => value.to_string(),
        _ => String::new(),
    };
    let input = |item: &Value| {
        let default = text(&item["default"]);
        let option = |option: &Value| match option {
            Value::Object(pair) => {
                let value = text(pair.get("value")?);
                Some((pair.get("label").map(text).filter(|label| !label.is_empty()).unwrap_or_else(|| value.clone()), value))
            }
            other => Some((text(other), text(other))),
        };
        let kind = match item["type"].as_str().unwrap_or_default() {
            "promptString" => Kind::Text { default, password: item["password"] == true },
            "pickString" => {
                let options: Vec<(String, String)> = item["options"].as_array().into_iter().flatten().filter_map(option).collect();
                let at = options.iter().position(|(_, value)| *value == default).unwrap_or(0);
                Kind::Pick { options, at }
            }
            other => Kind::Other(other.to_owned()),
        };
        Some(Input { id: item["id"].as_str()?.to_owned(), description: text(&item["description"]), kind })
    };
    inputs.as_array().into_iter().flatten().filter_map(input).collect()
}

fn names(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("${").filter_map(|(at, _)| text[at + 2..].split_once('}')).map(|(name, _)| name).filter(|name| name.starts_with("input:") || name.starts_with("config:"))
}

pub fn first(text: &str) -> Option<&str> {
    names(text).next()
}

fn needed(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            for name in names(text) {
                if !out.iter().any(|known| known == name) {
                    out.push(name.to_owned());
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| needed(item, out)),
        Value::Object(map) => map.values().for_each(|item| needed(item, out)),
        _ => {}
    }
}

pub fn fill(text: &str, answers: &Answers) -> Result<String, String> {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some((head, tail)) = rest.split_once("${") {
        out.push_str(head);
        match tail.split_once('}').filter(|(name, _)| name.starts_with("input:") || name.starts_with("config:")) {
            Some((name, after)) => {
                out.push_str(answers.get(name).ok_or_else(|| format!("Halo cannot fill in ${{{name}}}"))?);
                rest = after;
            }
            None => {
                out.push_str("${");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

pub fn list_key(key: &str) -> bool {
    key == "args" || key.ends_with("Args") || key.ends_with("Flags")
}

pub fn words(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quote, mut rest) = (vec![], None::<String>, None, text);
    while let Some(c) = rest.chars().next() {
        let mut len = c.len_utf8();
        if rest.starts_with("${") {
            len = rest.find('}').map_or(rest.len(), |end| end + 1);
            word.get_or_insert_default().push_str(&rest[..len]);
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '"' | '\'') {
            quote = Some(c);
            word.get_or_insert_default();
        } else if quote.is_none() && c.is_whitespace() {
            out.extend(word.take());
        } else {
            word.get_or_insert_default().push(c);
        }
        rest = &rest[len..];
    }
    out.extend(word);
    out
}

pub struct Job {
    pub config: Config,
    pub vars: Vars,
}

struct Question {
    source: PathBuf,
    name: String,
    title: String,
    description: String,
    kind: Kind,
}

pub struct Asking {
    pub jobs: Vec<Job>,
    pub task: Option<String>,
    pub group: Option<String>,
    pub no_debug: bool,
    questions: Vec<Question>,
    answers: HashMap<(PathBuf, String), String>,
    text: String,
    focus: bool,
    reveal: bool,
}

impl Asking {
    pub fn new(jobs: Vec<Job>, no_debug: bool, group: Option<String>, task: Option<String>, setting: impl Fn(&Config, &str) -> Option<Value>) -> Result<Self, String> {
        let (mut questions, mut answers) = (Vec::<Question>::new(), HashMap::new());
        for Job { config, vars } in &jobs {
            let failed = |error: String| format!("\"{}\" was not started: {error}", config.name);
            let mut raw = Value::Object(config.raw.clone());
            let mut wanted = vec![];
            needed(&raw, &mut wanted);
            let blank = wanted.iter().map(|name| (name.clone(), String::new())).collect();
            substitute(&mut raw, vars, &blank).map_err(failed)?;
            for name in wanted {
                let key = (config.source.clone(), name);
                if answers.contains_key(&key) || questions.iter().any(|q| (&q.source, &q.name) == (&key.0, &key.1)) {
                    continue;
                }
                let (description, kind) = match key.1.split_once(':') {
                    Some(("config", name)) => match setting(config, name) {
                        Some(Value::String(value)) => {
                            answers.insert(key, value);
                            continue;
                        }
                        Some(value @ (Value::Number(_) | Value::Bool(_))) => {
                            answers.insert(key, value.to_string());
                            continue;
                        }
                        _ => (format!("The setting \"{name}\" has no value Halo can use. Enter one for this launch."), Kind::Text { default: String::new(), password: false }),
                    },
                    _ => {
                        let id = key.1.trim_start_matches("input:");
                        let input = config.inputs.iter().find(|input| input.id == id).ok_or_else(|| failed(format!("launch.json has no input with the id \"{id}\"")))?;
                        match &input.kind {
                            Kind::Pick { options, .. } if options.is_empty() => return Err(failed(format!("the input \"{id}\" has no options to pick from"))),
                            Kind::Other(kind) if kind == "command" => {
                                return Err(failed(format!("the input \"{id}\" runs an editor command, which Halo does not do. Use promptString or pickString instead.")));
                            }
                            Kind::Other(kind) => return Err(failed(format!("the input \"{id}\" has the type \"{kind}\", which Halo does not know. Use promptString or pickString."))),
                            kind => (if input.description.is_empty() { id.to_owned() } else { input.description.clone() }, kind.clone()),
                        }
                    }
                };
                questions.push(Question { source: key.0, name: key.1, title: config.name.clone(), description, kind });
            }
        }
        questions.reverse();
        let mut asking = Self { jobs, task, group, no_debug, questions, answers, text: String::new(), focus: true, reveal: true };
        asking.begin();
        Ok(asking)
    }

    fn begin(&mut self) {
        (self.focus, self.reveal) = (true, true);
        self.text = match self.questions.last().map(|q| &q.kind) {
            Some(Kind::Text { default, .. }) => default.clone(),
            _ => String::new(),
        };
    }

    pub fn done(&self) -> bool {
        self.questions.is_empty()
    }

    pub fn masked(&self) -> bool {
        matches!(self.questions.last().map(|q| &q.kind), Some(Kind::Text { password: true, .. }))
    }

    pub fn answers(&self, config: &Config) -> Answers {
        self.answers.iter().filter(|((source, _), _)| *source == config.source).map(|((_, name), value)| (name.clone(), value.clone())).collect()
    }

    fn accept(&mut self) {
        let Some(question) = self.questions.pop() else { return };
        let value = match question.kind {
            Kind::Pick { mut options, at } => options.swap_remove(at).1,
            _ => std::mem::take(&mut self.text),
        };
        self.answers.insert((question.source, question.name), value);
        self.begin();
    }

    pub fn ui(&mut self, ctx: &egui::Context, theme: &Theme) -> bool {
        let last = self.questions.len() == 1;
        let field = Id::new("debug_input_field");
        let Some(question) = self.questions.last_mut() else { return true };
        let (text, focus, reveal) = (&mut self.text, &mut self.focus, &mut self.reveal);
        let mut choice = None;
        let modal = ui::modal(ctx, "debug_input", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(380.0);
            ui.heading(&question.title);
            let label = ScrollArea::vertical().id_salt("debug_input_text").max_height(84.0).show(ui, |ui| ui.label(RichText::new(&question.description).color(theme.text_dim))).inner;
            ui.add_space(6.0);
            match &mut question.kind {
                Kind::Pick { options, at } => {
                    if pick(ui, theme, field, options, at, std::mem::take(focus), reveal) {
                        choice = Some(true);
                    }
                }
                Kind::Text { password, .. } => {
                    let edit = TextEdit::singleline(text).id(field).password(*password).margin(ui::FIELD).desired_width(f32::INFINITY);
                    let resp = ui.add(edit).labelled_by(label.id);
                    if std::mem::take(focus) {
                        resp.request_focus();
                    }
                }
                Kind::Other(_) => {}
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, if last { "Start" } else { "Next" }, true) {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        let choice = choice.or(modal.should_close().then_some(false));
        if choice.is_some() {
            ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(field));
            ctx.request_repaint();
        }
        if choice == Some(true) {
            self.accept();
        }
        choice == Some(false)
    }
}

fn pick(ui: &mut Ui, theme: &Theme, id: Id, options: &[(String, String)], at: &mut usize, focus: bool, reveal: &mut bool) -> bool {
    let (mut chosen, count) = (false, options.len());
    let room = (ui.ctx().content_rect().height() - ui.min_rect().height() - 120.0) / ROW;
    let size = vec2(ui.available_width(), (count as f32).min(SHOWN).min(room.floor().max(2.0)) * ROW);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::focusable_noninteractive());
    let resp = resp.with_new_rect(rect);
    let list = ui.interact(rect, id, Sense::focusable_noninteractive()).union(resp);
    if focus {
        ui.memory_mut(|m| m.request_focus(id));
    }
    if ui.memory(|m| m.has_focus(id)) {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { vertical_arrows: true, ..Default::default() }));
        let before = *at;
        ui.input_mut(|i| {
            *at = (*at + i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown)).min(count - 1);
            *at = at.saturating_sub(i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp));
            if i.consume_key(Modifiers::NONE, Key::Home) {
                *at = 0;
            }
            if i.consume_key(Modifiers::NONE, Key::End) {
                *at = count - 1;
            }
        });
        *reveal |= *at != before;
    }
    ui::item(ui, &list, ui::Role::List, &options[*at].0, false);
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.shrink_clip_rect(rect);
        ScrollArea::vertical().id_salt("debug_input_list").auto_shrink(false).show_viewport(ui, |ui, view| {
            let (origin, width) = (ui.max_rect().min, ui.available_width());
            ui.set_height(count as f32 * ROW);
            let line = |i: usize| Rect::from_min_size(origin + vec2(0.0, i as f32 * ROW), vec2(width, ROW));
            if std::mem::take(reveal) {
                ui.scroll_to_rect_animation(line(*at), None, egui::style::ScrollAnimation::none());
            }
            for (i, (label, _)) in options.iter().enumerate().take((view.bottom() / ROW).ceil() as usize).skip((view.top() / ROW) as usize) {
                let row = line(i);
                let resp = ui.interact(row, id.with(i), Sense::CLICK);
                ui::row_bg(ui, theme, row, resp.id, resp.hovered(), i == *at);
                ui::list_item(ui, &resp, label, i == *at, (i, count));
                ui::fit(ui, pos2(row.left() + 8.0, row.center().y), Align2::LEFT_CENTER, label, FontId::proportional(ui::BODY), theme.text, width - 16.0);
                if resp.clicked() {
                    *at = i;
                    ui.memory_mut(|m| m.request_focus(id));
                }
                chosen |= resp.double_clicked();
            }
        });
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inputs_are_read_as_vs_code_writes_them() {
        let inputs = parse(&json!([
            {"id": "a", "type": "promptString", "description": "A name", "default": "x", "password": true},
            {"id": "b", "type": "pickString", "options": ["one", {"label": "Two", "value": "2"}, {"value": "3"}], "default": "2"},
            {"id": "c", "type": "command", "command": "x"},
            {"type": "promptString"},
        ]));
        let options = [("one", "one"), ("Two", "2"), ("3", "3")].map(|(a, b)| (a.to_owned(), b.to_owned())).to_vec();
        assert_eq!(inputs.iter().map(|i| &i.kind).collect::<Vec<_>>(), [
            &Kind::Text { default: "x".into(), password: true }, &Kind::Pick { options, at: 1 }, &Kind::Other("command".into()),
        ]);
        assert_eq!((inputs[0].id.as_str(), inputs[0].description.as_str()), ("a", "A name"));
    }

    #[test]
    fn answers_are_put_in_once_and_never_read_again() {
        let answers = Answers::from([("input:a".to_owned(), "${input:b} ${file}".to_owned()), ("input:b".to_owned(), "no".to_owned())]);
        assert_eq!(fill("x ${input:a} ${other} ${", &answers).unwrap(), "x ${input:b} ${file} ${other} ${");
        assert_eq!(fill("${config:a.b}", &answers), Err("Halo cannot fill in ${config:a.b}".into()));
        assert_eq!(words(r#"--name "a b" ${input:my id} '' --x='${input:a} c'"#), ["--name", "a b", "${input:my id}", "", "--x=${input:a} c"]);
    }
}
