//! A reader for protobuf's text format, enough for cel-spec's conformance
//! test files: messages as trees of named fields, no schema.

/// A message: its fields in file order. A repeated field appears once per
/// element.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub fields: Vec<(String, Field)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    /// A string literal, decoded to its bytes.
    Bytes(Vec<u8>),
    /// Any other scalar token: a number, `true`, an enum value's name.
    Token(String),
    Message(Message),
}

impl Message {
    pub fn get(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, f)| f)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Field> + 'a {
        self.fields
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, f)| f)
    }

    pub fn message(&self, name: &str) -> Option<&Message> {
        match self.get(name)? {
            Field::Message(m) => Some(m),
            _ => None,
        }
    }

    pub fn messages<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Message> + 'a {
        self.all(name).filter_map(|f| match f {
            Field::Message(m) => Some(m),
            _ => None,
        })
    }

    /// A string field, as UTF-8.
    pub fn string(&self, name: &str) -> Option<String> {
        match self.get(name)? {
            Field::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
            Field::Token(t) => Some(t.clone()),
            Field::Message(_) => None,
        }
    }

    pub fn token(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Field::Token(t) => Some(t),
            _ => None,
        }
    }

    pub fn flag(&self, name: &str) -> bool {
        matches!(self.token(name), Some("true" | "True" | "t" | "1"))
    }
}

pub fn parse(text: &str) -> Result<Message, String> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    let m = p.message(None)?;
    p.skip();
    if p.i < p.s.len() {
        return Err(p.error("unexpected text"));
    }
    Ok(m)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn error(&self, what: &str) -> String {
        let line = self.s[..self.i.min(self.s.len())]
            .iter()
            .filter(|&&c| c == b'\n')
            .count()
            + 1;
        format!("line {line}: {what}")
    }

    fn skip(&mut self) {
        while self.i < self.s.len() {
            match self.s[self.i] {
                b' ' | b'\t' | b'\n' | b'\r' => self.i += 1,
                b'#' => {
                    while self.i < self.s.len() && self.s[self.i] != b'\n' {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn message(&mut self, end: Option<u8>) -> Result<Message, String> {
        let mut m = Message::default();
        loop {
            match self.peek() {
                None if end.is_none() => return Ok(m),
                None => return Err(self.error("unclosed message")),
                Some(c) if Some(c) == end => {
                    self.i += 1;
                    return Ok(m);
                }
                Some(_) => {}
            }
            let name = self.name()?;
            let colon = self.eat(b':');
            match self.peek() {
                Some(b'{') | Some(b'<') => {
                    let close = if self.s[self.i] == b'{' { b'}' } else { b'>' };
                    self.i += 1;
                    m.fields
                        .push((name, Field::Message(self.message(Some(close))?)));
                }
                Some(b'[') if colon => {
                    self.i += 1;
                    while !self.eat(b']') {
                        let v = self.value()?;
                        m.fields.push((name.clone(), v));
                        self.eat(b',');
                    }
                }
                _ if colon => {
                    let v = self.value()?;
                    m.fields.push((name, v));
                }
                _ => return Err(self.error(&format!("no value for {name}"))),
            }
            if !self.eat(b',') {
                self.eat(b';');
            }
        }
    }

    /// A field name, or an extension or Any type URL in brackets.
    fn name(&mut self) -> Result<String, String> {
        self.skip();
        let start = self.i;
        if self.eat(b'[') {
            while self.i < self.s.len() && self.s[self.i] != b']' {
                self.i += 1;
            }
            self.i += 1;
            return Ok(String::from_utf8_lossy(&self.s[start..self.i]).into_owned());
        }
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_')
        {
            self.i += 1;
        }
        if start == self.i {
            return Err(self.error("expected a field name"));
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
    }

    fn value(&mut self) -> Result<Field, String> {
        match self.peek() {
            Some(b'"') | Some(b'\'') => {
                let mut bytes = Vec::new();
                while matches!(self.peek(), Some(b'"') | Some(b'\'')) {
                    bytes.extend(self.string()?);
                }
                Ok(Field::Bytes(bytes))
            }
            Some(b'{') | Some(b'<') => {
                let close = if self.s[self.i] == b'{' { b'}' } else { b'>' };
                self.i += 1;
                Ok(Field::Message(self.message(Some(close))?))
            }
            Some(_) => {
                let start = self.i;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_alphanumeric() || b"-+._".contains(&self.s[self.i]))
                {
                    self.i += 1;
                }
                if start == self.i {
                    return Err(self.error("expected a value"));
                }
                Ok(Field::Token(
                    String::from_utf8_lossy(&self.s[start..self.i]).into_owned(),
                ))
            }
            None => Err(self.error("expected a value")),
        }
    }

    /// A quoted string with C escapes, as bytes.
    fn string(&mut self) -> Result<Vec<u8>, String> {
        let quote = self.s[self.i];
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return Err(self.error("unclosed string"));
            };
            self.i += 1;
            if c == quote {
                return Ok(out);
            }
            if c != b'\\' {
                out.push(c);
                continue;
            }
            let Some(&e) = self.s.get(self.i) else {
                return Err(self.error("unclosed string"));
            };
            self.i += 1;
            match e {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'r' => out.push(b'\r'),
                b'a' => out.push(7),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'v' => out.push(11),
                b'?' => out.push(b'?'),
                b'x' | b'X' => {
                    let n = self.digits(16, 2);
                    out.push(n as u8);
                }
                b'0'..=b'7' => {
                    self.i -= 1;
                    let n = self.digits(8, 3);
                    out.push(n as u8);
                }
                b'u' | b'U' => {
                    let n = self.digits(16, if e == b'u' { 4 } else { 8 });
                    let c = char::from_u32(n).ok_or_else(|| self.error("bad unicode escape"))?;
                    let mut buf = [0; 4];
                    out.extend(c.encode_utf8(&mut buf).as_bytes());
                }
                other => out.push(other),
            }
        }
    }

    fn digits(&mut self, radix: u32, max: usize) -> u32 {
        let mut n = 0;
        for _ in 0..max {
            match self
                .s
                .get(self.i)
                .and_then(|&c| (c as char).to_digit(radix))
            {
                Some(d) => {
                    n = n * radix + d;
                    self.i += 1;
                }
                None => break,
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_messages_strings_and_lists() {
        let m = parse(
            r#"
            name: "basic"  # a comment
            section {
              test { name: "a" expr: "'\x41' + \"b\"" value: { int64_value: -1 } }
              test < name: 'b' "c" disable_check: true >
            }
            list: [1, 2]
            [type.googleapis.com/x.Y] { v: 1 }
            "#,
        )
        .unwrap();
        assert_eq!(m.string("name").as_deref(), Some("basic"));
        let tests: Vec<_> = m.message("section").unwrap().messages("test").collect();
        assert_eq!(tests[0].string("expr").as_deref(), Some("'\x41' + \"b\""));
        assert_eq!(
            tests[0].message("value").unwrap().token("int64_value"),
            Some("-1")
        );
        assert_eq!(tests[1].string("name").as_deref(), Some("bc"));
        assert!(tests[1].flag("disable_check"));
        assert_eq!(m.all("list").count(), 2);
        assert!(m.message("[type.googleapis.com/x.Y]").is_some());
    }
}
