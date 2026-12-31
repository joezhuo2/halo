use serde::de::{Deserializer, Error as _, MapAccess, Visitor};
use std::collections::BTreeMap;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

const MAX_JSON: u64 = 32 << 20;
const MAX_HEADER: u64 = 512 << 20;
const MAX_TENSORS: u64 = 1_000_000;
const MAX_ENTRIES: u64 = 100_000;
const MAX_NAME: u64 = 64 << 10;
const MAX_DIMS: u32 = 8;
pub const KEEP: u64 = 64 << 10;
const ITEMS: u64 = 8;
const NESTING: usize = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tensor {
    pub name: String,
    pub shape: Vec<u64>,
    pub kind: String,
    pub bytes: Option<u64>,
}

impl Tensor {
    pub fn count(&self) -> u64 {
        self.shape.iter().fold(1, |n, d| n.saturating_mul(*d))
    }

    pub fn shape_text(&self) -> String {
        format!("[{}]", self.shape.iter().map(u64::to_string).collect::<Vec<_>>().join(", "))
    }
}

#[derive(Debug, Default)]
pub struct Model {
    pub format: String,
    pub tensors: Vec<Tensor>,
    pub metadata: Vec<(String, String)>,
    pub note: Option<String>,
}

pub fn is_model(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("safetensors") || e.eq_ignore_ascii_case("gguf"))
}

pub fn open(path: &Path) -> Result<Model, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    read(BufReader::with_capacity(1 << 16, file), size)
}

pub fn read(mut from: impl Read + Seek, size: u64) -> Result<Model, String> {
    let mut magic = [0; 4];
    if size < 8 || from.read_exact(&mut magic).is_err() {
        return Err("The file is too short to be a model file.".into());
    }
    match &magic == b"GGUF" {
        true => gguf(Reader { from, at: 4, end: size.min(MAX_HEADER), cut: size > MAX_HEADER }, size),
        false => safetensors(from, magic, size),
    }
}

fn beyond(tensors: usize) -> Option<String> {
    (tensors > 0).then(|| format!("The file is cut short: the data of {tensors} tensors lies past its end."))
}

#[derive(serde::Deserialize)]
struct Entry {
    dtype: String,
    shape: Vec<u64>,
    #[serde(rename = "data_offsets")]
    offsets: (u64, u64),
}

#[derive(Default)]
struct Header {
    entries: Vec<(String, Entry)>,
    metadata: BTreeMap<String, String>,
}

impl<'de> serde::Deserialize<'de> for Header {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Walk;
        impl<'de> Visitor<'de> for Walk {
            type Value = Header;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of tensors")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Header, A::Error> {
                let mut header = Header::default();
                while let Some(name) = map.next_key::<String>()? {
                    if name == "__metadata__" {
                        header.metadata = map.next_value()?;
                    } else {
                        header.entries.push((name, map.next_value()?));
                    }
                    if header.entries.len() as u64 > MAX_TENSORS {
                        return Err(A::Error::custom("it lists too many tensors"));
                    }
                }
                Ok(header)
            }
        }
        from.deserialize_map(Walk)
    }
}

fn brief(text: &str) -> String {
    let mut out: String = text.chars().take(200).collect();
    if out.len() < text.len() {
        out.push('\u{2026}');
    }
    out
}

fn shorten(text: &str) -> String {
    match text.char_indices().find(|(at, c)| (at + c.len_utf8()) as u64 > KEEP) {
        Some((at, _)) => format!("{}\u{2026} ({} bytes)", &text[..at], text.len()),
        None => text.to_owned(),
    }
}

fn safetensors(mut from: impl Read, start: [u8; 4], size: u64) -> Result<Model, String> {
    let mut rest = [0; 4];
    from.read_exact(&mut rest).map_err(|e| e.to_string())?;
    let length = u32::from_le_bytes(start) as u64 | (u32::from_le_bytes(rest) as u64) << 32;
    if length > size - 8 {
        return Err("This is not a safetensors file, or it is damaged: its header is longer than the file.".into());
    }
    if length > MAX_JSON {
        return Err(format!("The header is {} MB; Halo reads headers up to {} MB.", length >> 20, MAX_JSON >> 20));
    }
    let mut text = vec![];
    from.take(length).read_to_end(&mut text).map_err(|e| e.to_string())?;
    let header: Header = serde_json::from_slice(&text).map_err(|e| format!("The header is damaged: {}", brief(&e.to_string())))?;
    let data = size - 8 - length;
    let mut entries = header.entries;
    if let Some((name, _)) = entries.iter().find(|(_, e)| e.offsets.0 > e.offsets.1 || e.shape.len() > MAX_DIMS as usize) {
        return Err(format!("The header is damaged: the tensor \"{}\" has an impossible size.", brief(name)));
    }
    entries.sort_by_key(|(_, e)| e.offsets);
    let missing = entries.iter().filter(|(_, e)| e.offsets.1 > data).count();
    let tensor = |(name, e): (String, Entry)| Tensor { name, shape: e.shape, kind: e.dtype, bytes: Some(e.offsets.1 - e.offsets.0) };
    Ok(Model {
        format: "safetensors".into(),
        tensors: entries.into_iter().map(tensor).collect(),
        metadata: header.metadata.into_iter().map(|(key, value)| (key, shorten(&value))).collect(),
        note: beyond(missing),
    })
}

struct Reader<R> {
    from: R,
    at: u64,
    end: u64,
    cut: bool,
}

impl<R: Read + Seek> Reader<R> {
    fn left(&self) -> u64 {
        self.end - self.at
    }

    fn need(&self, bytes: u64) -> Result<(), String> {
        match bytes <= self.left() {
            true => Ok(()),
            false if self.cut => Err(format!("The header is damaged or longer than {} MB.", MAX_HEADER >> 20)),
            false => Err("The header is damaged: it runs past the end of the file.".into()),
        }
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.need(N as u64)?;
        let mut out = [0; N];
        self.from.read_exact(&mut out).map_err(|e| e.to_string())?;
        self.at += N as u64;
        Ok(out)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.bytes().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.bytes().map(u64::from_le_bytes)
    }

    fn skip(&mut self, bytes: u64) -> Result<(), String> {
        self.need(bytes)?;
        self.from.seek_relative(bytes as i64).map_err(|e| e.to_string())?;
        self.at += bytes;
        Ok(())
    }

    fn text(&mut self, keep: u64) -> Result<(String, u64), String> {
        let length = self.u64()?;
        self.need(length)?;
        let mut out = vec![0; length.min(keep) as usize];
        self.from.read_exact(&mut out).map_err(|e| e.to_string())?;
        self.at += out.len() as u64;
        self.skip(length - out.len() as u64)?;
        if length > keep {
            let end = (out.len().saturating_sub(3)..=out.len()).rev().find(|at| std::str::from_utf8(&out[..*at]).is_ok()).unwrap_or(out.len());
            out.truncate(end);
        }
        Ok((String::from_utf8_lossy(&out).into_owned(), length))
    }

    fn name(&mut self) -> Result<String, String> {
        match self.text(MAX_NAME)? {
            (_, length) if length > MAX_NAME => Err("The header is damaged: a name is too long.".into()),
            (text, _) => Ok(text),
        }
    }

    fn value(&mut self, kind: u32, depth: usize) -> Result<String, String> {
        Ok(match kind {
            0 => u8::from_le_bytes(self.bytes()?).to_string(),
            1 => i8::from_le_bytes(self.bytes()?).to_string(),
            2 => u16::from_le_bytes(self.bytes()?).to_string(),
            3 => i16::from_le_bytes(self.bytes()?).to_string(),
            4 => self.u32()?.to_string(),
            5 => i32::from_le_bytes(self.bytes()?).to_string(),
            6 => f32::from_le_bytes(self.bytes()?).to_string(),
            7 => (self.bytes::<1>()?[0] != 0).to_string(),
            8 => {
                let keep = if depth == 0 { KEEP } else { 64 };
                match self.text(keep)? {
                    (text, length) if length > keep && depth == 0 => format!("{text}\u{2026} ({length} bytes)"),
                    (text, length) if length > keep => format!("{:?}\u{2026}", text),
                    (text, _) if depth == 0 => text,
                    (text, _) => format!("{text:?}"),
                }
            }
            9 => self.array(depth)?,
            10 => self.u64()?.to_string(),
            11 => i64::from_le_bytes(self.bytes()?).to_string(),
            12 => f64::from_le_bytes(self.bytes()?).to_string(),
            _ => return Err(format!("The header is damaged: {kind} is not a metadata type.")),
        })
    }

    fn array(&mut self, depth: usize) -> Result<String, String> {
        if depth >= NESTING {
            return Err("The header is damaged: its lists are nested too deeply.".into());
        }
        let (kind, count) = (self.u32()?, self.u64()?);
        let fixed = match kind {
            0 | 1 | 7 => Some(1),
            2 | 3 => Some(2),
            4..=6 => Some(4),
            10..=12 => Some(8),
            _ => None,
        };
        let least = fixed.unwrap_or(if kind == 9 { 12 } else { 8 });
        self.need(count.saturating_mul(least))?;
        let shown: Vec<String> = (0..count.min(ITEMS)).map(|_| self.value(kind, depth + 1)).collect::<Result<_, _>>()?;
        let rest = count - shown.len() as u64;
        match fixed {
            Some(size) => self.skip(rest * size)?,
            None => {
                for _ in 0..rest {
                    match kind {
                        8 => _ = self.text(0)?,
                        _ => _ = self.value(kind, depth + 1)?,
                    }
                }
            }
        }
        let list = shown.join(", ");
        Ok(if rest > 0 { format!("[{list}, \u{2026}] ({count} items)") } else { format!("[{list}]") })
    }
}

fn ggml(kind: u32) -> Option<(&'static str, u64, u64)> {
    Some(match kind {
        0 => ("F32", 1, 4),
        1 => ("F16", 1, 2),
        2 => ("Q4_0", 32, 18),
        3 => ("Q4_1", 32, 20),
        6 => ("Q5_0", 32, 22),
        7 => ("Q5_1", 32, 24),
        8 => ("Q8_0", 32, 34),
        9 => ("Q8_1", 32, 36),
        10 => ("Q2_K", 256, 84),
        11 => ("Q3_K", 256, 110),
        12 => ("Q4_K", 256, 144),
        13 => ("Q5_K", 256, 176),
        14 => ("Q6_K", 256, 210),
        15 => ("Q8_K", 256, 292),
        16 => ("IQ2_XXS", 256, 66),
        17 => ("IQ2_XS", 256, 74),
        18 => ("IQ3_XXS", 256, 104),
        19 => ("IQ1_S", 256, 50),
        20 => ("IQ4_NL", 32, 18),
        21 => ("IQ3_S", 256, 110),
        22 => ("IQ2_S", 256, 82),
        23 => ("IQ4_XS", 256, 136),
        24 => ("I8", 1, 1),
        25 => ("I16", 1, 2),
        26 => ("I32", 1, 4),
        27 => ("I64", 1, 8),
        28 => ("F64", 1, 8),
        29 => ("IQ1_M", 256, 56),
        30 => ("BF16", 1, 2),
        34 => ("TQ1_0", 256, 54),
        35 => ("TQ2_0", 256, 64),
        39 => ("MXFP4", 32, 17),
        _ => return None,
    })
}

fn gguf<R: Read + Seek>(mut from: Reader<R>, size: u64) -> Result<Model, String> {
    let version = from.u32()?;
    match version {
        2 | 3 => {}
        v if v.swap_bytes() <= 3 && v != 0 => return Err("This GGUF file is big-endian, which Halo cannot read.".into()),
        v => return Err(format!("Halo reads GGUF versions 2 and 3; this file says version {v}.")),
    }
    let (tensors, entries) = (from.u64()?, from.u64()?);
    if tensors > MAX_TENSORS || entries > MAX_ENTRIES {
        return Err(format!("The header is damaged: it announces {tensors} tensors and {entries} metadata entries."));
    }
    from.need(tensors * 24 + entries * 13)?;
    let (mut metadata, mut align) = (vec![], 32);
    for _ in 0..entries {
        let (key, kind) = (from.name()?, from.u32()?);
        let value = from.value(kind, 0)?;
        if key == "general.alignment" {
            align = value.parse().ok().filter(|a: &u64| a.is_power_of_two() && *a <= 1 << 30).ok_or("The header is damaged: its alignment is not a power of two.")?;
        }
        metadata.push((key, value));
    }
    let (mut list, mut ends) = (vec![], vec![]);
    for _ in 0..tensors {
        let (name, dims) = (from.name()?, from.u32()?);
        if dims > MAX_DIMS {
            return Err(format!("The header is damaged: the tensor \"{}\" has {dims} dimensions.", shorten(&name)));
        }
        let shape: Vec<u64> = (0..dims).map(|_| from.u64()).collect::<Result<_, _>>()?;
        let (kind, offset) = (from.u32()?, from.u64()?);
        let count = shape.iter().try_fold(1u64, |n, d| n.checked_mul(*d));
        let bytes = ggml(kind).and_then(|(_, block, bytes)| count?.div_ceil(block).checked_mul(bytes));
        ends.push(offset.checked_add(bytes.unwrap_or(0)));
        list.push(Tensor { name, shape, kind: ggml(kind).map_or_else(|| format!("type {kind}"), |t| t.0.to_owned()), bytes });
    }
    let data = size.saturating_sub(from.at.next_multiple_of(align));
    let missing = ends.iter().filter(|end| end.is_none_or(|end| end > data)).count();
    Ok(Model { format: format!("GGUF v{version}"), tensors: list, metadata, note: beyond(missing) })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    fn load(bytes: &[u8]) -> Result<Model, String> {
        read(Cursor::new(bytes), bytes.len() as u64)
    }

    fn safe(header: &str, data: usize) -> Vec<u8> {
        [&(header.len() as u64).to_le_bytes()[..], header.as_bytes(), &vec![0; data]].concat()
    }

    fn text(value: &str) -> Vec<u8> {
        [&(value.len() as u64).to_le_bytes()[..], value.as_bytes()].concat()
    }

    fn entry(key: &str, kind: u32, value: &[u8]) -> Vec<u8> {
        [&text(key)[..], &kind.to_le_bytes(), value].concat()
    }

    fn list(kind: u32, count: u64, items: &[u8]) -> Vec<u8> {
        [&kind.to_le_bytes()[..], &count.to_le_bytes(), items].concat()
    }

    fn tensor(name: &str, shape: &[u64], kind: u32, offset: u64) -> Vec<u8> {
        let dims: Vec<u8> = shape.iter().flat_map(|d| d.to_le_bytes()).collect();
        [&text(name)[..], &(shape.len() as u32).to_le_bytes(), &dims, &kind.to_le_bytes(), &offset.to_le_bytes()].concat()
    }

    fn head(version: u32, tensors: u64, entries: u64) -> Vec<u8> {
        [&b"GGUF"[..], &version.to_le_bytes(), &tensors.to_le_bytes(), &entries.to_le_bytes()].concat()
    }

    pub fn sample() -> Vec<u8> {
        let words: Vec<u8> = (0..20).flat_map(|i| text(&format!("tok{i}"))).collect();
        let mut out = head(3, 2, 4);
        out.extend(entry("general.architecture", 8, &text("llama")));
        out.extend(entry("general.alignment", 4, &64u32.to_le_bytes()));
        out.extend(entry("tokenizer.ggml.tokens", 9, &list(8, 20, &words)));
        out.extend(entry("tokenizer.ggml.scores", 9, &list(6, 20, &[0; 80])));
        out.extend(tensor("blk.0.attn_q.weight", &[64, 32], 2, 0));
        out.extend(tensor("output_norm.weight", &[8], 0, 1152));
        out.resize(out.len().next_multiple_of(64) + 1152 + 32, 0);
        out
    }

    #[test]
    fn lists_safetensors_in_file_order_without_reading_the_data() {
        let model = load(&safe(r#"{"__metadata__":{"format":"pt"},"b":{"dtype":"F32","shape":[2,3],"data_offsets":[8,32]},"a":{"dtype":"I64","shape":[],"data_offsets":[0,8]}}"#, 32)).unwrap();
        assert_eq!(model.metadata, [("format".to_owned(), "pt".to_owned())]);
        assert_eq!(model.tensors[0], Tensor { name: "a".into(), shape: vec![], kind: "I64".into(), bytes: Some(8) });
        assert_eq!((model.tensors[0].count(), model.tensors[1].count(), model.tensors[1].shape_text().as_str()), (1, 6, "[2, 3]"));
        assert_eq!((model.tensors[1].bytes, model.note), (Some(24), None));
    }

    #[test]
    fn refuses_damaged_safetensors_and_notes_a_short_file() {
        let bad = |bytes: &[u8]| load(bytes).unwrap_err();
        assert!(bad(b"abc").contains("too short"));
        assert!(bad(&u64::MAX.to_le_bytes()).contains("longer than the file"));
        assert!(bad(&safe("{\"a\":", 0)).contains("damaged"));
        assert!(bad(&safe("[1,2]", 0)).contains("damaged"));
        assert!(bad(&safe(&format!(r#"{{"a":{{"dtype":"F32","shape":"{}","data_offsets":[0,4]}}}}"#, "x".repeat(100_000)), 4)).len() < 300);
        assert!(bad(&safe(&"[".repeat(50_000), 0)).contains("damaged"));
        assert!(bad(&safe(r#"{"a":{"dtype":"F32","shape":[-1],"data_offsets":[0,4]}}"#, 4)).contains("damaged"));
        assert!(bad(&safe(r#"{"a":{"dtype":"F32","shape":[1],"data_offsets":[9,4]}}"#, 9)).contains("impossible size"));
        let huge = load(&safe(r#"{"a":{"dtype":"F32","shape":[18446744073709551615,9],"data_offsets":[0,18446744073709551615]}}"#, 4)).unwrap();
        assert_eq!(huge.tensors[0].count(), u64::MAX);
        assert!(huge.note.unwrap().contains("1 tensors"));
    }

    #[test]
    fn lists_gguf_tensors_and_shortens_long_metadata() {
        let model = load(&sample()).unwrap();
        assert_eq!((model.format.as_str(), &model.note), ("GGUF v3", &None));
        assert_eq!(model.metadata[0].1, "llama");
        assert_eq!(model.metadata[2].1, "[\"tok0\", \"tok1\", \"tok2\", \"tok3\", \"tok4\", \"tok5\", \"tok6\", \"tok7\", \u{2026}] (20 items)");
        assert!(model.metadata[3].1.ends_with("(20 items)"));
        assert_eq!(model.tensors[0], Tensor { name: "blk.0.attn_q.weight".into(), shape: vec![64, 32], kind: "Q4_0".into(), bytes: Some(1152) });
        assert_eq!(model.tensors[1].bytes, Some(32));
        let long = "\u{e9}".repeat(40_000);
        let mut out = head(2, 0, 1);
        out.extend(entry("chat", 8, &text(&long)));
        let value = &load(&out).unwrap().metadata[0].1;
        assert!(value.starts_with("\u{e9}\u{e9}") && value.ends_with("\u{2026} (80000 bytes)") && !value.contains('\u{fffd}'));
        assert!(shorten(&long).ends_with("\u{2026} (80000 bytes)"));
    }

    #[test]
    fn every_cut_or_flipped_gguf_fails_or_loads_without_a_panic() {
        let good = sample();
        for end in 0..good.len() {
            let _ = load(&good[..end]);
        }
        assert!(load(&good[..good.len() - 1]).unwrap().note.is_some());
        for at in 0..good.len().min(1200) {
            for value in [0, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = load(&bad);
            }
        }
    }

    #[test]
    fn refuses_gguf_headers_that_lie_about_their_counts() {
        let bad = |bytes: Vec<u8>| load(&bytes).unwrap_err();
        assert!(bad(head(1, 0, 0)).contains("version 1"));
        assert!(bad(head(3u32.swap_bytes(), 0, 0)).contains("big-endian"));
        assert!(bad(head(3, u64::MAX, 0)).contains("announces"));
        assert!(bad(head(3, 1000, 0)).contains("past the end"));
        let one = |kind: u32, value: &[u8]| [head(3, 0, 1), entry("k", kind, value)].concat();
        assert!(bad(one(8, &u64::MAX.to_le_bytes())).contains("past the end"));
        assert!(bad(one(9, &list(12, u64::MAX, &[0; 64]))).contains("past the end"));
        assert!(bad(one(9, &list(8, 1 << 40, &[0; 64]))).contains("past the end"));
        assert!(bad(one(77, &[0; 8])).contains("not a metadata type"));
        let deep = (0..6).fold(vec![0; 64], |inner, _| list(9, 1, &inner));
        assert!(bad(one(9, &deep)).contains("nested too deeply"));
        let wide = [head(3, 1, 0), text("t"), u32::MAX.to_le_bytes().to_vec(), vec![0; 64]].concat();
        assert!(bad(wide).contains("dimensions"));
        let huge = load(&[head(3, 1, 0), tensor("t", &[u64::MAX, 4], 0, 0)].concat()).unwrap();
        assert_eq!((huge.tensors[0].bytes, huge.tensors[0].count()), (None, u64::MAX));
    }
}
