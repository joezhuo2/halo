use super::image_view::{self, Decoded};
use crate::terminal_links::{self, Target};
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, ColorImage, RichText, Sense, TextureHandle, TextureOptions, Ui, vec2};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

const MAX_BYTES: u64 = 20 << 20;
const KEEP: usize = 8;
const SIDE: f32 = 300.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    File(PathBuf),
    Data(String, bool),
}

enum State {
    Loading(Receiver<Result<Decoded, String>>),
    Ready(TextureHandle, [u32; 2], u64),
    Large(u64),
    Failed(String),
}

#[derive(Default)]
pub(super) struct Previews {
    items: Vec<(Source, State)>,
}

fn file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = if cfg!(windows) { rest.trim_start_matches('/') } else { rest };
    Some(PathBuf::from(super::markdown::unescape(rest)))
}

pub(super) fn target(text: &str, column: usize, dir: Option<&Path>, root: Option<&Path>) -> Option<Source> {
    let byte = text.char_indices().nth(column).map_or(text.len(), |c| c.0);
    let mut from = 0;
    while let Some(at) = text[from..].find("data:image/").map(|i| from + i) {
        let Some(comma) = text[at..].find(";base64,") else { break };
        let body = at + comma + 8;
        let end = body + text[body..].find(|c: char| !(c.is_ascii_alphanumeric() || "+/=".contains(c))).unwrap_or(text.len() - body);
        if (at..end).contains(&byte) {
            return Some(Source::Data(text[body..end].to_owned(), text[at + 11..].starts_with("svg")));
        }
        from = end.max(at + 1);
    }
    let near = |p: &Path| !crate::wsl::network(p) || [dir, root].into_iter().flatten().any(|base| base.components().next() == p.components().next());
    let image = |p: &Path| image_view::is_image(p) && near(p) && p.is_file();
    let home = dirs::home_dir();
    for base in [dir, root] {
        let found = terminal_links::find(text, base, home.as_deref(), image).into_iter().find(|l| l.start <= column && column < l.end);
        match found.map(|l| l.target) {
            Some(Target::File(path, _)) => return Some(Source::File(path)),
            Some(Target::Url(url)) => return file_url(&url).filter(|p| image(p)).map(Source::File),
            None => {}
        }
    }
    None
}

fn shrink(done: Decoded) -> Decoded {
    let [w, h] = done.image.size;
    let scale = (2.0 * SIDE / w.max(h) as f32).min(1.0);
    let Some(raw) = image::RgbaImage::from_raw(w as u32, h as u32, done.image.as_raw().to_vec()).filter(|_| scale < 1.0) else { return done };
    let (nw, nh) = (((w as f32 * scale) as u32).max(1), ((h as f32 * scale) as u32).max(1));
    let small = image::imageops::resize(&raw, nw, nh, image::imageops::FilterType::Triangle);
    Decoded { image: ColorImage::from_rgba_premultiplied([nw as usize, nh as usize], small.as_raw()), ..done }
}

fn load(source: &Source, ctx: &egui::Context) -> State {
    if let Source::File(path) = source
        && let Some(len) = std::fs::metadata(path).ok().map(|m| m.len()).filter(|len| *len > MAX_BYTES)
    {
        return State::Large(len);
    }
    let (tx, rx) = channel();
    let (source, ctx) = (source.clone(), ctx.clone());
    std::thread::spawn(move || {
        let decoded = match &source {
            Source::File(path) => image_view::decode(path),
            Source::Data(body, svg) => crate::debug::base64(body).ok_or_else(|| "The image data is not valid base64.".to_owned()).and_then(|bytes| image_view::decode_bytes(&bytes, *svg)),
        };
        let _ = tx.send(decoded.map(shrink));
        ctx.request_repaint();
    });
    State::Loading(rx)
}

impl Previews {
    pub(super) fn ready(&self, source: &Source) -> bool {
        self.items.iter().any(|(s, state)| s == source && !matches!(state, State::Loading(_)))
    }

    #[cfg(test)]
    pub(super) fn size(&self, source: &Source) -> Option<[u32; 2]> {
        self.items.iter().find(|i| i.0 == *source).and_then(|i| if let State::Ready(_, size, _) = i.1 { Some(size) } else { None })
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, theme: &Theme, source: &Source) {
        let item = match self.items.iter().position(|i| i.0 == *source) {
            Some(at) => self.items.remove(at),
            None => (source.clone(), load(source, ui.ctx())),
        };
        self.items.push(item);
        if self.items.len() > KEEP {
            self.items.remove(0);
        }
        let state = &mut self.items.last_mut().unwrap().1;
        if let State::Loading(rx) = state {
            match rx.try_recv() {
                Ok(Ok(done)) => *state = State::Ready(ui.ctx().load_texture("image_hover", done.image, TextureOptions::LINEAR), done.size, done.bytes),
                Ok(Err(error)) => *state = State::Failed(error),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => *state = State::Failed("The image could not be read.".into()),
            }
        }
        let dim = |text: String| RichText::new(text).size(ui::NOTE).color(theme.text_dim);
        match state {
            State::Loading(_) => {
                let (r, _) = ui.allocate_exact_size(vec2(120.0, 90.0), Sense::hover());
                ui::spinner(ui, r.center(), 10.0, theme.text_dim);
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
            State::Ready(tex, size, bytes) => {
                let shown = tex.size_vec2();
                let fit = (SIDE / shown.x).min(SIDE / shown.y).min(1.0);
                ui.add(egui::Image::new((tex.id(), shown * fit)));
                ui.label(dim(format!("{} x {}   {}", size[0], size[1], image_view::size_label(*bytes))));
            }
            State::Large(bytes) => {
                ui.label(dim(format!("Image, {} (too large to preview)", image_view::size_label(*bytes))));
            }
            State::Failed(error) => {
                ui.label(dim(error.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-image-hover-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("img")).unwrap();
        image::RgbaImage::from_pixel(5, 3, image::Rgba([200, 10, 10, 255])).save(dir.join("img/a.png")).unwrap();
        dir
    }

    #[test]
    fn finds_image_paths_in_every_syntax() {
        let dir = folder();
        let sub = dir.join("img");
        let at = |text: &str, dir: Option<&Path>, root: Option<&Path>| target(&text.replace('|', ""), text.find('|').unwrap(), dir, root);
        let png = Some(Source::File(dir.join("img/a.png")));
        assert_eq!(at("![logo](img/|a.png)", Some(&dir), None), png);
        assert_eq!(at("<img src=\"img/a|.png\">", Some(&dir), None), png);
        assert_eq!(at("background: url(img/a.p|ng);", Some(&dir), None), png);
        assert_eq!(at("background: url('./img/|a.png');", Some(&dir), None), png);
        assert_eq!(at("let p = \"a.pn|g\";", Some(&sub), Some(&dir)), png);
        assert_eq!(at("see img/a.pn|g here", Some(&sub), Some(&dir)), png);
        let absolute = dir.join("img/a.png").to_string_lossy().replace('\\', "/");
        assert_eq!(at(&format!("x {}|g", &absolute[..absolute.len() - 1]), None, None), png);
        let url = if cfg!(windows) { format!("file:///{absolute}") } else { format!("file://{absolute}") };
        assert_eq!(at(&format!("[a]({}|g)", &url[..url.len() - 1]), None, None), png);
        assert_eq!(at("x = \"data:image/png;base64,iVBO|Rw0K\"", None, None), Some(Source::Data("iVBORw0K".into(), false)));
        assert_eq!(at("src/main.rs| and img/missing.png", Some(&dir), None), None);
        assert_eq!(at("https://x.io/a.png|", Some(&dir), None), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
