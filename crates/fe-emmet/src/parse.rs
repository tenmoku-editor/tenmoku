//! A markup abbreviation parsed into a tree of elements and groups, in one
//! pass: `ul>li.item$*3` is an element `ul` whose child `li` has a class
//! with a numbering token and repeats 3 times. Nothing is unrolled here;
//! `markup` does that.
//!
//! The grammar is Emmet's (`@emmetio/abbreviation`):
//!
//! - an element is a name (`div`, `h$`, `a:link`, `!`), then in any order
//!   `#id`, `.class`, `[attributes]`, `{text}`, `*N` (or a bare `*`, as
//!   many as the wrapped lines) and a closing `/`; it needs at least one
//!   of the name, an attribute or the text;
//! - `>` makes the next element a child, `+` a sibling, `^` climbs out a
//!   level (repeatable), and `( )` groups, with its own `*N`; each needs an
//!   element or group after it, and a group one inside it;
//! - `$` numbers a repeated element (`$$` pads to two digits, `$@-`
//!   counts down, `$@3` starts at 3, `$@^` uses the repeat a level up);
//!   `$#` is where a wrapped line goes; `${1}`, `${1:text}` and `${name}`
//!   are fields and variables, in attribute values and text;
//! - `\` makes the next character literal.

use crate::{Error, MAX_DEPTH, MAX_ELEMENTS};

/// A parsed abbreviation: its nodes, and the top level's.
#[derive(Debug, Default)]
pub(crate) struct Ast {
    pub(crate) nodes: Vec<Node>,
    pub(crate) roots: Vec<usize>,
}

/// An element or a group, and its children (indices into [`Ast::nodes`]).
#[derive(Debug)]
pub(crate) struct Node {
    /// `None` for a group.
    pub(crate) element: Option<Element>,
    pub(crate) repeat: Option<Repeat>,
    pub(crate) children: Vec<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Element {
    /// Empty if it has none (`.x`, `{text}`).
    pub(crate) name: Vec<Token>,
    pub(crate) attributes: Vec<Attribute>,
    pub(crate) text: Option<Vec<Token>>,
    /// Written with a closing `/`.
    pub(crate) self_closing: bool,
}

impl Element {
    fn is_empty(&self) -> bool {
        self.name.is_empty() && self.attributes.is_empty() && self.text.is_none()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Attribute {
    /// Empty for a quoted value without a name, which is dropped.
    pub(crate) name: Vec<Token>,
    pub(crate) value: Option<Vec<Token>>,
    pub(crate) quote: Quote,
    /// `[disabled.]`: written with a trailing `.`.
    pub(crate) boolean: bool,
    /// `[!href]`: written with a leading `!`, output only with a value.
    pub(crate) implied: bool,
}

/// How an attribute's value was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quote {
    Raw,
    Single,
    Double,
    /// `{…}`, output as `={…}`.
    Expression,
}

/// A piece of a name, attribute value or text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Text(String),
    /// `$`, `$$@-3`, ….
    Number {
        size: usize,
        reverse: bool,
        base: usize,
        /// How many repeats up (`$@^`).
        parent: usize,
    },
    /// `${1}`, `${1:text}`; `index` is `None` for a variable, `${lang}`,
    /// whose name is `placeholder`.
    Field {
        index: Option<u32>,
        placeholder: String,
    },
    /// `$#`.
    Line,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Repeat {
    /// 1 for a bare `*`.
    pub(crate) count: usize,
    /// A bare `*`: once a wrapped line.
    pub(crate) implicit: bool,
}

/// `source` parsed.
pub(crate) fn parse(source: &str) -> Result<Ast, Error> {
    let mut parser = Parser {
        source,
        bytes: source.as_bytes(),
        pos: 0,
        ast: Ast::default(),
    };
    let roots = parser.statements(0)?;
    if parser.pos < parser.bytes.len() {
        return Err(parser.invalid("unexpected character"));
    }
    parser.ast.roots = roots;
    Ok(parser.ast)
}

struct Parser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    ast: Ast,
}

/// Characters of an element name, class or id, besides `$` tokens.
fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'!') || b >= 0x80
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn eat(&mut self, b: u8) -> bool {
        let found = self.peek() == Some(b);
        if found {
            self.pos += 1;
        }
        found
    }

    fn invalid(&self, message: &'static str) -> Error {
        Error::Invalid {
            at: self.pos,
            message,
        }
    }

    fn push(&mut self, node: Node) -> usize {
        self.ast.nodes.push(node);
        self.ast.nodes.len() - 1
    }

    /// Statements joined by `>`, `+` and `^`, up to the end or a `)`;
    /// `depth` is how deep the enclosing groups and elements are.
    fn statements(&mut self, depth: usize) -> Result<Vec<usize>, Error> {
        let mut top = Vec::new();
        // The node whose children the next statement joins, `None` for
        // `top`, and the ones `^` climbs back to.
        let mut context: Option<usize> = None;
        let mut stack: Vec<Option<usize>> = Vec::new();
        loop {
            let node = if let Some(node) = self.element()? {
                node
            } else if self.peek() == Some(b'(') {
                self.group(depth + stack.len())?
            } else {
                // At the start, or after `>`, `+` or `^`: nothing to join.
                return Err(self.invalid("expected an element or a group"));
            };
            match context {
                Some(parent) => self.ast.nodes[parent].children.push(node),
                None => top.push(node),
            }
            if self.eat(b'>') {
                if depth + stack.len() + 1 > MAX_DEPTH {
                    return Err(Error::TooLarge);
                }
                stack.push(context);
                context = Some(node);
            } else if self.eat(b'+') {
                continue;
            } else if self.eat(b'^') {
                loop {
                    if let Some(up) = stack.pop() {
                        context = up;
                    }
                    if !self.eat(b'^') {
                        break;
                    }
                }
            } else {
                break;
            }
        }
        Ok(top)
    }

    fn group(&mut self, depth: usize) -> Result<usize, Error> {
        let open = self.pos;
        self.pos += 1;
        if depth + 1 > MAX_DEPTH {
            return Err(Error::TooLarge);
        }
        let children = self.statements(depth + 1)?;
        if !self.eat(b')') {
            return Err(Error::Invalid {
                at: open,
                message: "unclosed (",
            });
        }
        let repeat = self.repeat()?;
        Ok(self.push(Node {
            element: None,
            repeat,
            children,
        }))
    }

    fn element(&mut self) -> Result<Option<usize>, Error> {
        let mut element = Element {
            name: self.name()?,
            ..Element::default()
        };
        let mut repeat = None;
        loop {
            match self.peek() {
                Some(b'*') if repeat.is_none() && !element.is_empty() => repeat = self.repeat()?,
                Some(b'{') if element.text.is_none() => element.text = Some(self.text()?),
                Some(kind @ (b'#' | b'.')) => element.attributes.push(self.shorthand(kind)?),
                Some(b'[') => self.attribute_set(&mut element.attributes)?,
                Some(b'/') if !element.is_empty() => {
                    self.pos += 1;
                    element.self_closing = true;
                    if repeat.is_none() && self.peek() == Some(b'*') {
                        repeat = self.repeat()?;
                    }
                    break;
                }
                _ => break,
            }
        }
        if element.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.push(Node {
            element: Some(element),
            repeat,
            children: Vec::new(),
        })))
    }

    /// `*N` or a bare `*`, if there's one here.
    fn repeat(&mut self) -> Result<Option<Repeat>, Error> {
        if !self.eat(b'*') {
            return Ok(None);
        }
        let start = self.pos;
        let mut count: usize = 0;
        while let Some(digit @ b'0'..=b'9') = self.peek() {
            count = count
                .saturating_mul(10)
                .saturating_add(usize::from(digit - b'0'));
            self.pos += 1;
        }
        if count > MAX_ELEMENTS {
            return Err(Error::TooLarge);
        }
        let implicit = self.pos == start;
        Ok(Some(Repeat {
            count: count.max(1),
            implicit,
        }))
    }

    /// An element name, class or id: name characters and `$` numbering.
    fn name(&mut self) -> Result<Vec<Token>, Error> {
        let mut tokens = Vec::new();
        let mut text = String::new();
        while let Some(b) = self.peek() {
            if b == b'\\' && self.pos + 1 < self.bytes.len() {
                self.pos += 1;
                self.literal_char(&mut text);
            } else if b == b'$' {
                flush(&mut text, &mut tokens);
                tokens.push(self.dollar(false)?);
            } else if is_name_byte(b)
                || (b == b'/'
                    && !text.is_empty()
                    && self.pos > 0
                    && self.bytes[self.pos - 1].is_ascii_digit()
                    && self.peek_at(1).is_some_and(|b| b.is_ascii_digit()))
            {
                // `/` between digits is a class's (`w-1/2`), not a close.
                self.literal_char(&mut text);
            } else {
                break;
            }
        }
        flush(&mut text, &mut tokens);
        Ok(tokens)
    }

    /// Takes the character at `pos` into `text`.
    fn literal_char(&mut self, text: &mut String) {
        let ch = self.source[self.pos..].chars().next().unwrap_or('\\');
        text.push(ch);
        self.pos += ch.len_utf8();
    }

    /// `#id` or `.class`: `kind` and a value, quoted or as a name.
    fn shorthand(&mut self, kind: u8) -> Result<Attribute, Error> {
        self.pos += 1;
        // `..x` is one class, as Emmet reads it outside its CSS-modules
        // options.
        while self.eat(kind) {}
        let name = if kind == b'#' { "id" } else { "class" };
        let (value, quote) = match self.peek() {
            Some(q @ (b'"' | b'\'')) => (Some(self.quoted(q)?), quote_of(q)),
            _ => {
                let value = self.name()?;
                ((!value.is_empty()).then_some(value), Quote::Raw)
            }
        };
        Ok(Attribute {
            name: vec![Token::Text(name.to_string())],
            value,
            quote,
            boolean: false,
            implied: false,
        })
    }

    /// `[a=1 b="x y" c]`, its attributes appended to `out`.
    fn attribute_set(&mut self, out: &mut Vec<Attribute>) -> Result<(), Error> {
        let open = self.pos;
        self.pos += 1;
        loop {
            while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
                self.pos += 1;
            }
            match self.peek() {
                None => {
                    return Err(Error::Invalid {
                        at: open,
                        message: "unclosed [",
                    });
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(q @ (b'"' | b'\'')) => {
                    let value = self.quoted(q)?;
                    out.push(Attribute {
                        name: Vec::new(),
                        value: Some(value),
                        quote: quote_of(q),
                        boolean: false,
                        implied: false,
                    });
                }
                Some(_) => out.push(self.attribute()?),
            }
        }
    }

    fn attribute(&mut self) -> Result<Attribute, Error> {
        let mut name = self.attribute_name()?;
        if name.is_empty() {
            return Err(self.invalid("unexpected character in attributes"));
        }
        let mut implied = false;
        let mut boolean = false;
        if let Some(Token::Text(first)) = name.first_mut()
            && let Some(rest) = first.strip_prefix('!')
        {
            implied = true;
            *first = rest.to_string();
        }
        if let Some(Token::Text(last)) = name.last_mut()
            && let Some(rest) = last.strip_suffix('.')
        {
            boolean = true;
            *last = rest.to_string();
        }
        let (value, quote) = if self.eat(b'=') {
            match self.peek() {
                Some(q @ (b'"' | b'\'')) => (Some(self.quoted(q)?), quote_of(q)),
                Some(b'{') => (Some(self.text()?), Quote::Expression),
                _ => (Some(self.unquoted()?), Quote::Raw),
            }
        } else {
            (None, Quote::Raw)
        };
        Ok(Attribute {
            name,
            value,
            quote,
            boolean,
            implied,
        })
    }

    fn attribute_name(&mut self) -> Result<Vec<Token>, Error> {
        let mut tokens = Vec::new();
        let mut text = String::new();
        while let Some(b) = self.peek() {
            match b {
                b'\\' if self.pos + 1 < self.bytes.len() => {
                    self.pos += 1;
                    self.literal_char(&mut text);
                }
                b'$' => {
                    flush(&mut text, &mut tokens);
                    tokens.push(self.dollar(false)?);
                }
                b'=' | b']' | b'[' | b'"' | b'\'' | b'{' | b'}' => break,
                _ if b.is_ascii_whitespace() => break,
                _ => self.literal_char(&mut text),
            }
        }
        flush(&mut text, &mut tokens);
        Ok(tokens)
    }

    /// An unquoted attribute value, up to whitespace or `]`.
    fn unquoted(&mut self) -> Result<Vec<Token>, Error> {
        let mut tokens = Vec::new();
        let mut text = String::new();
        while let Some(b) = self.peek() {
            match b {
                b'\\' if self.pos + 1 < self.bytes.len() => {
                    self.pos += 1;
                    self.literal_char(&mut text);
                }
                b'$' => {
                    flush(&mut text, &mut tokens);
                    tokens.push(self.dollar(true)?);
                }
                b']' => break,
                _ if b.is_ascii_whitespace() => break,
                _ => self.literal_char(&mut text),
            }
        }
        flush(&mut text, &mut tokens);
        Ok(tokens)
    }

    /// A value in `quote`s, without them.
    fn quoted(&mut self, quote: u8) -> Result<Vec<Token>, Error> {
        let open = self.pos;
        self.pos += 1;
        let mut tokens = Vec::new();
        let mut text = String::new();
        loop {
            match self.peek() {
                None => {
                    return Err(Error::Invalid {
                        at: open,
                        message: "unclosed quote",
                    });
                }
                Some(b) if b == quote => {
                    self.pos += 1;
                    break;
                }
                Some(b'\\') if self.pos + 1 < self.bytes.len() => {
                    self.pos += 1;
                    self.literal_char(&mut text);
                }
                Some(b'$') => {
                    flush(&mut text, &mut tokens);
                    tokens.push(self.dollar(true)?);
                }
                Some(_) => self.literal_char(&mut text),
            }
        }
        flush(&mut text, &mut tokens);
        Ok(tokens)
    }

    /// `{…}`, without the outer braces; braces inside nest.
    fn text(&mut self) -> Result<Vec<Token>, Error> {
        let open = self.pos;
        self.pos += 1;
        let mut depth = 1usize;
        let mut tokens = Vec::new();
        let mut text = String::new();
        loop {
            match self.peek() {
                None => {
                    return Err(Error::Invalid {
                        at: open,
                        message: "unclosed {",
                    });
                }
                Some(b'\\') if self.pos + 1 < self.bytes.len() => {
                    self.pos += 1;
                    self.literal_char(&mut text);
                }
                Some(b'$') => {
                    flush(&mut text, &mut tokens);
                    tokens.push(self.dollar(true)?);
                }
                Some(b'{') => {
                    depth += 1;
                    self.literal_char(&mut text);
                }
                Some(b'}') => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos += 1;
                        break;
                    }
                    self.literal_char(&mut text);
                }
                Some(_) => self.literal_char(&mut text),
            }
        }
        flush(&mut text, &mut tokens);
        Ok(tokens)
    }

    /// The token a `$` starts: a field (where `fields` allows them), `$#`
    /// or numbering.
    fn dollar(&mut self, fields: bool) -> Result<Token, Error> {
        if fields && self.peek_at(1) == Some(b'{') {
            return self.field();
        }
        if self.peek_at(1) == Some(b'#') {
            self.pos += 2;
            return Ok(Token::Line);
        }
        let mut size = 0;
        while self.eat(b'$') {
            size += 1;
        }
        let mut reverse = false;
        let mut base = 1;
        let mut parent = 0;
        if self.eat(b'@') {
            while self.eat(b'^') {
                parent += 1;
            }
            reverse = self.eat(b'-');
            let start = self.pos;
            let mut n: usize = 0;
            while let Some(digit @ b'0'..=b'9') = self.peek() {
                n = (n.checked_mul(10))
                    .and_then(|n| n.checked_add(usize::from(digit - b'0')))
                    .ok_or(Error::TooLarge)?;
                self.pos += 1;
            }
            if self.pos > start {
                base = n;
            }
        }
        Ok(Token::Number {
            size,
            reverse,
            base,
            parent,
        })
    }

    /// `${1}`, `${1:placeholder}` or `${name}`.
    fn field(&mut self) -> Result<Token, Error> {
        let open = self.pos;
        self.pos += 2;
        let start = self.pos;
        let mut index: u32 = 0;
        while let Some(digit @ b'0'..=b'9') = self.peek() {
            index = index
                .saturating_mul(10)
                .saturating_add(u32::from(digit - b'0'));
            self.pos += 1;
        }
        let numbered = self.pos > start;
        let placeholder = if !numbered || self.eat(b':') {
            // A placeholder's braces nest: `${1:a{b}}`.
            let from = self.pos;
            let mut depth = 0usize;
            loop {
                match self.peek() {
                    None => break,
                    Some(b'{') => depth += 1,
                    Some(b'}') if depth == 0 => break,
                    Some(b'}') => depth -= 1,
                    Some(_) => {}
                }
                self.pos += 1;
            }
            self.source[from..self.pos].to_string()
        } else {
            String::new()
        };
        if !self.eat(b'}') {
            return Err(Error::Invalid {
                at: open,
                message: "unclosed ${",
            });
        }
        Ok(Token::Field {
            index: numbered.then_some(index),
            placeholder,
        })
    }
}

fn quote_of(q: u8) -> Quote {
    if q == b'\'' {
        Quote::Single
    } else {
        Quote::Double
    }
}

fn flush(text: &mut String, tokens: &mut Vec<Token>) {
    if !text.is_empty() {
        tokens.push(Token::Text(std::mem::take(text)));
    }
}
