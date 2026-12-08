//! GE-10 attribute order per tag (`attr_order_ge10.json`, derived from the 202 real GE-10 basegame files).
//!
//! Embedded via `include_str!` and parsed once on first use with a minimal JSON reader (no dependencies).

use std::collections::HashMap;
use std::sync::OnceLock;

const JSON: &str = include_str!("attr_order_ge10.json");

struct Table {
    order: HashMap<String, Vec<String>>,
    rank: HashMap<String, HashMap<String, usize>>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let root = Json::parse(JSON).expect("attr_order_ge10.json is valid JSON");
        let mut order = HashMap::new();
        let mut rank = HashMap::new();
        if let Some(Json::Obj(tags)) = root.get("order") {
            for (tag, list) in tags {
                let names: Vec<String> = match list {
                    Json::Arr(a) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                    _ => Vec::new(),
                };
                rank.insert(tag.clone(), names.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect());
                order.insert(tag.clone(), names);
            }
        }
        Table { order, rank }
    })
}

/// GE's attribute order for `tag`, if known.
pub fn order(tag: &str) -> Option<&'static [String]> {
    table().order.get(tag).map(Vec::as_slice)
}

/// Position of attribute `name` in GE's order for `tag`.
pub fn rank(tag: &str, name: &str) -> Option<usize> {
    table().rank.get(tag)?.get(name).copied()
}

// --- minimal JSON reader ---------------------------------------------------

enum Json {
    Obj(Vec<(String, Json)>),
    Arr(Vec<Json>),
    Str(String),
    Other,
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn parse(s: &str) -> Option<Json> {
        let mut p = P { b: s.as_bytes(), i: 0 };
        let v = p.value()?;
        p.ws();
        (p.i == p.b.len()).then_some(v)
    }
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn value(&mut self) -> Option<Json> {
        self.ws();
        match *self.b.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b'}') {
                    return Some(Json::Obj(v));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    if !self.eat(b':') {
                        return None;
                    }
                    v.push((k, self.value()?));
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b'}').then_some(Json::Obj(v));
                }
            }
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b']') {
                    return Some(Json::Arr(v));
                }
                loop {
                    v.push(self.value()?);
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b']').then_some(Json::Arr(v));
                }
            }
            b'"' => self.string().map(Json::Str),
            _ => {
                let st = self.i;
                while self.i < self.b.len() && !b",]} \t\r\n".contains(&self.b[self.i]) {
                    self.i += 1;
                }
                (self.i > st).then_some(Json::Other)
            }
        }
    }
    fn string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            let ch = char::from_u32(u32::from_str_radix(h, 16).ok()?)?;
                            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                _ => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn loads() {
        assert_eq!(super::table().order.len(), 63);
        assert_eq!(super::rank("Shape", "name"), Some(0));
        assert_eq!(super::rank("Shape", "rotation"), Some(3));
        assert_eq!(super::order("File").unwrap(), ["fileId", "filename"]);
    }
}
