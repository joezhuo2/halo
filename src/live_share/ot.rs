use ropey::Rope;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    R(usize),
    I(String),
    D(usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op(pub Vec<Part>);

pub type Edit = (usize, usize, String);

const HISTORY: usize = 4096;
const PARTS: usize = 20_000;
const HELD: usize = 64 << 20;
const PIECE: usize = 256 << 10;

fn chars(s: &str) -> usize {
    s.chars().count()
}

fn split(s: &str, at: usize) -> (String, String) {
    let cut = s.char_indices().nth(at).map_or(s.len(), |(i, _)| i);
    (s[..cut].to_owned(), s[cut..].to_owned())
}

impl Op {
    pub fn retain(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        match self.0.last_mut() {
            Some(Part::R(last)) => *last += n,
            _ => self.0.push(Part::R(n)),
        }
    }

    pub fn insert(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let n = self.0.len();
        let at = match self.0.last() {
            Some(Part::D(_)) => n - 1,
            _ => n,
        };
        match at.checked_sub(1).map(|i| &mut self.0[i]) {
            Some(Part::I(before)) => before.push_str(s),
            _ => self.0.insert(at, Part::I(s.to_owned())),
        }
    }

    pub fn delete(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        match self.0.last_mut() {
            Some(Part::D(last)) => *last += n,
            _ => self.0.push(Part::D(n)),
        }
    }

    pub fn base_len(&self) -> Option<usize> {
        self.0.iter().try_fold(0usize, |len, p| match p {
            Part::R(n) | Part::D(n) => len.checked_add(*n),
            Part::I(_) => Some(len),
        })
    }

    pub fn target_len(&self) -> Option<usize> {
        self.0.iter().try_fold(0usize, |len, p| match p {
            Part::R(n) => len.checked_add(*n),
            Part::I(s) => len.checked_add(chars(s)),
            Part::D(_) => Some(len),
        })
    }

    fn weight(&self) -> usize {
        self.0.iter().map(|p| size_of::<Part>() + if let Part::I(s) = p { s.len() } else { 0 }).sum()
    }

    fn cut(self) -> (Op, Option<Op>) {
        if self.0.len() <= PARTS / 2 && self.weight() <= PIECE {
            return (self, None);
        }
        let (mut first, mut rest, mut room) = (Op::default(), Op::default(), PIECE);
        for (i, p) in self.0.into_iter().enumerate() {
            let fits = i < PARTS / 2 && room > 0;
            match p {
                Part::R(n) => {
                    first.retain(n);
                    rest.retain(n);
                }
                Part::D(n) if fits => first.delete(n),
                Part::D(n) => {
                    first.retain(n);
                    rest.delete(n);
                }
                Part::I(s) => {
                    let at = if fits { s.floor_char_boundary(room) } else { 0 };
                    first.insert(&s[..at]);
                    rest.retain(chars(&s[..at]));
                    rest.insert(&s[at..]);
                    room = if at < s.len() { 0 } else { room - at };
                }
            }
        }
        let rest = (!rest.is_noop()).then_some(rest);
        (first, rest)
    }

    pub fn is_noop(&self) -> bool {
        self.0.iter().all(|p| matches!(p, Part::R(_)))
    }

    pub fn normalized(&self) -> Op {
        let mut out = Op::default();
        for p in &self.0 {
            match p {
                Part::R(n) => out.retain(*n),
                Part::I(s) => out.insert(s),
                Part::D(n) => out.delete(*n),
            }
        }
        out
    }

    pub fn from_edits(len: usize, edits: &[Edit]) -> Op {
        let mut op = Op::default();
        let mut at = 0;
        for (start, end, text) in edits {
            op.retain(start - at);
            op.insert(text);
            op.delete(end - start);
            at = *end;
        }
        op.retain(len - at);
        op
    }

    pub fn edits(&self) -> Vec<Edit> {
        let mut out: Vec<Edit> = vec![];
        let mut at = 0;
        for p in &self.0 {
            match p {
                Part::R(n) => at += n,
                Part::I(s) => match out.last_mut().filter(|e| e.1 == at) {
                    Some(last) => last.2.push_str(s),
                    None => out.push((at, at, s.clone())),
                },
                Part::D(n) => {
                    match out.last_mut().filter(|e| e.1 == at) {
                        Some(last) => last.1 += n,
                        None => out.push((at, at + n, String::new())),
                    }
                    at += n;
                }
            }
        }
        out
    }

    pub fn apply(&self, rope: &mut Rope) -> bool {
        if self.base_len() != Some(rope.len_chars()) {
            return false;
        }
        for (start, end, text) in self.edits().into_iter().rev() {
            rope.remove(start..end);
            rope.insert(start, &text);
        }
        true
    }

    pub fn transform_pos(&self, pos: usize) -> usize {
        let (mut at, mut out) = (0, pos);
        for p in &self.0 {
            if at > pos {
                break;
            }
            match p {
                Part::R(n) => at += n,
                Part::I(s) => out += chars(s),
                Part::D(n) => {
                    out -= (*n).min(pos - at);
                    at += n;
                }
            }
        }
        out
    }
}

pub fn diff(old: &Rope, new: &Rope) -> Op {
    let prefix = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let room = old.len_chars().min(new.len_chars()) - prefix;
    let suffix = old.chars_at(old.len_chars()).reversed().zip(new.chars_at(new.len_chars()).reversed()).take(room).take_while(|(a, b)| a == b).count();
    let (old_end, new_end) = (old.len_chars() - suffix, new.len_chars() - suffix);
    Op::from_edits(old.len_chars(), &[(prefix, old_end, new.slice(prefix..new_end).to_string())])
}

struct Cursor<'a> {
    parts: std::slice::Iter<'a, Part>,
    cur: Option<Part>,
}

impl<'a> Cursor<'a> {
    fn new(op: &'a Op) -> Self {
        let mut parts = op.0.iter();
        let cur = parts.next().cloned();
        Self { parts, cur }
    }

    fn next(&mut self) {
        self.cur = self.parts.next().cloned();
    }

    fn take(&mut self, n: usize) {
        match &mut self.cur {
            Some(Part::R(m) | Part::D(m)) if *m > n => *m -= n,
            Some(Part::I(s)) if chars(s) > n => *s = split(s, n).1,
            _ => self.next(),
        }
    }
}

fn len_of(p: &Part) -> usize {
    match p {
        Part::R(n) | Part::D(n) => *n,
        Part::I(s) => chars(s),
    }
}

pub fn transform(a: &Op, b: &Op) -> Option<(Op, Op)> {
    if a.base_len()? != b.base_len()? {
        return None;
    }
    let (mut x, mut y) = (Cursor::new(a), Cursor::new(b));
    let (mut a2, mut b2) = (Op::default(), Op::default());
    loop {
        if let Some(Part::I(s)) = &x.cur {
            a2.insert(s);
            b2.retain(chars(s));
            x.next();
            continue;
        }
        if let Some(Part::I(s)) = &y.cur {
            a2.retain(chars(s));
            b2.insert(s);
            y.next();
            continue;
        }
        let (p, q) = match (&x.cur, &y.cur) {
            (None, None) => return Some((a2, b2)),
            (Some(p), Some(q)) => (p.clone(), q.clone()),
            _ => return None,
        };
        let n = len_of(&p).min(len_of(&q));
        match (p, q) {
            (Part::R(_), Part::R(_)) => {
                a2.retain(n);
                b2.retain(n);
            }
            (Part::D(_), Part::R(_)) => a2.delete(n),
            (Part::R(_), Part::D(_)) => b2.delete(n),
            _ => {}
        }
        x.take(n);
        y.take(n);
    }
}

pub fn compose(a: &Op, b: &Op) -> Option<Op> {
    if a.target_len()? != b.base_len()? {
        return None;
    }
    let (mut x, mut y) = (Cursor::new(a), Cursor::new(b));
    let mut out = Op::default();
    loop {
        if let Some(Part::D(n)) = x.cur {
            out.delete(n);
            x.next();
            continue;
        }
        if let Some(Part::I(s)) = &y.cur {
            out.insert(s);
            y.next();
            continue;
        }
        let (p, q) = match (&x.cur, &y.cur) {
            (None, None) => return Some(out),
            (Some(p), Some(q)) => (p.clone(), q.clone()),
            _ => return None,
        };
        let n = len_of(&p).min(len_of(&q));
        match (p, q) {
            (Part::R(_), Part::R(_)) => out.retain(n),
            (Part::R(_), Part::D(_)) => out.delete(n),
            (Part::I(s), Part::R(_)) => out.insert(&split(&s, n).0),
            _ => {}
        }
        x.take(n);
        y.take(n);
    }
}

#[derive(Default)]
pub struct Client {
    pub rev: u64,
    sent: Option<Op>,
    buffer: Option<Op>,
}

fn split_first(op: Option<Op>) -> (Option<Op>, Option<Op>) {
    op.map_or((None, None), |op| {
        let (first, rest) = op.cut();
        (Some(first), rest)
    })
}

impl Client {
    pub fn new(rev: u64) -> Self {
        Self { rev, ..Default::default() }
    }

    pub fn local(&mut self, op: Op) -> Result<Option<Op>, &'static str> {
        if self.sent.is_none() {
            (self.sent, self.buffer) = split_first(Some(op));
            return Ok(self.sent.clone());
        }
        self.buffer = Some(match self.buffer.take() {
            Some(buffer) => compose(&buffer, &op).ok_or("the local edit does not match the document")?,
            None => op,
        });
        Ok(None)
    }

    pub fn ack(&mut self) -> Option<Op> {
        self.rev += 1;
        (self.sent, self.buffer) = split_first(self.buffer.take());
        self.sent.clone()
    }

    pub fn waiting(&self) -> bool {
        self.buffer.is_some()
    }

    pub fn unsent(&self) -> bool {
        self.sent.is_some()
    }

    pub fn remote(&mut self, op: &Op) -> Option<Op> {
        self.rev += 1;
        let mut op = op.clone();
        for mine in [&mut self.sent, &mut self.buffer].into_iter().flatten() {
            let (a, b) = transform(mine, &op)?;
            (*mine, op) = (a, b);
        }
        Some(op)
    }
}

pub struct Server {
    pub rev: u64,
    pub text: Rope,
    history: VecDeque<Op>,
    held: usize,
}

impl Server {
    pub fn new(text: &str) -> Self {
        Self { rev: 0, text: Rope::from_str(text), history: VecDeque::new(), held: 0 }
    }

    fn push(&mut self, op: Op) {
        self.held += op.weight();
        self.history.push_back(op);
        while self.history.len() > HISTORY || (self.held > HELD && self.history.len() > 1) {
            self.held -= self.history.pop_front().map_or(0, |op| op.weight());
        }
        self.rev += 1;
    }

    pub fn local(&mut self, op: Op) -> bool {
        if !op.apply(&mut self.text) {
            return false;
        }
        self.push(op);
        true
    }

    pub fn receive(&mut self, rev: u64, op: &Op) -> Result<Op, &'static str> {
        let oldest = self.rev - self.history.len() as u64;
        if rev > self.rev || rev < oldest {
            return Err("the edit is based on a revision the host does not have");
        }
        let skip = (rev - oldest) as usize;
        let base = self.history.get(skip).map_or(Some(self.text.len_chars()), Op::base_len);
        if op.0.len() > PARTS || op.base_len().is_none() || op.base_len() != base || op.target_len().is_none() {
            return Err("the edit does not match the document");
        }
        let mut op = op.normalized();
        for seen in self.history.iter().skip(skip) {
            op = transform(&op, seen).ok_or("the edit could not be merged")?.0;
        }
        let mut text = self.text.clone();
        if !op.apply(&mut text) {
            return Err("the edit could not be applied");
        }
        if text.len_bytes() > super::wire::DOC_CAP.max(self.text.len_bytes()) {
            return Err("the edit would make the file too large to share");
        }
        self.text = text;
        self.push(op.clone());
        Ok(op)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            if n == 0 { 0 } else { (self.next() % n as u64) as usize }
        }
    }

    fn text(rope: &Rope) -> String {
        rope.to_string()
    }

    fn random_op(rng: &mut Rng, len: usize) -> Op {
        const WORDS: [&str; 7] = ["a", "é", "\n", "xyz", "🙂", "", "  "];
        let mut op = Op::default();
        let mut left = len;
        loop {
            match rng.below(4) {
                0 => op.insert(WORDS[rng.below(WORDS.len())]),
                1 if left > 0 => {
                    let n = (1 + rng.below(3)).min(left);
                    op.delete(n);
                    left -= n;
                }
                _ if left > 0 => {
                    let n = (1 + rng.below(6)).min(left);
                    op.retain(n);
                    left -= n;
                }
                _ => break,
            }
        }
        op
    }

    fn apply_str(s: &str, op: &Op) -> String {
        let mut rope = Rope::from_str(s);
        assert!(op.apply(&mut rope));
        text(&rope)
    }

    #[test]
    fn builders_normalise_and_edits_round_trip() {
        let mut op = Op::default();
        op.retain(2);
        op.delete(1);
        op.insert("ab");
        op.insert("c");
        op.retain(0);
        assert_eq!(op.0, [Part::R(2), Part::I("abc".into()), Part::D(1)]);
        assert_eq!((op.base_len(), op.target_len()), (Some(3), Some(5)));
        assert_eq!(apply_str("xyz", &op), "xyabc");
        assert_eq!(op.edits(), [(2, 3, "abc".to_owned())]);
        assert_eq!(Op::from_edits(3, &op.edits()), op);
        assert!(!op.apply(&mut Rope::from_str("too long")));
        assert_eq!(diff(&Rope::from_str("hello world"), &Rope::from_str("hello brave world")).edits(), [(6, 6, "brave ".to_owned())]);
        assert_eq!(diff(&Rope::from_str("aaa"), &Rope::from_str("aa")).target_len(), Some(2));
        assert!(diff(&Rope::from_str("same"), &Rope::from_str("same")).is_noop());
        let mut big = Op::default();
        big.retain(usize::MAX);
        big.0.push(Part::R(1));
        assert_eq!(big.base_len(), None);
    }

    #[test]
    fn transform_pos_moves_carets() {
        let mut op = Op::default();
        op.retain(2);
        op.insert("xx");
        op.delete(3);
        op.retain(5);
        assert_eq!([0, 2, 3, 5, 6, 10].map(|p| op.transform_pos(p)), [0, 4, 4, 4, 5, 9]);
    }

    #[test]
    fn transform_and_compose_satisfy_their_laws() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..3000 {
            let start: String = (0..rng.below(12)).map(|i| ['a', 'b', 'é', '\n', '🙂'][(i + rng.below(5)) % 5]).collect();
            let len = start.chars().count();
            let (a, b) = (random_op(&mut rng, len), random_op(&mut rng, len));
            let (a2, b2) = transform(&a, &b).unwrap();
            assert_eq!(apply_str(&apply_str(&start, &a), &b2), apply_str(&apply_str(&start, &b), &a2), "{start:?} {a:?} {b:?}");
            let after = apply_str(&start, &a);
            let c = random_op(&mut rng, after.chars().count());
            let ac = compose(&a, &c).unwrap();
            assert_eq!(apply_str(&start, &ac), apply_str(&after, &c));
        }
        assert!(transform(&Op(vec![Part::R(2)]), &Op(vec![Part::R(3)])).is_none());
        assert!(compose(&Op(vec![Part::R(2)]), &Op(vec![Part::R(3)])).is_none());
    }

    #[test]
    fn concurrent_inserts_at_one_spot_keep_both() {
        let (a, b) = (Op(vec![Part::R(1), Part::I("A".into()), Part::R(1)]), Op(vec![Part::R(1), Part::I("B".into()), Part::R(1)]));
        let (a2, b2) = transform(&a, &b).unwrap();
        assert_eq!(apply_str(&apply_str("xy", &a), &b2), "xABy");
        assert_eq!(apply_str(&apply_str("xy", &b), &a2), "xABy");
    }

    #[test]
    fn concurrent_insert_and_delete_at_one_spot_converge() {
        let ins = Op(vec![Part::R(1), Part::I("X".into()), Part::R(2)]);
        let del = Op(vec![Part::R(1), Part::D(1), Part::R(1)]);
        let other = Op(vec![Part::R(1), Part::D(2)]);
        for (a, b, want) in [(&ins, &del, "aXc"), (&del, &ins, "aXc"), (&del, &other, "a"), (&other, &ins, "aX")] {
            let (a2, b2) = transform(a, b).unwrap();
            assert_eq!(apply_str(&apply_str("abc", a), &b2), want);
            assert_eq!(apply_str(&apply_str("abc", b), &a2), want);
        }
        let mut server = Server::new("abc");
        assert_eq!(server.receive(0, &ins).unwrap(), ins);
        server.receive(0, &del).unwrap();
        assert_eq!(server.text.to_string(), "aXc");
        let mut parts = vec![Part::R(0); PARTS];
        parts.push(Part::R(3));
        assert!(server.receive(2, &Op(parts)).is_err());
        assert!(server.receive(2, &Op(vec![Part::R(0), Part::R(3)])).is_ok());
    }

    #[test]
    fn a_big_edit_is_sent_in_pieces_that_add_up_to_it() {
        let start = "fn main() {}\n".repeat(3);
        let len = start.chars().count();
        let mut many = Op::default();
        for _ in 0..PARTS {
            many.insert("é");
            many.retain(1);
        }
        many.insert(&"ab🙂".repeat(200_000));
        many.delete(3);
        let mut one = Op::default();
        one.retain(2);
        one.insert(&"x🙂".repeat(300_000));
        one.delete(len - 2);
        for (start, op) in [("z".repeat(PARTS + 3), many), (start, one)] {
            let want = apply_str(&start, &op);
            let (mut client, mut server) = (Client::new(0), Server::new(&start));
            let (mut next, mut sent) = (client.local(op).unwrap(), 0);
            while let Some(piece) = next {
                let frame = crate::live_share::wire::frame(&piece, crate::live_share::wire::GUEST_CAP);
                assert!(frame.is_some());
                server.receive(client.rev, &piece).unwrap();
                sent += 1;
                next = client.ack();
            }
            assert!(sent > 1 && !client.unsent());
            assert!(server.text == want.as_str());
        }
    }

    #[test]
    fn guest_edits_cannot_grow_a_document_or_its_history_without_end() {
        let mut server = Server::new("a");
        let big = "x".repeat(9 << 20);
        for i in 0..3 {
            let mut op = Op::default();
            op.insert(&big);
            op.retain(server.text.len_chars());
            server.receive(i, &op).unwrap();
        }
        let len = server.text.len_chars();
        let mut op = Op::default();
        op.insert(&big);
        op.retain(len);
        assert!(server.receive(3, &op).unwrap_err().contains("too large"));
        assert_eq!((server.rev, server.text.len_chars()), (3, len));
        for i in 0..12 {
            let mut op = Op::default();
            op.insert(&big);
            op.delete(server.text.len_chars());
            server.receive(3 + i, &op).unwrap();
        }
        assert!(server.held <= HELD && server.held == server.history.iter().map(Op::weight).sum::<usize>());
        assert!(server.local(Op(vec![Part::I("y".repeat(40 << 20)), Part::D(big.len())])));
        assert!(server.receive(server.rev, &Op(vec![Part::D(1), Part::R((40 << 20) - 1)])).is_ok());
    }

    enum Msg {
        Ack,
        Remote(Op),
    }

    fn converge(sites: usize, seed: u64) {
        let mut rng = Rng(seed);
        let start = "fn main() {\n    hello();\n}\n";
        let mut server = Server::new(start);
        let mut clients: Vec<(Client, Rope, VecDeque<Msg>)> = (0..sites).map(|_| (Client::new(0), Rope::from_str(start), VecDeque::new())).collect();
        let mut uplink: VecDeque<(usize, u64, Op)> = VecDeque::new();
        for step in 0..400 {
            let done = step >= 300;
            match rng.below(4) {
                0 | 1 if !done => {
                    let i = rng.below(sites);
                    let (client, rope, _) = &mut clients[i];
                    let op = random_op(&mut rng, rope.len_chars());
                    assert!(op.apply(rope));
                    if let Some(send) = client.local(op).unwrap() {
                        uplink.push_back((i, client.rev, send));
                    }
                }
                2 => {
                    if let Some((from, rev, op)) = uplink.pop_front() {
                        let done = server.receive(rev, &op).unwrap();
                        for (j, (_, _, inbox)) in clients.iter_mut().enumerate() {
                            inbox.push_back(if j == from { Msg::Ack } else { Msg::Remote(done.clone()) });
                        }
                    }
                }
                _ => {
                    let i = rng.below(sites);
                    let (client, rope, inbox) = &mut clients[i];
                    match inbox.pop_front() {
                        Some(Msg::Ack) => {
                            if let Some(send) = client.ack() {
                                uplink.push_back((i, client.rev, send));
                            }
                        }
                        Some(Msg::Remote(op)) => {
                            let mine = client.remote(&op).unwrap();
                            assert!(mine.apply(rope));
                        }
                        None => {}
                    }
                }
            }
        }
        loop {
            let mut moved = false;
            if let Some((from, rev, op)) = uplink.pop_front() {
                let done = server.receive(rev, &op).unwrap();
                for (j, (_, _, inbox)) in clients.iter_mut().enumerate() {
                    inbox.push_back(if j == from { Msg::Ack } else { Msg::Remote(done.clone()) });
                }
                moved = true;
            }
            for (i, (client, rope, inbox)) in clients.iter_mut().enumerate() {
                while let Some(msg) = inbox.pop_front() {
                    moved = true;
                    match msg {
                        Msg::Ack => {
                            if let Some(send) = client.ack() {
                                uplink.push_back((i, client.rev, send));
                            }
                        }
                        Msg::Remote(op) => assert!(client.remote(&op).unwrap().apply(rope)),
                    }
                }
            }
            if !moved {
                break;
            }
        }
        for (client, rope, _) in &clients {
            assert_eq!(text(rope), text(&server.text), "seed {seed}");
            assert_eq!(client.rev, server.rev);
        }
    }

    #[test]
    fn random_concurrent_edits_from_two_sites_converge() {
        for seed in 1..60 {
            converge(2, seed * 7919);
        }
    }

    #[test]
    fn random_concurrent_edits_from_three_sites_converge() {
        for seed in 1..60 {
            converge(3, seed * 104_729);
        }
    }

    #[test]
    fn server_rejects_bad_revisions_and_lengths() {
        let mut server = Server::new("abc");
        let ins = Op(vec![Part::R(3), Part::I("d".into())]);
        assert!(server.receive(1, &ins).is_err());
        assert!(server.receive(0, &Op(vec![Part::R(9)])).is_err());
        assert!(server.receive(0, &Op(vec![Part::R(usize::MAX), Part::R(2)])).is_err());
        assert_eq!(server.receive(0, &ins).unwrap(), ins);
        let stale = Op(vec![Part::I("z".into()), Part::R(3)]);
        assert_eq!(server.receive(0, &stale).unwrap(), Op(vec![Part::I("z".into()), Part::R(4)]));
        assert_eq!(server.text.to_string(), "zabcd");
    }
}
