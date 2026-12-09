//! A parsed markup abbreviation expanded to snippet text, in Emmet's
//! steps: unroll the repeats and numbering (and place wrapped text),
//! replace snippet names with their abbreviations (`a` is `a[href]`,
//! `!` a whole document), give nameless elements their implicit tag,
//! merge repeated attributes, make lorem ipsum, then write the tree out
//! with Emmet's layout rules for HTML.

use std::collections::HashMap;

use crate::lorem::{self, Lorem};
use crate::parse::{self, Ast, Quote, Token};
use crate::{Error, Expansion, MAX_ELEMENTS, MAX_OUTPUT, Options, SelfClosing, Syntax, data};

/// How many elements and groups unrolling visits, at most, counting each
/// copy of a repeat: bounds repeats of nothing (`(li*)*1000` wrapping no
/// lines), which make no elements.
const MAX_STEPS: usize = 16 * MAX_ELEMENTS;

/// An unrolled element, or with no name and no attributes a piece of text.
#[derive(Clone, Debug, Default)]
struct Node {
    name: Option<String>,
    attributes: Vec<Attribute>,
    value: Option<Vec<Value>>,
    children: Vec<Node>,
    /// The copy this is of a repeat: its index and count.
    repeat: Option<(usize, usize)>,
    self_closing: bool,
}

impl Node {
    /// A text-only node, as a snippet's `{<!DOCTYPE html>}`.
    fn is_text(&self) -> bool {
        self.name.is_none() && self.attributes.is_empty()
    }

    fn is_inline(&self) -> bool {
        match &self.name {
            Some(name) => data::is_inline(name),
            None => self.value.is_some() && self.attributes.is_empty(),
        }
    }
}

#[derive(Clone, Debug)]
struct Attribute {
    name: String,
    value: Option<Vec<Value>>,
    quote: Quote,
    boolean: bool,
    implied: bool,
}

#[derive(Clone, Debug)]
enum Value {
    Text(String),
    /// A field: `scope` tells apart the abbreviation's own and each
    /// snippet's, so that one snippet's `${1}`s are one stop.
    Field {
        scope: usize,
        index: u32,
        placeholder: String,
    },
}

fn has_field(values: &[Value]) -> bool {
    values.iter().any(|v| matches!(v, Value::Field { .. }))
}

fn has_newline(values: &[Value]) -> bool {
    (values.iter()).any(|v| matches!(v, Value::Text(t) if t.contains(['\n', '\r'])))
}

pub(crate) fn expand(
    abbreviation: &str,
    content: Option<&[&str]>,
    options: &Options,
) -> Result<Expansion, Error> {
    if options.syntax == Syntax::Css {
        return Err(Error::Unsupported);
    }
    let ast = parse::parse(abbreviation)?;
    let mut expander = Expander {
        elements: 0,
        steps: 0,
        budget: MAX_OUTPUT,
        scopes: 1,
    };
    let (nodes, placed) = expander.unroll(&ast, 0, content)?;
    let mut stack = Vec::new();
    let mut nodes = expander.resolve(nodes, &mut stack)?;
    // Text no repeat or `$#` took goes in the deepest last element, once
    // snippets are resolved: inside `!`'s `body`, `c`'s comment.
    if let Some(content) = content
        && !placed
        && let Some(last) = nodes.last_mut()
    {
        let joined = content.join("\n");
        expander.spend(joined.len())?;
        place(deepest(last), vec![Value::Text(joined)]);
    }
    let mut lorem = Lorem::new();
    expander.transform(&mut nodes, None, None, &mut lorem)?;
    check_void(&nodes)?;
    let mut writer = Writer {
        out: String::new(),
        level: 0,
        line: 0,
        jsx: options.syntax == Syntax::Jsx,
        self_close: match (options.syntax, options.self_closing) {
            (Syntax::Html, SelfClosing::Html) => "",
            _ => " /",
        },
        stops: 0,
        numbers: HashMap::new(),
        has_final: false,
        in_quotes: false,
    };
    writer.items(&nodes, None);
    if !writer.has_final {
        writer.out.push_str("${0}");
    }
    if writer.out.len() > MAX_OUTPUT {
        return Err(Error::TooLarge);
    }
    Ok(Expansion {
        snippet: writer.out,
    })
}

/// What an expansion has used of its bounds.
struct Expander {
    elements: usize,
    /// Elements and groups unrolled, each copy of a repeat once, whether
    /// or not it made anything, so empty repeats are bounded too.
    steps: usize,
    /// Bytes of names, values and text still to spend.
    budget: usize,
    /// The next field scope.
    scopes: usize,
}

/// Unrolling one abbreviation: the repeats it's inside and the wrapped
/// text.
struct Unroll<'a> {
    scope: usize,
    /// Each enclosing repeat's index and count, innermost last.
    repeats: Vec<(usize, usize)>,
    text: Option<&'a [&'a str]>,
    /// `text`'s non-blank lines, which a bare `*` repeats over.
    lines: Vec<&'a str>,
    /// A `$#` placed a line in the repeat being unrolled.
    placed: bool,
    /// Some text was placed.
    used: bool,
}

impl Unroll<'_> {
    /// Wrapped line `at`, or all of them.
    fn line(&mut self, at: Option<usize>) -> String {
        self.used = true;
        let text = self.text.unwrap_or(&[]);
        match at {
            Some(at) => (self.lines.get(at).or_else(|| text.get(at)))
                .map_or_else(String::new, |line| line.to_string()),
            None => text.join("\n"),
        }
    }
}

impl Expander {
    fn spend(&mut self, bytes: usize) -> Result<(), Error> {
        self.budget = self.budget.checked_sub(bytes).ok_or(Error::TooLarge)?;
        Ok(())
    }

    fn step(&mut self) -> Result<(), Error> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(Error::TooLarge);
        }
        Ok(())
    }

    fn count_element(&mut self) -> Result<(), Error> {
        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(Error::TooLarge);
        }
        Ok(())
    }

    /// `ast` unrolled, its fields in `scope`, with `text`'s lines placed
    /// where bare `*` repeats and `$#` take them; and whether any was.
    fn unroll(
        &mut self,
        ast: &Ast,
        scope: usize,
        text: Option<&[&str]>,
    ) -> Result<(Vec<Node>, bool), Error> {
        let mut state = Unroll {
            scope,
            repeats: Vec::new(),
            text,
            lines: (text.unwrap_or(&[]).iter())
                .copied()
                .filter(|line| !line.trim().is_empty())
                .collect(),
            placed: false,
            used: false,
        };
        let nodes = self.statements(ast, &ast.roots, &mut state)?;
        Ok((nodes, state.used))
    }

    fn statements(
        &mut self,
        ast: &Ast,
        ids: &[usize],
        state: &mut Unroll<'_>,
    ) -> Result<Vec<Node>, Error> {
        let mut out = Vec::new();
        for &id in ids {
            // Every visit costs a step, even of a repeat made no times.
            self.step()?;
            let node = &ast.nodes[id];
            let Some(repeat) = node.repeat else {
                out.extend(self.node(ast, id, None, state)?);
                continue;
            };
            let count = if repeat.implicit && state.text.is_some() {
                state.lines.len()
            } else {
                repeat.count
            };
            state.repeats.push((0, count));
            for index in 0..count {
                if let Some(top) = state.repeats.last_mut() {
                    top.0 = index;
                }
                let mut items = self.node(ast, id, Some((index, count)), state)?;
                if repeat.implicit
                    && state.text.is_some()
                    && !state.placed
                    && let Some(last) = items.last_mut()
                {
                    let line = state.line(Some(index));
                    self.spend(line.len())?;
                    place(deepest(last), vec![Value::Text(line)]);
                }
                out.append(&mut items);
            }
            state.repeats.pop();
            if repeat.implicit {
                state.placed = true;
            }
        }
        Ok(out)
    }

    fn node(
        &mut self,
        ast: &Ast,
        id: usize,
        repeat: Option<(usize, usize)>,
        state: &mut Unroll<'_>,
    ) -> Result<Vec<Node>, Error> {
        self.step()?;
        let node = &ast.nodes[id];
        let Some(element) = &node.element else {
            let mut items = self.statements(ast, &node.children, state)?;
            for item in &mut items {
                item.repeat = item.repeat.or(repeat);
            }
            return Ok(items);
        };
        self.count_element()?;
        let name = self.string(&element.name, state)?;
        let mut out = Node {
            name: (!name.is_empty()).then_some(name),
            value: match &element.text {
                Some(text) => Some(self.values(text, state)?),
                None => None,
            },
            repeat,
            self_closing: element.self_closing,
            ..Node::default()
        };
        for attribute in &element.attributes {
            out.attributes.push(Attribute {
                name: self.string(&attribute.name, state)?,
                value: match &attribute.value {
                    Some(value) => Some(self.values(value, state)?),
                    None => None,
                },
                quote: attribute.quote,
                boolean: attribute.boolean,
                implied: attribute.implied,
            });
        }
        let children = self.statements(ast, &node.children, state)?;
        // Text without fields has its children beside it, not in it.
        if out.is_text() && out.value.as_deref().is_some_and(|v| !has_field(v)) {
            let mut items = vec![out];
            items.extend(children);
            return Ok(items);
        }
        out.children = children;
        Ok(vec![out])
    }

    /// Tokens as plain text: a field gives its placeholder.
    fn string(&mut self, tokens: &[Token], state: &mut Unroll<'_>) -> Result<String, Error> {
        let mut out = String::new();
        for value in self.values(tokens, state)? {
            match value {
                Value::Text(text) => out.push_str(&text),
                Value::Field { placeholder, .. } => out.push_str(&placeholder),
            }
        }
        Ok(out)
    }

    fn values(&mut self, tokens: &[Token], state: &mut Unroll<'_>) -> Result<Vec<Value>, Error> {
        let mut out: Vec<Value> = Vec::new();
        for token in tokens {
            let text = match token {
                Token::Text(text) => text.clone(),
                Token::Number {
                    size,
                    reverse,
                    base,
                    parent,
                } => {
                    let repeat = (state.repeats.len().checked_sub(parent + 1))
                        .and_then(|at| state.repeats.get(at));
                    match repeat {
                        Some(&(index, count)) => {
                            // `count - index - 1` is never negative.
                            let offset = if *reverse { count - index - 1 } else { index };
                            let n = base.checked_add(offset);
                            let n = n.ok_or(Error::TooLarge)?;
                            if *size > self.budget {
                                return Err(Error::TooLarge);
                            }
                            format!("{n:0size$}")
                        }
                        None => "$".repeat(*size),
                    }
                }
                Token::Field {
                    index: Some(index),
                    placeholder,
                } => {
                    self.spend(placeholder.len())?;
                    out.push(Value::Field {
                        scope: state.scope,
                        index: *index,
                        placeholder: placeholder.clone(),
                    });
                    continue;
                }
                Token::Field {
                    index: None,
                    placeholder,
                } => data::variable(placeholder).to_string(),
                Token::Line => {
                    state.placed = true;
                    let at = state.repeats.last().map(|&(index, _)| index);
                    state.line(at)
                }
            };
            self.spend(text.len())?;
            push_value_text(&mut out, &text);
        }
        Ok(out)
    }

    /// `nodes` with each snippet name replaced by its snippet, which is
    /// itself an abbreviation; `stack` holds the snippets being resolved,
    /// so `img`, which is `img[src alt]/`, stops at itself.
    fn resolve(
        &mut self,
        nodes: Vec<Node>,
        stack: &mut Vec<&'static str>,
    ) -> Result<Vec<Node>, Error> {
        let mut out = Vec::with_capacity(nodes.len());
        for mut node in nodes {
            let snippet = (node.name.as_deref())
                .and_then(data::snippet)
                .filter(|snippet| !stack.contains(snippet));
            let parsed =
                snippet.and_then(|snippet| parse::parse(snippet).ok().map(|ast| (snippet, ast)));
            let Some((snippet, ast)) = parsed else {
                node.children = self.resolve(std::mem::take(&mut node.children), stack)?;
                out.push(node);
                continue;
            };
            // The node is replaced, so counts no more.
            self.elements -= 1;
            let scope = self.scopes;
            self.scopes += 1;
            let (tops, _) = self.unroll(&ast, scope, None)?;
            stack.push(snippet);
            let mut tops = self.resolve(tops, stack)?;
            stack.pop();
            for top in &mut tops {
                let size: usize = node.attributes.iter().map(attribute_size).sum();
                self.spend(size)?;
                top.attributes.extend(node.attributes.iter().cloned());
                top.self_closing |= node.self_closing;
                top.repeat = node.repeat.or(top.repeat);
            }
            // The node's text and children go where the snippet's content
            // goes: its deepest last element, or its field (`c{x}` is
            // `<!-- x -->`).
            let children = self.resolve(std::mem::take(&mut node.children), stack)?;
            if let Some(last) = tops.last_mut() {
                let target = deepest(last);
                if let Some(value) = node.value.take() {
                    place(target, value);
                }
                target.children.extend(children);
            }
            out.append(&mut tops);
        }
        Ok(out)
    }

    /// Implicit tags, merged attributes and lorem ipsum, top down;
    /// `parent` is the enclosing node's name, `repeat` the nearest
    /// enclosing repeat.
    fn transform(
        &mut self,
        nodes: &mut [Node],
        parent: Option<&str>,
        repeat: Option<(usize, usize)>,
        lorem: &mut Lorem,
    ) -> Result<(), Error> {
        for node in nodes {
            if node.name.is_none() && !node.attributes.is_empty() {
                node.name = Some(data::implicit_child(parent.unwrap_or("")).to_string());
            }
            merge_attributes(node);
            let words = node.name.as_deref().and_then(lorem::words);
            if let Some(words) = words {
                let inside = node.repeat.or(repeat);
                let common = inside.is_none_or(|(index, _)| index == 0);
                let text = lorem.paragraph(words, common, &mut self.budget)?;
                node.name = None;
                node.attributes.clear();
                node.value = Some(vec![Value::Text(text)]);
                if node.repeat.is_some() && parent.is_some() {
                    node.name = Some(data::implicit_child(parent.unwrap_or("")).to_string());
                }
            }
            let inside = node.repeat.or(repeat);
            // A nameless node's children take their implicit tag from it
            // as Emmet does: as if inside a `div`.
            let parent_name = node.name.as_deref().unwrap_or("");
            self.transform(&mut node.children, Some(parent_name), inside, lorem)?;
        }
        Ok(())
    }
}

fn attribute_size(attribute: &Attribute) -> usize {
    attribute.name.len() + attribute.value.as_deref().map_or(0, values_size)
}

fn values_size(values: &[Value]) -> usize {
    (values.iter())
        .map(|value| match value {
            Value::Text(text) => text.len(),
            Value::Field { placeholder, .. } => placeholder.len(),
        })
        .sum()
}

/// The last, deepest node under `node`, or `node`.
fn deepest(node: &mut Node) -> &mut Node {
    let mut node = node;
    while !node.children.is_empty() {
        node = node.children.last_mut().expect("not empty");
    }
    node
}

/// Puts `content` in `node`: in place of its value's first field if it
/// has one, else after its value.
fn place(node: &mut Node, content: Vec<Value>) {
    let Some(value) = node.value.as_mut() else {
        node.value = Some(content);
        return;
    };
    let at = value.iter().position(|v| matches!(v, Value::Field { .. }));
    let tail = match at {
        Some(at) => value.split_off(at).into_iter().skip(1).collect(),
        None => Vec::new(),
    };
    for piece in content.into_iter().chain(tail) {
        match piece {
            Value::Text(text) => push_value_text(value, &text),
            field => value.push(field),
        }
    }
}

/// Refuses a void or `/`-closed element with content: it has no end tag to
/// put the content before.
fn check_void(nodes: &[Node]) -> Result<(), Error> {
    for node in nodes {
        if let Some(name) = &node.name
            && (node.self_closing || data::is_void(name))
            && (!node.children.is_empty() || node.value.as_deref().is_some_and(|v| !v.is_empty()))
        {
            return Err(Error::Invalid {
                at: 0,
                message: "a void element can't have content",
            });
        }
        check_void(&node.children)?;
    }
    Ok(())
}

/// One attribute a name: later values win, except classes, which join.
fn merge_attributes(node: &mut Node) {
    if node.attributes.len() < 2 {
        return;
    }
    let mut merged: Vec<Attribute> = Vec::with_capacity(node.attributes.len());
    let mut at: HashMap<String, usize> = HashMap::new();
    for attribute in std::mem::take(&mut node.attributes) {
        if attribute.name.is_empty() {
            merged.push(attribute);
            continue;
        }
        let Some(&i) = at.get(&attribute.name) else {
            at.insert(attribute.name.clone(), merged.len());
            merged.push(attribute);
            continue;
        };
        let prev = &mut merged[i];
        if attribute.name == "class" {
            prev.value = match (prev.value.take(), attribute.value) {
                (Some(mut a), Some(b)) => {
                    if !a.is_empty() {
                        push_value_text(&mut a, " ");
                    }
                    for value in b {
                        match value {
                            Value::Text(text) => push_value_text(&mut a, &text),
                            field => a.push(field),
                        }
                    }
                    Some(a)
                }
                (a, b) => a.or(b),
            };
        } else {
            prev.value = attribute.value;
            prev.implied |= attribute.implied;
            prev.boolean |= attribute.boolean;
            if prev.quote != Quote::Expression {
                prev.quote = attribute.quote;
            }
        }
    }
    node.attributes = merged;
}

fn push_value_text(values: &mut Vec<Value>, text: &str) {
    match values.last_mut() {
        Some(Value::Text(last)) => last.push_str(text),
        _ => values.push(Value::Text(text.to_string())),
    }
}

/// Escapes what the snippet grammar would read: `$`, `}` and `\`.
/// In an attribute value, `"` is also written `&quot;`.
fn escape(out: &mut String, text: &str, in_quotes: bool) {
    for ch in text.chars() {
        if matches!(ch, '$' | '}' | '\\') {
            out.push('\\');
        }
        if ch == '"' && in_quotes {
            out.push_str("&quot;");
        } else {
            out.push(ch);
        }
    }
}

/// Writes nodes out as Emmet's HTML formatter lays them out.
struct Writer {
    out: String,
    /// The indent level.
    level: usize,
    /// Rows started, to tell whether a snippet's children broke the row.
    line: usize,
    jsx: bool,
    /// What goes before a void element's `>`.
    self_close: &'static str,
    /// The last stop number given.
    stops: u32,
    /// The number each snippet field has been given.
    numbers: HashMap<(usize, u32), u32>,
    has_final: bool,
    /// Writing a `"`-quoted attribute value.
    in_quotes: bool,
}

impl Writer {
    fn items(&mut self, items: &[Node], parent: Option<&Node>) {
        let siblings = Siblings::new(items);
        for (index, node) in items.iter().enumerate() {
            if self.out.len() > MAX_OUTPUT {
                return;
            }
            let format = should_format(node, index, &siblings, parent);
            self.element(node, index, items, parent, format);
        }
    }

    fn newline(&mut self, level: usize) {
        self.out.push('\n');
        self.line += 1;
        for _ in 0..level {
            self.out.push('\t');
        }
    }

    /// Text, its rows indented at the current level.
    fn text(&mut self, text: &str) {
        let mut rows = text.split("\r\n").flat_map(|row| row.split(['\r', '\n']));
        if let Some(first) = rows.next() {
            escape(&mut self.out, first, self.in_quotes);
        }
        for row in rows {
            self.newline(self.level);
            escape(&mut self.out, row, self.in_quotes);
        }
    }

    fn stop(&mut self) -> u32 {
        self.stops += 1;
        self.stops
    }

    fn caret(&mut self) {
        let n = self.stop();
        self.out.push_str(&format!("${{{n}}}"));
    }

    fn field(&mut self, scope: usize, index: u32, placeholder: &str) {
        let (n, first) = if index == 0 {
            if self.has_final {
                (self.stop(), true)
            } else {
                self.has_final = true;
                (0, true)
            }
        } else if let Some(&n) = self.numbers.get(&(scope, index)) {
            (n, false)
        } else {
            let n = self.stop();
            self.numbers.insert((scope, index), n);
            (n, true)
        };
        self.out.push_str(&format!("${{{n}"));
        if first && !placeholder.is_empty() {
            self.out.push(':');
            // Always encoded: a mirror may show it inside an attribute.
            escape(&mut self.out, placeholder, true);
        }
        self.out.push('}');
    }

    fn values(&mut self, values: &[Value]) {
        for value in values {
            match value {
                Value::Text(text) => self.text(text),
                Value::Field {
                    scope,
                    index,
                    placeholder,
                } => self.field(*scope, *index, placeholder),
            }
        }
    }

    fn element(
        &mut self,
        node: &Node,
        index: usize,
        items: &[Node],
        parent: Option<&Node>,
        format: bool,
    ) {
        let offset = indent_for(parent);
        self.level += offset;
        if format {
            self.newline(self.level);
        }
        if let Some(name) = &node.name {
            self.out.push('<');
            escape(&mut self.out, name, false);
            for attribute in &node.attributes {
                self.attribute(attribute);
            }
            // `p{}` is empty, as `p` is.
            let value = node.value.as_deref().filter(|v| !v.is_empty());
            let void = node.self_closing || data::is_void(name);
            if void && node.children.is_empty() && value.is_none() {
                self.out.push_str(self.self_close);
                self.out.push('>');
            } else {
                self.out.push('>');
                if !self.snippet(node) {
                    if let Some(value) = value {
                        let inner = has_newline(value) || starts_with_block_tag(value);
                        if inner {
                            self.level += 1;
                            self.newline(self.level);
                        }
                        self.values(value);
                        if inner {
                            self.level -= 1;
                            self.newline(self.level);
                        }
                    }
                    self.items(&node.children, Some(node));
                    if value.is_none() && node.children.is_empty() {
                        // Emmet's `output.formatForce`.
                        let inner = name == "body";
                        if inner {
                            self.level += 1;
                            self.newline(self.level);
                        }
                        self.caret();
                        if inner {
                            self.level -= 1;
                            self.newline(self.level);
                        }
                    }
                }
                self.out.push_str("</");
                escape(&mut self.out, name, false);
                self.out.push('>');
            }
        } else if !self.snippet(node)
            && let Some(value) = &node.value
        {
            self.values(value);
            self.items(&node.children, Some(node));
        }
        if format && index + 1 == items.len() && parent.is_some() {
            let back = usize::from(!parent.is_some_and(Node::is_text));
            self.newline(self.level.saturating_sub(back));
        }
        self.level -= offset;
    }

    fn attribute(&mut self, attribute: &Attribute) {
        if attribute.name.is_empty() {
            return;
        }
        let empty = attribute.value.as_deref().is_none_or(|v| v.is_empty());
        if attribute.implied && attribute.quote == Quote::Raw && empty {
            return;
        }
        let name = match attribute.name.as_str() {
            "class" if self.jsx => "className",
            "for" if self.jsx => "htmlFor",
            name => name,
        };
        self.out.push(' ');
        escape(&mut self.out, name, false);
        // Values are always in `"`s, their `"`s written `&quot;`.
        let (open, close) = match attribute.quote {
            Quote::Expression => ('{', "\\}"),
            _ => ('"', "\""),
        };
        self.out.push('=');
        self.out.push(open);
        self.in_quotes = open == '"';
        match attribute.value.as_deref() {
            Some([]) => self.caret(),
            Some(value) => self.values(value),
            None if attribute.boolean || data::is_boolean_attribute(&attribute.name) => {
                escape(&mut self.out, name, false);
            }
            None => self.caret(),
        }
        self.in_quotes = false;
        self.out.push_str(close);
    }

    /// A node whose value has a field and which has children: the children
    /// go where the first field is, as a snippet's `{<!-- ${0} -->}` wraps
    /// them. `false` if it isn't one.
    fn snippet(&mut self, node: &Node) -> bool {
        let Some(value) = &node.value else {
            return false;
        };
        if node.children.is_empty() {
            return false;
        }
        let Some(field) = value.iter().position(|v| matches!(v, Value::Field { .. })) else {
            return false;
        };
        self.values(&value[..field]);
        let line = self.line;
        self.items(&node.children, Some(node));
        let mut rest = &value[field + 1..];
        if self.line != line
            && let Some((Value::Text(text), after)) = rest.split_first()
        {
            self.text(text.trim_start());
            rest = after;
        }
        self.values(rest);
        true
    }
}

/// What [`should_format`] asks of a node's siblings, worked out once a
/// list, so a long row of inline elements isn't scanned once each.
struct Siblings<'a> {
    items: &'a [Node],
    inline: Vec<bool>,
    /// For each node, how long the run of inline nodes it's in is.
    run: Vec<usize>,
    all_inline: bool,
}

impl<'a> Siblings<'a> {
    fn new(items: &'a [Node]) -> Siblings<'a> {
        let inline: Vec<bool> = items.iter().map(Node::is_inline).collect();
        let mut run = vec![0; items.len()];
        let mut start = 0;
        for i in 0..=items.len() {
            if i == items.len() || !inline[i] {
                for r in &mut run[start..i] {
                    *r = i - start;
                }
                start = i + 1;
            }
        }
        let all_inline = inline.iter().all(|&i| i);
        Siblings {
            items,
            inline,
            run,
            all_inline,
        }
    }
}

/// Whether `node`, at `index` among its siblings, starts a row of its own.
fn should_format(
    node: &Node,
    index: usize,
    siblings: &Siblings<'_>,
    parent: Option<&Node>,
) -> bool {
    let items = siblings.items;
    if index == 0 && parent.is_none() {
        return false;
    }
    if parent.is_some_and(Node::is_text) && items.len() == 1 {
        return false;
    }
    if node.is_text() {
        let beside = (index > 0 && items[index - 1].is_text())
            || items.get(index + 1).is_some_and(Node::is_text);
        let value = node.value.as_deref().unwrap_or(&[]);
        if beside || has_newline(value) || (has_field(value) && !node.children.is_empty()) {
            return true;
        }
    }
    if !siblings.inline[index] {
        return true;
    }
    if index == 0 {
        if !siblings.all_inline {
            return true;
        }
    } else if !siblings.inline[index - 1] {
        return true;
    }
    // Three inline elements in a row each get a row (`output.inlineBreak`).
    if siblings.run[index] >= 3 {
        return true;
    }
    if node.children.is_empty() {
        return false;
    }
    let children = Siblings::new(&node.children);
    (0..node.children.len()).any(|i| should_format(&node.children[i], i, &children, parent))
}

/// The indent a node gets inside `parent`: none at the top, in text or in
/// `html` (`output.formatSkip`).
fn indent_for(parent: Option<&Node>) -> usize {
    match parent {
        None => 0,
        Some(parent) if parent.is_text() => 0,
        Some(parent) if parent.name.as_deref() == Some("html") => 0,
        Some(_) => 1,
    }
}

/// Whether text starts with a block element's tag, as `<div>`.
fn starts_with_block_tag(values: &[Value]) -> bool {
    let Some(Value::Text(text)) = values.first() else {
        return false;
    };
    let Some(rest) = text.strip_prefix('<') else {
        return false;
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':')))
        .unwrap_or(rest.len());
    let after = rest[end..].chars().next();
    end > 0
        && after.is_some_and(|c| c == '>' || c.is_whitespace())
        && !data::is_inline(&rest[..end])
}
