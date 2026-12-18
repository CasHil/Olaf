// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! A JSON reader with the rules of Zig's `std.json` for a dynamic `Value`:
//! numbers without `.`, `e` or `E` (and not `-0`) are integers when they fit
//! an `i64`, other finite numbers are floats, the rest number strings;
//! duplicate object keys are an error; objects keep their key order.

use crate::error::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Integer(i64),
    Float(f64),
    NumberString(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The value of `key` in an object.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Sets `key` of an object: in place when it is there, else at the end
    /// (Zig's `ObjectMap.put`). Does nothing to other values.
    pub fn put(&mut self, key: &str, value: Value) {
        if let Value::Object(entries) = self {
            match entries.iter_mut().find(|(k, _)| k == key) {
                Some((_, v)) => *v = value,
                None => entries.push((key.to_owned(), value)),
            }
        }
    }

    /// A number in any of its parsed forms (`envelope.number`).
    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Integer(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            Value::NumberString(s) => crate::zfmt::parse_float(s),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
}

/// Parses one JSON document.
pub fn parse(text: &[u8]) -> Result<Value, Error> {
    parse_document(text, false)
}

/// Parses one JSON document with every number kept as written
/// (`parse_numbers = false`), so it can be repeated byte for byte.
pub fn parse_numbers_as_text(text: &[u8]) -> Result<Value, Error> {
    parse_document(text, true)
}

fn parse_document(text: &[u8], numbers_as_text: bool) -> Result<Value, Error> {
    let mut p = Parser {
        s: text,
        at: 0,
        depth: 0,
        numbers_as_text,
    };
    p.blank();
    let v = p.value()?;
    p.blank();
    if p.at != p.s.len() {
        return Err(Error::SyntaxError);
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    depth: usize,
    numbers_as_text: bool,
}

impl Parser<'_> {
    fn blank(&mut self) {
        while matches!(self.s.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Result<u8, Error> {
        self.s
            .get(self.at)
            .copied()
            .ok_or(Error::UnexpectedEndOfInput)
    }

    fn literal(&mut self, word: &[u8], v: Value) -> Result<Value, Error> {
        for &b in word {
            if self.peek()? != b {
                return Err(Error::SyntaxError);
            }
            self.at += 1;
        }
        Ok(v)
    }

    fn value(&mut self) -> Result<Value, Error> {
        match self.peek()? {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => Ok(Value::String(self.string()?)),
            b't' => self.literal(b"true", Value::Bool(true)),
            b'f' => self.literal(b"false", Value::Bool(false)),
            b'n' => self.literal(b"null", Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(Error::SyntaxError),
        }
    }

    fn nest(&mut self) -> Result<(), Error> {
        self.depth += 1;
        // Zig's default nesting limit is far above any configuration.
        if self.depth > 10_000 {
            return Err(Error::ExceededMaxDepth);
        }
        Ok(())
    }

    fn object(&mut self) -> Result<Value, Error> {
        self.nest()?;
        self.at += 1;
        let mut entries: Vec<(String, Value)> = Vec::new();
        self.blank();
        if self.peek()? == b'}' {
            self.at += 1;
            self.depth -= 1;
            return Ok(Value::Object(entries));
        }
        loop {
            self.blank();
            if self.peek()? != b'"' {
                return Err(Error::SyntaxError);
            }
            let key = self.string()?;
            self.blank();
            if self.peek()? != b':' {
                return Err(Error::SyntaxError);
            }
            self.at += 1;
            self.blank();
            let v = self.value()?;
            if entries.iter().any(|(k, _)| *k == key) {
                return Err(Error::DuplicateField);
            }
            entries.push((key, v));
            self.blank();
            match self.peek()? {
                b',' => self.at += 1,
                b'}' => {
                    self.at += 1;
                    self.depth -= 1;
                    return Ok(Value::Object(entries));
                }
                _ => return Err(Error::SyntaxError),
            }
        }
    }

    fn array(&mut self) -> Result<Value, Error> {
        self.nest()?;
        self.at += 1;
        let mut items = Vec::new();
        self.blank();
        if self.peek()? == b']' {
            self.at += 1;
            self.depth -= 1;
            return Ok(Value::Array(items));
        }
        loop {
            self.blank();
            items.push(self.value()?);
            self.blank();
            match self.peek()? {
                b',' => self.at += 1,
                b']' => {
                    self.at += 1;
                    self.depth -= 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(Error::SyntaxError),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        let mut v = 0;
        for _ in 0..4 {
            let d = (self.peek()? as char)
                .to_digit(16)
                .ok_or(Error::SyntaxError)?;
            v = v * 16 + d;
            self.at += 1;
        }
        Ok(v)
    }

    fn string(&mut self) -> Result<String, Error> {
        self.at += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let b = self.peek()?;
            self.at += 1;
            match b {
                b'"' => return String::from_utf8(out).map_err(|_| Error::SyntaxError),
                b'\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let c = if (0xD800..0xDC00).contains(&hi) {
                                if self.peek()? != b'\\' {
                                    return Err(Error::SyntaxError);
                                }
                                self.at += 1;
                                if self.peek()? != b'u' {
                                    return Err(Error::SyntaxError);
                                }
                                self.at += 1;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return Err(Error::SyntaxError);
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return Err(Error::SyntaxError);
                            } else {
                                hi
                            };
                            let ch = char::from_u32(c).ok_or(Error::SyntaxError)?;
                            let mut buf = [0; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(Error::SyntaxError),
                    }
                }
                0..=0x1f => return Err(Error::SyntaxError),
                _ => out.push(b),
            }
        }
    }

    fn number(&mut self) -> Result<Value, Error> {
        let start = self.at;
        if self.peek()? == b'-' {
            self.at += 1;
        }
        match self.peek()? {
            b'0' => self.at += 1,
            b'1'..=b'9' => {
                while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
            }
            _ => return Err(Error::SyntaxError),
        }
        if self.s.get(self.at) == Some(&b'.') {
            self.at += 1;
            if !self.peek()?.is_ascii_digit() {
                return Err(Error::SyntaxError);
            }
            while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                self.at += 1;
            }
        }
        if matches!(self.s.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek()?, b'+' | b'-') {
                self.at += 1;
            }
            if !self.peek()?.is_ascii_digit() {
                return Err(Error::SyntaxError);
            }
            while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                self.at += 1;
            }
        }
        // A number must be followed by a delimiter.
        if self
            .s
            .get(self.at)
            .is_some_and(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}'))
        {
            return Err(Error::SyntaxError);
        }
        let text = std::str::from_utf8(&self.s[start..self.at]).map_err(|_| Error::SyntaxError)?;
        if self.numbers_as_text {
            return Ok(Value::NumberString(text.to_owned()));
        }
        let integer_like = text != "-0" && !text.contains(['.', 'e', 'E']);
        if integer_like {
            return Ok(match text.parse::<i64>() {
                Ok(i) => Value::Integer(i),
                Err(_) => Value::NumberString(text.to_owned()),
            });
        }
        let f: f64 = text.parse().map_err(|_| Error::SyntaxError)?;
        Ok(if f.is_finite() {
            Value::Float(f)
        } else {
            Value::NumberString(text.to_owned())
        })
    }
}

/// Writes `v` compactly, as Zig's `std.json.Stringify.value` with default
/// options does for the strings and objects the CLI prints.
pub fn write(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Integer(i) => out.extend_from_slice(i.to_string().as_bytes()),
        Value::Float(f) => out.extend_from_slice(crate::zfmt::shortest(*f).as_bytes()),
        Value::NumberString(s) => out.extend_from_slice(s.as_bytes()),
        Value::String(s) => write_string(out, s.as_bytes()),
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write(out, item);
            }
            out.push(b']');
        }
        Value::Object(entries) => {
            out.push(b'{');
            for (i, (k, item)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_string(out, k.as_bytes());
                out.push(b':');
                write(out, item);
            }
            out.push(b'}');
        }
    }
}

/// Writes `v` as `std.json.Stringify` does with `.whitespace = .indent_2`,
/// starting at nesting `level`.
pub fn write_pretty(out: &mut Vec<u8>, v: &Value, level: usize) {
    let indent = |out: &mut Vec<u8>, n: usize| {
        out.push(b'\n');
        out.extend(std::iter::repeat_n(b' ', 2 * n));
    };
    match v {
        Value::Array(items) if !items.is_empty() => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                indent(out, level + 1);
                write_pretty(out, item, level + 1);
            }
            indent(out, level);
            out.push(b']');
        }
        Value::Object(entries) if !entries.is_empty() => {
            out.push(b'{');
            for (i, (k, item)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                indent(out, level + 1);
                write_string(out, k.as_bytes());
                out.extend_from_slice(b": ");
                write_pretty(out, item, level + 1);
            }
            indent(out, level);
            out.push(b'}');
        }
        other => write(out, other),
    }
}

/// A string as `std.json.Stringify` escapes it by default.
pub fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for &b in s {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            8 => out.extend_from_slice(b"\\b"),
            12 => out.extend_from_slice(b"\\f"),
            0..=0x1f => out.extend_from_slice(format!("\\u{b:0>4x}").as_bytes()),
            _ => out.push(b),
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_zig() {
        assert_eq!(parse(b"5").unwrap(), Value::Integer(5));
        assert_eq!(parse(b"-0").unwrap(), Value::Float(-0.0));
        assert_eq!(parse(b"1.5e2").unwrap(), Value::Float(150.0));
        assert_eq!(
            parse(b"99999999999999999999").unwrap(),
            Value::NumberString("99999999999999999999".into())
        );
        assert_eq!(
            parse(b"1e999").unwrap(),
            Value::NumberString("1e999".into())
        );
        assert_eq!(parse(b"01"), Err(Error::SyntaxError));
    }

    #[test]
    fn objects_and_errors() {
        let v = parse(br#" {"a": [1, "x\u00e9"], "b": {}} "#).unwrap();
        assert_eq!(v.get("b"), Some(&Value::Object(vec![])));
        assert_eq!(parse(br#"{"a":1,"a":2}"#), Err(Error::DuplicateField));
        assert_eq!(parse(b"{"), Err(Error::UnexpectedEndOfInput));
        assert_eq!(parse(b""), Err(Error::UnexpectedEndOfInput));
        assert_eq!(parse(b"[1,]"), Err(Error::SyntaxError));
        assert_eq!(parse(b"{} x"), Err(Error::SyntaxError));
        let mut out = Vec::new();
        write(&mut out, &v);
        assert_eq!(out, "{\"a\":[1,\"x\u{e9}\"],\"b\":{}}".as_bytes());
    }
}
