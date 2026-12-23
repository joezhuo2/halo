use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Counts = BTreeMap<String, BTreeMap<String, u32>>;

const MOST: usize = 2000;

#[derive(Default)]
pub(super) struct Learned {
    known: Option<Counts>,
    fresh: Counts,
}

pub(super) fn file() -> PathBuf {
    crate::settings::dir().join("suggestions.json")
}

fn read(path: &Path) -> Counts {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn bump(counts: &mut Counts, language: &str, name: &str, by: u32) {
    let count = counts.entry(language.to_owned()).or_default().entry(name.to_owned()).or_default();
    *count = count.saturating_add(by);
}

impl Learned {
    pub fn count(&mut self, language: &str, name: &str) -> u32 {
        let known = self.known.get_or_insert_with(|| read(&file()));
        known.get(language).and_then(|names| names.get(name.trim())).copied().unwrap_or(0)
    }

    pub fn accepted(&mut self, language: &str, name: &str) {
        let known = self.known.get_or_insert_with(|| read(&file()));
        bump(known, language, name.trim(), 1);
        bump(&mut self.fresh, language, name.trim(), 1);
    }

    pub fn save(&mut self, path: &Path) {
        if self.fresh.is_empty() {
            return;
        }
        let mut all = read(path);
        for (language, names) in std::mem::take(&mut self.fresh) {
            names.iter().for_each(|(name, by)| bump(&mut all, &language, name, *by));
        }
        for names in all.values_mut() {
            while names.len() > MOST {
                names.retain(|_, count| {
                    *count /= 2;
                    *count > 0
                });
            }
        }
        crate::settings::write(path, &all);
        self.known = Some(all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_kept_per_language_and_add_up_across_windows() {
        let path = std::env::temp_dir().join(format!("halo-learned-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (mut one, mut two) = (Learned::default(), Learned::default());
        one.accepted("cpp", " size");
        one.accepted("cpp", "size");
        two.accepted("cpp", "size");
        two.accepted("rust", "len");
        one.save(&path);
        two.save(&path);
        assert_eq!((two.count("cpp", "size"), two.count("rust", "size"), two.count("rust", "len")), (3, 0, 1));
        two.save(&path);
        assert_eq!(read(&path)["cpp"]["size"], 3);
        (0..=MOST).for_each(|i| two.accepted("cpp", &format!("once{i}")));
        two.save(&path);
        assert_eq!(read(&path)["cpp"], BTreeMap::from([("size".to_owned(), 1)]));
        std::fs::remove_file(&path).unwrap();
    }
}
