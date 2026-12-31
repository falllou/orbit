//! JSON, read and written. Input may come from the network: it is never trusted.

use std::fmt::{Display, Formatter, Result, Write};

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            Json::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The items of an array, none for anything else.
    pub fn list(&self, key: &str) -> &[Json] {
        match self.get(key) {
            Some(Json::Array(items)) => items,
            _ => &[],
        }
    }
}

impl From<&str> for Json {
    fn from(s: &str) -> Json {
        Json::String(s.into())
    }
}

/// `object([("name", "x".into()), ("on", Json::Bool(true))])`
pub fn object<const N: usize>(fields: [(&str, Json); N]) -> Json {
    Json::Object(fields.map(|(k, v)| (k.into(), v)).into())
}

fn quote(f: &mut Formatter, s: &str) -> Result {
    f.write_char('"')?;
    for c in s.chars() {
        match c {
            '"' | '\\' => write!(f, "\\{c}")?,
            c if c < ' ' => write!(f, "\\u{:04x}", c as u32)?,
            c => f.write_char(c)?,
        }
    }
    f.write_char('"')
}

impl Json {
    /// `indent` is the depth of the line, or `None` to write on a single one.
    fn write(&self, f: &mut Formatter, indent: Option<usize>) -> Result {
        let inner = indent.map(|n| n + 1);
        let line = |f: &mut Formatter, depth: Option<usize>| match depth {
            Some(n) => write!(f, "\n{:1$}", "", n * 2),
            None => Ok(()),
        };
        match self {
            // JSON has no infinity.
            Json::Number(n) if n.is_finite() => write!(f, "{n}"),
            Json::Null | Json::Number(_) => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::String(s) => quote(f, s),
            Json::Array(items) => {
                f.write_char('[')?;
                for (i, item) in items.iter().enumerate() {
                    f.write_str(if i > 0 { "," } else { "" })?;
                    line(f, inner)?;
                    item.write(f, inner)?;
                }
                if !items.is_empty() {
                    line(f, indent)?;
                }
                f.write_char(']')
            }
            Json::Object(fields) => {
                f.write_char('{')?;
                for (i, (key, value)) in fields.iter().enumerate() {
                    f.write_str(if i > 0 { "," } else { "" })?;
                    line(f, inner)?;
                    quote(f, key)?;
                    f.write_str(if indent.is_some() { ": " } else { ":" })?;
                    value.write(f, inner)?;
                }
                if !fields.is_empty() {
                    line(f, indent)?;
                }
                f.write_char('}')
            }
        }
    }
}

/// On one line, or on several with `{:#}` for a file that people may open.
impl Display for Json {
    fn fmt(&self, f: &mut Formatter) -> Result {
        self.write(f, f.alternate().then_some(0))
    }
}

pub fn parse_json(body: &[u8]) -> Option<Json> {
    let mut parser = Parser {
        text: std::str::from_utf8(body).ok()?,
    };
    let value = parser.value(0)?;
    parser.space();
    parser.text.is_empty().then_some(value)
}

struct Parser<'a> {
    /// What is left to read.
    text: &'a str,
}

impl Parser<'_> {
    fn space(&mut self) {
        self.text = self.text.trim_start_matches([' ', '\t', '\r', '\n']);
    }

    /// Skips spaces, then consumes `token` if it comes next.
    fn eat(&mut self, token: &str) -> bool {
        self.space();
        let rest = self.text.strip_prefix(token);
        self.text = rest.unwrap_or(self.text);
        rest.is_some()
    }

    fn value(&mut self, depth: u32) -> Option<Json> {
        // The text comes from the network: deep nesting must not overflow the stack.
        if depth > 64 {
            return None;
        }
        if self.eat("null") {
            return Some(Json::Null);
        }
        if self.eat("true") {
            return Some(Json::Bool(true));
        }
        if self.eat("false") {
            return Some(Json::Bool(false));
        }
        if self.eat("\"") {
            return self.string().map(Json::String);
        }
        if self.eat("[") {
            let mut items = Vec::new();
            if self.eat("]") {
                return Some(Json::Array(items));
            }
            loop {
                items.push(self.value(depth + 1)?);
                if self.eat("]") {
                    return Some(Json::Array(items));
                }
                if !self.eat(",") {
                    return None;
                }
            }
        }
        if self.eat("{") {
            let mut fields = Vec::new();
            if self.eat("}") {
                return Some(Json::Object(fields));
            }
            loop {
                if !self.eat("\"") {
                    return None;
                }
                let key = self.string()?;
                if !self.eat(":") {
                    return None;
                }
                fields.push((key, self.value(depth + 1)?));
                if self.eat("}") {
                    return Some(Json::Object(fields));
                }
                if !self.eat(",") {
                    return None;
                }
            }
        }
        let is_number = |c: char| c.is_ascii_digit() || "+-.eE".contains(c);
        let end = self.text.find(|c| !is_number(c));
        let (number, rest) = self.text.split_at(end.unwrap_or(self.text.len()));
        self.text = rest;
        number.parse().ok().map(Json::Number)
    }

    /// The rest of a string whose opening quote is consumed.
    fn string(&mut self) -> Option<String> {
        let mut out = String::new();
        loop {
            let end = self.text.find(|c| c == '"' || c == '\\' || c < ' ')?;
            out += &self.text[..end];
            let mut rest = self.text[end..].chars();
            let stop = rest.next()?;
            if stop == '"' {
                self.text = rest.as_str();
                return Some(out);
            }
            if stop != '\\' {
                return None;
            }
            let escape = rest.next()?;
            self.text = rest.as_str();
            out.push(match escape {
                '"' | '\\' | '/' => escape,
                'b' => '\u{8}',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'u' => self.unicode()?,
                _ => return None,
            });
        }
    }

    /// The character of a \u escape, joined with a second one when they form a pair.
    fn unicode(&mut self) -> Option<char> {
        let first = self.hex4()?;
        if (0xD800..0xDC00).contains(&first) && self.text.starts_with("\\u") {
            let after_first = self.text;
            self.text = &self.text[2..];
            let second = self.hex4()?;
            if (0xDC00..0xE000).contains(&second) {
                return char::from_u32(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00));
            }
            self.text = after_first;
        }
        // Half a pair stands for no character.
        Some(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER))
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.text.get(..4)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.text = &self.text[4..];
        u32::from_str_radix(digits, 16).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Malformed and hostile input is tested in `lyrics`.
    #[test]
    fn what_is_written_reads_back() {
        let v = object([
            ("a \"key\"\n", "é\\ \u{1} 東".into()),
            (
                "n",
                Json::Array(vec![Json::Number(-1.5), Json::Null, Json::Bool(true)]),
            ),
            ("o", object([])),
        ]);
        assert_eq!(parse_json(v.to_string().as_bytes()), Some(v.clone()));
        assert_eq!(parse_json(format!("{v:#}").as_bytes()), Some(v));
        let nested = object([("a", Json::Array(vec![Json::Null])), ("b", object([]))]);
        let lines = "{\n  \"a\": [\n    null\n  ],\n  \"b\": {}\n}";
        assert_eq!(format!("{nested:#}"), lines);
        assert_eq!(Json::Number(f64::NAN).to_string(), "null");
    }
}
