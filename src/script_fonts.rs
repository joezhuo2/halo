use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId, Shape};
use skrifa::MetadataProvider;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Default)]
struct Loaded {
    fonts: Vec<(String, Arc<FontData>)>,
    failed: HashSet<u32>,
}

const BASELINE: f32 = 0.35;

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);

#[derive(Default)]
pub struct ScriptFonts {
    seen: HashSet<char>,
}

impl egui::Plugin for ScriptFonts {
    fn debug_name(&self) -> &'static str { "Halo fonts for other scripts" }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let mut new = vec![];
        output.shapes.iter().for_each(|s| self.collect(&s.shape, &mut new));
        if new.is_empty() {
            return;
        }
        let ids = [FontId::monospace(crate::ui::BODY), FontId::proportional(crate::ui::BODY)];
        ctx.fonts_mut(|f| new.retain(|c| !ids.iter().all(|id| f.has_glyph(id, *c))));
        if new.is_empty() {
            return;
        }
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
            let loaded = loaded.get_or_insert_default();
            let known = loaded.fonts.len();
            loaded.find(new, &ctx.fonts(|f| f.definitions().clone()));
            if loaded.fonts.len() > known {
                for (name, data) in &loaded.fonts[known..] {
                    let families = families().map(|family| egui::epaint::text::InsertFontFamily { family, priority: egui::epaint::text::FontPriority::Lowest });
                    ctx.add_font(egui::epaint::text::FontInsert { name: name.clone(), data: FontData::clone(data), families: families.into() });
                }
                ctx.request_repaint();
            }
        });
    }
}

impl ScriptFonts {
    fn collect(&mut self, shape: &Shape, new: &mut Vec<char>) {
        match shape {
            Shape::Text(text) if !text.galley.job.text.is_ascii() => {
                new.extend(text.galley.job.text.chars().filter(|c| wanted(*c) && self.seen.insert(*c)));
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|s| self.collect(s, new)),
            _ => {}
        }
    }
}

impl Loaded {
    fn find(&mut self, mut chars: Vec<char>, base: &FontDefinitions) {
        chars.sort_by_key(|c| (han(*c), *c));
        let covered = |family: &FontFamily, c: char| base.families.get(family).is_some_and(|names| names.iter().filter_map(|n| base.font_data.get(n)).any(|d| covers(d, c)));
        for c in chars {
            let done = self.fonts.iter().any(|(_, data)| covers(data, c));
            if done || self.failed.contains(&(c as u32 >> 8)) || families()[..2].iter().all(|family| covered(family, c)) {
                continue;
            }
            match candidates(c).into_iter().find_map(|(path, index)| load(&path, index, c)) {
                Some(font) => self.fonts.push(font),
                None => _ = self.failed.insert(c as u32 >> 8),
            }
        }
    }
}

fn families() -> [FontFamily; 3] {
    [FontFamily::Monospace, FontFamily::Proportional, FontFamily::Name("terminal".into())]
}

fn wanted(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{80}'..='\u{ff}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{e000}'..='\u{f8ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fff9}'..='\u{ffff}' | '\u{e0000}'..) && !c.is_ascii()
}

fn han(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{303f}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}' | '\u{20000}'..='\u{3ffff}')
}

fn covers(data: &FontData, c: char) -> bool {
    skrifa::FontRef::from_index(&data.font, data.index).is_ok_and(|font| font.charmap().map(c).is_some_and(|glyph| glyph.to_u32() != 0))
}

fn load(path: &str, index: u32, c: char) -> Option<(String, Arc<FontData>)> {
    let mut data = FontData::from_owned(std::fs::read(path).ok()?);
    data.index = index;
    let covered = covers(&data, c);
    let shift = skrifa::FontRef::from_index(&data.font, index).ok().map(|font| {
        let m = font.metrics(skrifa::instance::Size::new(1.0), skrifa::instance::LocationRef::default());
        BASELINE - (m.ascent - (m.ascent - m.descent + m.leading) / 2.0)
    });
    data.tweak.y_offset_factor = shift?;
    covered.then(|| (format!("{path}#{index}"), Arc::new(data)))
}

pub fn add_to(fonts: &mut FontDefinitions) {
    let loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    for (name, data) in loaded.iter().flat_map(|l| &l.fonts) {
        fonts.font_data.insert(name.clone(), data.clone());
        for family in families() {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }
}

#[cfg(windows)]
fn candidates(c: char) -> Vec<(String, u32)> {
    let names: &[&str] = match c {
        '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff61}'..='\u{ff9f}' => &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"],
        '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{a960}'..='\u{a97f}' | '\u{ac00}'..='\u{d7ff}' => &["malgun.ttf"],
        '\u{3100}'..='\u{312f}' | '\u{31a0}'..='\u{31bf}' => &["msjh.ttc", "msyh.ttc"],
        c if han(c) => &["msyh.ttc", "msjh.ttc", "YuGothM.ttc", "msgothic.ttc", "simsun.ttc", "simsunb.ttf", "SimsunExtG.ttf"],
        '\u{900}'..='\u{dff}' | '\u{1cd0}'..='\u{1cff}' | '\u{a8e0}'..='\u{a8ff}' => &["Nirmala.ttc", "Nirmala.ttf"],
        '\u{e00}'..='\u{eff}' | '\u{1780}'..='\u{17ff}' | '\u{19e0}'..='\u{19ff}' => &["LeelawUI.ttf", "leelawad.ttf"],
        '\u{f00}'..='\u{fff}' => &["himalaya.ttf"],
        '\u{1000}'..='\u{109f}' | '\u{a9e0}'..='\u{a9ff}' | '\u{aa60}'..='\u{aa7f}' => &["mmrtext.ttf"],
        '\u{1800}'..='\u{18af}' => &["monbaiti.ttf"],
        _ => &["segoeui.ttf", "seguisym.ttf", "seguiemj.ttf", "ebrima.ttf", "gadugi.ttf", "seguihis.ttf", "msyh.ttc"],
    };
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    names.iter().map(|name| (format!("{dir}\\Fonts\\{name}"), 0)).collect()
}

#[cfg(target_os = "macos")]
fn candidates(c: char) -> Vec<(String, u32)> {
    let first: &[&str] = match c {
        '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff61}'..='\u{ff9f}' => &["/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"],
        '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{a960}'..='\u{a97f}' | '\u{ac00}'..='\u{d7ff}' => &["/System/Library/Fonts/AppleSDGothicNeo.ttc"],
        c if han(c) => &["/System/Library/Fonts/Hiragino Sans GB.ttc", "/System/Library/Fonts/PingFang.ttc", "/System/Library/Fonts/STHeiti Light.ttc"],
        _ => &[],
    };
    let rest = ["/System/Library/Fonts/Supplemental/Arial Unicode.ttf", "/Library/Fonts/Arial Unicode.ttf", "/System/Library/Fonts/Apple Symbols.ttf"];
    first.iter().chain(&rest).map(|path| (path.to_string(), 0)).collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn candidates(c: char) -> Vec<(String, u32)> {
    let find = |family: &str| {
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", &format!("{family}:charset={:x}", c as u32)]).output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        let (path, index) = text.split_once('\n')?;
        Some((path.to_owned(), index.trim().parse::<u32>().unwrap_or(0) & 0xffff))
    };
    ["sans-serif", ""].into_iter().filter_map(find).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_for_characters_that_a_font_can_show() {
        assert!("日한あعไ→😀".chars().all(wanted));
        assert!(!"aé\n\t\u{200d}\u{fe0f}\u{e123}\u{feff}\u{202e}".chars().any(wanted));
    }

    #[test]
    fn text_in_another_script_gets_a_system_font() {
        let has = |c: char| candidates(c).into_iter().any(|(path, index)| load(&path, index, c).is_some());
        let text: String = "日あ한ไع".chars().filter(|c| has(*c)).collect();
        let ctx = egui::Context::default();
        ctx.plugin_or_default::<ScriptFonts>();
        ctx.set_fonts(crate::theme::fonts("", ""));
        let shown = || {
            ctx.run_ui(Default::default(), |ui| _ = ui.label(&text)).textures_delta.clear();
            [FontId::monospace(13.0), FontId::proportional(crate::ui::BODY), FontId::new(13.0, FontFamily::Name("terminal".into()))].iter().all(|id| ctx.fonts_mut(|f| f.has_glyphs(id, &text)))
        };
        let start = std::time::Instant::now();
        while !shown() {
            assert!(start.elapsed().as_secs() < 30, "{text}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let again = crate::theme::fonts("", "");
        assert!(text.chars().all(|c| again.font_data.values().any(|data| covers(data, c))));
    }
}
