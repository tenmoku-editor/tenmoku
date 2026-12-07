//! The variables and parameters a JavaScript, TypeScript, TSX, Python, Go,
//! C, C++ or Java file assigns again after they're bound, for the underline
//! JetBrains draws under them (rust-analyzer's `mutable` does it for Rust).
//!
//! Binding sites and assignment targets come from our own query in
//! `queries/reassigned/`; no grammar ships a locals query. Two walks of the
//! tree then put each binding in its scope and resolve every name to one.
//! A binding is reassigned when it's written more than once (a
//! declaration with a value, a parameter, a `for … of` target and an
//! assignment are a write each), or by `+=`, `++` and the like at all. Its
//! declaration and every use are reported.
//!
//! Limits:
//! - Resolution is scope-based, not type-aware: the nearest enclosing
//!   scope (function, block, class body, comprehension or module) that
//!   binds the name, as the language's rules place bindings. A `let` is
//!   visible throughout its block and a `var` throughout its function,
//!   before its declaration too; a Python name assigned anywhere in a
//!   function is that function's. Which writes run, and how often, isn't
//!   asked: `let x; if (a) x = 1; else x = 2;` is reassigned, a lone
//!   `for x in xs:` is not.
//! - A `const`, a declaration without a value followed by one assignment,
//!   and a single initialising Python assignment are not reassignments.
//!   Functions, classes and imports shadow but are never marked, nor are
//!   Python class attributes.
//! - A closure that assigns an outer binding, and a Python assignment under
//!   `global` or `nonlocal`, reassign the outer binding.
//! - Go, C, C++ and Java mark locals and parameters only: a file's, a
//!   package's or a class's variables are never bound, so their uses
//!   resolve to nothing. A local is visible throughout its block, as a
//!   script's `let` is; a function's body shares its parameters' scope.
//!   A Go `:=` that redeclares a name already bound in its scope, beside a
//!   new one, isn't a write of it; `=`, `++` and `+=` are. A C or C++
//!   `const` local, a C++ reference (assigning through it writes what it
//!   refers to) and a Java `final` local or parameter are never marked.
//! - Dynamic scope marks nothing: a file with `eval` or `with` (JavaScript),
//!   or with a star import, `exec`, `eval` or `globals` (Python), gets no
//!   marks at all, as any name in it might be bound or assigned unseen.
//!   Neither do match-statement captures or other modules' assignments
//!   (`module.x = …`) count.

use std::{
    collections::{HashMap, HashSet},
    ops::{ControlFlow, Range},
    sync::OnceLock,
};

use fe_buffer::{Text, Version};
use tree_sitter::{Node, Query, QueryCursor, QueryCursorOptions, StreamingIterator as _, Tree};

use crate::{Language, Syntax, syntax::chunks};

/// A use of a reassigned binding: the bytes of its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reassigned {
    pub range: Range<usize>,
    /// Whether the binding is a parameter, rather than a variable.
    pub parameter: bool,
}

/// Why [`reassigned`] found nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoReassigned {
    /// The language has no reassigned query, or parsing gave up on it.
    Unsupported,
    /// The text is past the language's parse limit.
    TooLarge,
    /// The tree is missing or hasn't been reparsed since the last edit.
    NotParsed,
    /// `cancelled` returned true.
    Cancelled,
}

/// What a capture says of its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Let,
    Const,
    Var,
    Param,
    Catch,
    Declare,
    Named,
    Import,
    Assign,
    Update,
    Write,
    Walrus,
    Comprehension,
    Global,
    Nonlocal,
    Dynamic,
    Short,
    Final,
}

impl Role {
    fn named(name: &str) -> Option<Role> {
        Some(match name {
            "let" => Role::Let,
            "const" => Role::Const,
            "var" => Role::Var,
            "param" => Role::Param,
            "catch" => Role::Catch,
            "declare" => Role::Declare,
            "named" => Role::Named,
            "import" => Role::Import,
            "assign" => Role::Assign,
            "update" => Role::Update,
            "write" => Role::Write,
            "walrus" => Role::Walrus,
            "comprehension" => Role::Comprehension,
            "global" => Role::Global,
            "nonlocal" => Role::Nonlocal,
            "dynamic" => Role::Dynamic,
            "short" => Role::Short,
            "final" => Role::Final,
            _ => return None,
        })
    }
}

/// Whose scoping rules a query's language follows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rules {
    Script,
    Python,
    Go,
    /// C and C++.
    C,
    Java,
}

impl Rules {
    /// Whether only locals and parameters are bound, in block scopes.
    fn locals(self) -> bool {
        matches!(self, Rules::Go | Rules::C | Rules::Java)
    }
}

/// One language's reassigned query, in parts concatenated in order.
struct ReassignedQuery {
    language: &'static str,
    rules: Rules,
    parts: &'static [&'static str],
    compiled: OnceLock<Compiled>,
}

struct Compiled {
    query: Query,
    /// Each capture's role, by capture index.
    roles: Vec<Role>,
}

const JAVASCRIPT: &str = include_str!("../queries/reassigned/javascript.scm");
const JAVASCRIPT_USING: &str = include_str!("../queries/reassigned/javascript-using.scm");
const TYPESCRIPT: &str = include_str!("../queries/reassigned/typescript.scm");
const PYTHON: &str = include_str!("../queries/reassigned/python.scm");
const GO: &str = include_str!("../queries/reassigned/go.scm");
const C: &str = include_str!("../queries/reassigned/c.scm");
const CPP: &str = include_str!("../queries/reassigned/cpp.scm");
const JAVA: &str = include_str!("../queries/reassigned/java.scm");

static QUERIES: [ReassignedQuery; 8] = [
    ReassignedQuery::new("javascript", Rules::Script, &[JAVASCRIPT, JAVASCRIPT_USING]),
    ReassignedQuery::new("typescript", Rules::Script, &[JAVASCRIPT, TYPESCRIPT]),
    ReassignedQuery::new("tsx", Rules::Script, &[JAVASCRIPT, TYPESCRIPT]),
    ReassignedQuery::new("python", Rules::Python, &[PYTHON]),
    ReassignedQuery::new("go", Rules::Go, &[GO]),
    ReassignedQuery::new("c", Rules::C, &[C]),
    ReassignedQuery::new("cpp", Rules::C, &[C, CPP]),
    ReassignedQuery::new("java", Rules::Java, &[JAVA]),
];

impl ReassignedQuery {
    const fn new(language: &'static str, rules: Rules, parts: &'static [&'static str]) -> Self {
        Self {
            language,
            rules,
            parts,
            compiled: OnceLock::new(),
        }
    }

    /// The query compiled for `language`'s grammar, on first use. One that
    /// doesn't compile, or has a capture of no role, is a bug: it panics
    /// naming the language.
    fn compiled(&self, language: &Language) -> &Compiled {
        self.compiled.get_or_init(|| {
            let query = Query::new(&language.grammar, &self.parts.concat())
                .unwrap_or_else(|error| panic!("{} reassigned query: {error}", self.language));
            let roles = (query.capture_names().iter())
                .map(|name| {
                    Role::named(name).unwrap_or_else(|| {
                        panic!("{} reassigned query: no role @{name}", self.language)
                    })
                })
                .collect();
            Compiled { query, roles }
        })
    }
}

fn query_for(language_name: &str) -> Option<&'static ReassignedQuery> {
    QUERIES.iter().find(|query| query.language == language_name)
}

/// Whether the language with this name has a reassigned query.
pub fn reassigned_supported(language_name: &str) -> bool {
    query_for(language_name).is_some()
}

/// The work of [`reassigned`], to run on another thread: it holds a clone
/// of the tree and the text, so the [`Syntax`] can go on being edited.
pub struct ReassignedJob {
    language: &'static Language,
    query: &'static ReassignedQuery,
    tree: Tree,
    text: Text,
    version: Version,
}

/// [`reassigned`]'s work, for `syntax`'s current text.
pub fn reassigned_job(syntax: &Syntax) -> Result<ReassignedJob, NoReassigned> {
    let language = syntax.language();
    let query = query_for(language.name()).ok_or(NoReassigned::Unsupported)?;
    if syntax.failed() {
        return Err(NoReassigned::Unsupported);
    }
    if syntax.text().len() > language.parse_limit() {
        return Err(NoReassigned::TooLarge);
    }
    let tree = match syntax.tree() {
        Some(tree) if !syntax.needs_parse() => tree.clone(),
        _ => return Err(NoReassigned::NotParsed),
    };
    Ok(ReassignedJob {
        language,
        query,
        tree,
        text: syntax.text().clone(),
        version: syntax.version(),
    })
}

/// Every use of each reassigned variable and parameter in `syntax`'s
/// current text, its declaration included, by start, found on this thread.
pub fn reassigned(syntax: &Syntax) -> Result<Vec<Reassigned>, NoReassigned> {
    reassigned_job(syntax)?.run(&|| false)
}

/// How many nodes a walk visits between polls.
const POLL_NODES: usize = 1024;

impl ReassignedJob {
    /// The buffer version the job's text is.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Finds the uses, polling `cancelled` as it goes; once that returns
    /// true it stops with [`NoReassigned::Cancelled`].
    pub fn run(self, cancelled: &dyn Fn() -> bool) -> Result<Vec<Reassigned>, NoReassigned> {
        let compiled = self.query.compiled(self.language);
        let rules = self.query.rules;
        let Some(roles) = captures(compiled, &self.tree, &self.text, cancelled) else {
            return Err(NoReassigned::Cancelled);
        };
        if roles.values().flatten().any(|role| *role == Role::Dynamic) {
            return Ok(Vec::new());
        }
        let root = self.tree.root_node();
        let mut scopes = Scopes::new(rules, &self.text);
        if !scopes.bind(root, &roles, cancelled) {
            return Err(NoReassigned::Cancelled);
        }

        let Some(uses) = scopes.resolve(root, cancelled) else {
            return Err(NoReassigned::Cancelled);
        };
        let bindings = &scopes.bindings;
        let mut found: Vec<Reassigned> = (uses.into_iter())
            .filter(|(binding, _)| bindings[*binding].reassigned())
            .map(|(binding, range)| Reassigned {
                range,
                parameter: bindings[binding].parameter,
            })
            .collect();
        found.sort_by_key(|it| (it.range.start, it.range.end));
        found.dedup_by(|a, b| a.range == b.range);
        Ok(found)
    }
}

/// The roles of every captured node, by node id; `None` once `cancelled`
/// says to stop.
fn captures(
    compiled: &Compiled,
    tree: &Tree,
    text: &Text,
    cancelled: &dyn Fn() -> bool,
) -> Option<HashMap<usize, Vec<Role>>> {
    let mut stopped = false;
    let mut progress = |_: &_| {
        if cancelled() {
            stopped = true;
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = QueryCursorOptions::new().progress_callback(&mut progress);
    let mut cursor = QueryCursor::new();
    let source = |node: Node| chunks(text, node.byte_range());
    let mut roles: HashMap<usize, Vec<Role>> = HashMap::new();
    let mut matches =
        cursor.matches_with_options(&compiled.query, tree.root_node(), source, options);
    while let Some(found) = matches.next() {
        for capture in found.captures() {
            let role = compiled.roles[capture.index as usize];
            let node = roles.entry(capture.node.id()).or_default();
            if !node.contains(&role) {
                node.push(role);
            }
        }
    }
    drop(matches);
    (!stopped && !cancelled()).then_some(roles)
}

/// What kind of scope a node opens, if any.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    /// A script's program, a Python module, a Go, C, C++ or Java file.
    Top,
    /// A function's own scope: its parameters, a script's `var`s, and a Go,
    /// C, C++ or Java body's locals.
    Function,
    /// A script's block, for `let`, `const`, classes and functions, or a
    /// Go, C, C++ or Java block, for locals.
    Block,
    /// A Python class body.
    Class,
    /// A Python comprehension.
    Comprehension,
}

/// The scope a node of `kind` opens, under one of `parent_kind`. A Go, C,
/// C++ or Java function's body opens none: it's in the function's scope,
/// with the parameters.
fn scope_kind(rules: Rules, kind: &str, parent_kind: &str) -> Option<ScopeKind> {
    if rules.locals()
        && matches!(kind, "block" | "compound_statement" | "constructor_body")
        && scope_kind(rules, parent_kind, "") == Some(ScopeKind::Function)
    {
        return None;
    }
    Some(match (rules, kind) {
        (Rules::Script, "program")
        | (Rules::Python, "module")
        | (Rules::Go, "source_file")
        | (Rules::C, "translation_unit")
        | (Rules::Java, "program") => ScopeKind::Top,
        (
            Rules::Script,
            "function_declaration"
            | "function_expression"
            | "function"
            | "arrow_function"
            | "method_definition"
            | "generator_function"
            | "generator_function_declaration"
            | "internal_module"
            | "module"
            // TypeScript's signatures and function types: their parameters
            // are theirs.
            | "function_signature"
            | "method_signature"
            | "abstract_method_signature"
            | "function_type"
            | "constructor_type"
            | "call_signature"
            | "construct_signature",
        )
        | (Rules::Python, "function_definition" | "lambda")
        | (Rules::Go, "function_declaration" | "method_declaration" | "func_literal")
        | (Rules::C, "function_definition" | "lambda_expression")
        | (
            Rules::Java,
            "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "lambda_expression",
        ) => ScopeKind::Function,
        (
            Rules::Script,
            "statement_block"
            | "for_statement"
            | "for_in_statement"
            | "switch_body"
            | "catch_clause"
            | "class_static_block",
        )
        | (
            Rules::Go,
            "block"
            | "if_statement"
            | "for_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement"
            | "expression_case"
            | "type_case"
            | "default_case"
            | "communication_case",
        )
        | (
            Rules::C,
            "compound_statement"
            | "for_statement"
            | "for_range_loop"
            | "if_statement"
            | "while_statement"
            | "switch_statement"
            | "catch_clause",
        )
        | (
            Rules::Java,
            "block"
            | "constructor_body"
            | "for_statement"
            | "enhanced_for_statement"
            | "catch_clause"
            | "try_with_resources_statement"
            | "switch_block"
            | "switch_rule",
        ) => ScopeKind::Block,
        (Rules::Python, "class_definition") => ScopeKind::Class,
        (
            Rules::Python,
            "list_comprehension" | "set_comprehension" | "dictionary_comprehension"
            | "generator_expression",
        ) => ScopeKind::Comprehension,
        _ => return None,
    })
}

/// A name bound in one scope, however many sites bind it.
struct Binding {
    /// How many times it's written: each declaration with a value,
    /// parameter, loop target and assignment.
    writes: u32,
    /// Whether `+=`, `++` or the like writes it.
    compound: bool,
    /// Whether it's a variable or parameter to mark: no site of it is a
    /// `const`, a function, class or import, or in a Python class body.
    markable: bool,
    parameter: bool,
}

impl Binding {
    fn reassigned(&self) -> bool {
        self.markable && (self.writes > 1 || self.compound)
    }
}

/// What a name resolves to, while the scope that pushed it is open.
#[derive(Clone, Copy)]
enum Entry {
    Binding(usize),
    /// `global`: the module's binding of the name.
    Global,
    /// `nonlocal`: the nearest enclosing function's.
    Nonlocal,
}

/// Every scope's bindings, then every name's.
struct Scopes<'a> {
    rules: Rules,
    text: &'a Text,
    bindings: Vec<Binding>,
    /// Each scope's names, by the scope node's id.
    names: HashMap<usize, Vec<(String, Entry)>>,
    /// The binding of each name in each scope.
    by_name: HashMap<(usize, String), usize>,
    /// The names `global` or `nonlocal` declares in each scope.
    redirected: HashSet<(usize, String)>,
    /// The binding each binding site's name is of, by node id.
    sites: HashMap<usize, usize>,
    /// Each assignment target that isn't a binding site, by node id, and
    /// whether it's a compound one.
    targets: HashMap<usize, bool>,
    /// The ids of Python's class scopes.
    classes: HashSet<usize>,
}

/// An open scope, while walking.
#[derive(Clone, Copy)]
struct Open {
    id: usize,
    kind: ScopeKind,
}

impl<'a> Scopes<'a> {
    fn new(rules: Rules, text: &'a Text) -> Self {
        Self {
            rules,
            text,
            bindings: Vec::new(),
            names: HashMap::new(),
            by_name: HashMap::new(),
            redirected: HashSet::new(),
            sites: HashMap::new(),
            targets: HashMap::new(),
            classes: HashSet::new(),
        }
    }

    fn name(&self, node: Node) -> String {
        self.text.slice_to_string(node.byte_range())
    }

    /// The first walk: puts each binding site of `roles` in its scope.
    /// False once `cancelled` says to stop.
    fn bind(
        &mut self,
        root: Node,
        roles: &HashMap<usize, Vec<Role>>,
        cancelled: &dyn Fn() -> bool,
    ) -> bool {
        let mut open: Vec<Open> = Vec::new();
        // A node to visit, with its parent, or the end of the open scope
        // above it.
        let mut stack: Vec<Option<(Node, Option<Node>)>> = vec![Some((root, None))];
        let mut cursor = root.walk();
        let mut visited = 0;
        while let Some(frame) = stack.pop() {
            let Some((node, parent)) = frame else {
                open.pop();
                continue;
            };
            visited += 1;
            if visited % POLL_NODES == 0 && cancelled() {
                return false;
            }
            if let Some(found) = roles.get(&node.id()) {
                let fixed = found.contains(&Role::Final);
                for role in found {
                    self.site(node, parent, *role, fixed, &open);
                }
            }
            let parent_kind = parent.map_or("", |parent| parent.kind());
            if let Some(kind) = scope_kind(self.rules, node.kind(), parent_kind) {
                open.push(Open {
                    id: node.id(),
                    kind,
                });
                if kind == ScopeKind::Class {
                    self.classes.insert(node.id());
                }
                stack.push(None);
            }
            let children: Vec<Node> = node.named_children(&mut cursor).collect();
            stack.extend(
                children
                    .into_iter()
                    .rev()
                    .map(|child| Some((child, Some(node)))),
            );
        }
        true
    }

    /// Records `root`, captured as `role` under `parent`, within the scopes
    /// `open`; `fixed` when it's also captured `@final`.
    fn site(&mut self, root: Node, parent: Option<Node>, role: Role, fixed: bool, open: &[Open]) {
        use ScopeKind::*;
        let python = self.rules == Rules::Python;
        let locals = self.rules.locals();
        // The scope a binding of this role goes in: the nearest open one of
        // these kinds. A script's assignment is a use, resolved later.
        let kinds: &[ScopeKind] = match role {
            Role::Assign | Role::Update if !python => {
                self.target_names(root, role == Role::Update);
                return;
            }
            // Never at the top: a file's or package's variables aren't
            // bound. A parameter goes only in the function it's of.
            Role::Let | Role::Const | Role::Catch | Role::Short if locals => &[Block, Function],
            Role::Param if locals => &[Function],
            Role::Let | Role::Const | Role::Catch | Role::Declare | Role::Import if !python => {
                &[Top, Block]
            }
            Role::Var | Role::Param => &[Top, Function],
            Role::Comprehension => &[Comprehension],
            Role::Write
            | Role::Update
            | Role::Walrus
            | Role::Declare
            | Role::Import
            | Role::Global
            | Role::Nonlocal => &[Top, Function, Class],
            // In its own scope, which is open.
            Role::Named => &[Function],
            Role::Let
            | Role::Const
            | Role::Catch
            | Role::Assign
            | Role::Dynamic
            | Role::Short
            | Role::Final => return,
        };
        // A def's or class's name binds outside its own scope, a function
        // expression's inside.
        let own = parent.map(|parent| parent.id());
        let scope = match role {
            Role::Named => open.last().filter(|scope| Some(scope.id) == own),
            // A prototype's or a function type's parameters bind nothing.
            Role::Param if locals => open.last().filter(|scope| {
                scope.kind == Function
                    && parameter_owner(root).is_some_and(|owner| owner.id() == scope.id)
            }),
            Role::Declare => (open.iter().rev())
                .filter(|scope| Some(scope.id) != own)
                .find(|scope| kinds.contains(&scope.kind)),
            _ => (open.iter().rev()).find(|scope| kinds.contains(&scope.kind)),
        };
        let Some(scope) = scope.copied() else {
            return;
        };
        if matches!(role, Role::Global | Role::Nonlocal) {
            let entry = match role {
                Role::Global => Entry::Global,
                _ => Entry::Nonlocal,
            };
            let name = self.name(root);
            if role == Role::Global {
                // A module binding to resolve to, even if only functions
                // assign it.
                let top = open[0].id;
                self.binding(top, &name, ScopeKind::Top);
            }
            self.redirected.insert((scope.id, name.clone()));
            self.names.entry(scope.id).or_default().push((name, entry));
            return;
        }
        let writes = match role {
            Role::Let | Role::Var | Role::Const => declared_with_value(root, parent),
            Role::Write => !annotation_only(parent),
            Role::Update => false,
            _ => true,
        };
        let mut names = Vec::new();
        targets(root, &mut names);
        for node in names {
            let name = self.name(node);
            if self.redirected.contains(&(scope.id, name.clone())) {
                // `global x` or `nonlocal x` then `x = …`: resolved as a use.
                self.targets.insert(node.id(), role == Role::Update);
                continue;
            }
            let binding = self.binding(scope.id, &name, scope.kind);
            let it = &mut self.bindings[binding];
            if role == Role::Short {
                // A Go `:=` redeclaring a name its scope binds already.
                it.writes = it.writes.max(1);
            } else {
                it.writes += u32::from(writes);
            }
            it.compound |= role == Role::Update;
            it.markable &= !fixed
                && !matches!(
                    role,
                    Role::Const | Role::Declare | Role::Named | Role::Import
                );
            it.parameter |= role == Role::Param;
            self.sites.insert(node.id(), binding);
        }
    }

    /// Records the names in an assignment target, to resolve as uses.
    fn target_names(&mut self, root: Node, compound: bool) {
        let mut names = Vec::new();
        targets(root, &mut names);
        for node in names {
            self.targets.insert(node.id(), compound);
        }
    }

    /// The binding of `name` in scope `id`, made if it's new.
    fn binding(&mut self, id: usize, name: &str, kind: ScopeKind) -> usize {
        if let Some(found) = self.by_name.get(&(id, name.to_owned())) {
            return *found;
        }
        let index = self.bindings.len();
        self.bindings.push(Binding {
            writes: 0,
            compound: false,
            markable: kind != ScopeKind::Class,
            parameter: false,
        });
        self.by_name.insert((id, name.to_owned()), index);
        (self.names.entry(id).or_default()).push((name.to_owned(), Entry::Binding(index)));
        index
    }

    /// The second walk: resolves every name to its binding, counting the
    /// writes of assignments to them, and returns each use found, by
    /// binding. `None` once `cancelled` says to stop.
    fn resolve(
        &mut self,
        root: Node,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Vec<(usize, Range<usize>)>> {
        enum Frame<'t> {
            /// A node, with its parent's kind and the field it's in.
            Visit(Node<'t>, &'t str, Option<&'t str>),
            /// A part of a Python function or class visited before its
            /// scope opens.
            Before(Node<'t>),
            Enter(usize),
            Leave(usize),
        }
        let mut stack = vec![Frame::Visit(root, "", None)];
        // What each name resolves to in the scopes open, innermost last.
        let mut visible: HashMap<String, Vec<(usize, Entry)>> = HashMap::new();
        let mut open: Vec<usize> = Vec::new();
        // Python's parameter defaults and annotations, visited outside
        // their function's scope.
        let mut outside: HashSet<usize> = HashSet::new();
        let mut uses = Vec::new();
        let mut cursor = root.walk();
        let mut visited = 0;
        while let Some(frame) = stack.pop() {
            let (node, parent, field) = match frame {
                Frame::Visit(node, _, _) if outside.remove(&node.id()) => continue,
                Frame::Visit(node, parent, field) => (node, parent, field),
                Frame::Before(node) => (node, "", None),
                Frame::Enter(id) => {
                    open.push(id);
                    for (name, entry) in self.names.get(&id).into_iter().flatten() {
                        (visible.entry(name.clone()).or_default()).push((id, *entry));
                    }
                    continue;
                }
                Frame::Leave(id) => {
                    open.pop();
                    for (name, _) in self.names.get(&id).into_iter().flatten() {
                        if let Some(entries) = visible.get_mut(name) {
                            entries.pop();
                        }
                    }
                    continue;
                }
            };
            visited += 1;
            if visited % POLL_NODES == 0 && cancelled() {
                return None;
            }
            if self.skipped(node, parent, field) {
                continue;
            }
            if matches!(
                node.kind(),
                "identifier"
                    | "shorthand_property_identifier"
                    | "shorthand_property_identifier_pattern"
            ) {
                let binding = match self.sites.get(&node.id()) {
                    Some(binding) => Some(*binding),
                    None => self.lookup(&visible, &open, root.id(), &self.name(node)),
                };
                if let Some(binding) = binding {
                    if let Some(compound) = self.targets.get(&node.id()) {
                        let it = &mut self.bindings[binding];
                        it.writes += 1;
                        it.compound |= *compound;
                    }
                    uses.push((binding, node.byte_range()));
                }
                continue;
            }
            let mut children: Vec<Frame> = Vec::new();
            cursor.reset(node);
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    if child.is_named() {
                        children.push(Frame::Visit(child, node.kind(), cursor.field_name()));
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            if scope_kind(self.rules, node.kind(), parent).is_some() {
                let id = node.id();
                let before = self.outside_parts(node);
                outside.extend(before.iter().map(Node::id));
                stack.push(Frame::Leave(id));
                stack.extend(children.into_iter().rev());
                stack.push(Frame::Enter(id));
                // Pushed last, so visited first, while the scope is shut.
                stack.extend(before.into_iter().rev().map(Frame::Before));
            } else {
                stack.extend(children.into_iter().rev());
            }
        }
        Some(uses)
    }

    /// The parts of a Python function or class evaluated in the scope
    /// around it: parameter defaults and annotations, the return type, the
    /// superclasses.
    fn outside_parts<'t>(&self, node: Node<'t>) -> Vec<Node<'t>> {
        if self.rules != Rules::Python {
            return Vec::new();
        }
        let mut parts = Vec::new();
        let mut cursor = node.walk();
        match node.kind() {
            "function_definition" | "lambda" => {
                parts.extend(node.child_by_field_name("return_type"));
                if let Some(parameters) = node.child_by_field_name("parameters") {
                    for parameter in parameters.named_children(&mut cursor) {
                        parts.extend(parameter.child_by_field_name("value"));
                        parts.extend(parameter.child_by_field_name("type"));
                    }
                }
            }
            "class_definition" => parts.extend(node.child_by_field_name("superclasses")),
            _ => {}
        }
        parts
    }

    /// Whether `node` and what's in it are no use of a binding: an import
    /// (its names are binding sites, never marked), a re-export, a keyword
    /// argument's or attribute's name, an HTML tag, a Go struct literal's
    /// field, a C++ qualified name, a C macro's, a Java member's, label's or
    /// annotation's name.
    fn skipped(&self, node: Node, parent: &str, field: Option<&str>) -> bool {
        match (self.rules, node.kind()) {
            (Rules::Go, "literal_element") => {
                (parent, field) == ("keyed_element", Some("key"))
                    && node
                        .named_child(0)
                        .is_some_and(|key| key.kind() == "identifier")
            }
            (Rules::C, "qualified_identifier") => true,
            (Rules::C, "identifier") => parent.starts_with("preproc_"),
            (Rules::Java, "import_declaration" | "package_declaration" | "scoped_identifier") => {
                true
            }
            (Rules::Java, "identifier") => match (parent, field) {
                ("method_invocation" | "annotation" | "marker_annotation", Some("name"))
                | ("field_access", Some("field"))
                | ("element_value_pair", Some("key"))
                | ("labeled_statement" | "break_statement" | "continue_statement", _) => true,
                (
                    "method_declaration"
                    | "constructor_declaration"
                    | "compact_constructor_declaration"
                    | "class_declaration"
                    | "interface_declaration"
                    | "enum_declaration"
                    | "record_declaration"
                    | "annotation_type_declaration"
                    | "annotation_type_element_declaration"
                    | "enum_constant",
                    Some("name"),
                ) => true,
                // `Type::method`, `value::method`: only the first is a name.
                ("method_reference", _) => node.prev_named_sibling().is_some(),
                _ => false,
            },
            (_, "import_statement")
            | (Rules::Python, "import_from_statement" | "future_import_statement") => true,
            (Rules::Script, "export_statement") => node.child_by_field_name("source").is_some(),
            (Rules::Script, "identifier") => match (parent, field) {
                ("export_specifier", Some("alias")) => true,
                (
                    "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element",
                    Some("name"),
                ) => (self.text.char_at(node.start_byte()))
                    .is_some_and(|first| first.is_ascii_lowercase()),
                _ => false,
            },
            (Rules::Python, "identifier") => matches!(
                (parent, field),
                ("keyword_argument", Some("name")) | ("attribute", Some("attribute"))
            ),
            _ => false,
        }
    }

    /// The binding `name` resolves to with `visible` names in the scopes
    /// `open`, under Python's rules for class bodies, `global` and
    /// `nonlocal` too.
    fn lookup(
        &self,
        visible: &HashMap<String, Vec<(usize, Entry)>>,
        open: &[usize],
        top: usize,
        name: &str,
    ) -> Option<usize> {
        let entries = visible.get(name)?;
        let innermost = open.last().copied();
        let mut nonlocal = false;
        for (scope, entry) in entries.iter().rev() {
            match entry {
                Entry::Binding(binding) => {
                    // A class body's names aren't seen from the functions
                    // in it, nor does `nonlocal` reach them or the module's.
                    let class = self.classes.contains(scope);
                    if (class && (nonlocal || innermost != Some(*scope)))
                        || (nonlocal && *scope == top)
                    {
                        continue;
                    }
                    return Some(*binding);
                }
                Entry::Global => {
                    return match entries.first() {
                        Some((scope, Entry::Binding(binding))) if *scope == top => Some(*binding),
                        _ => None,
                    };
                }
                Entry::Nonlocal => nonlocal = true,
            }
        }
        None
    }
}

/// Whether a declarator's name `node`, under `parent`, is given a value: in
/// its declarator or spec, as a C declarator with an initialiser, or as a
/// `for … of` target. A Go function's named result is given none.
fn declared_with_value(node: Node, parent: Option<Node>) -> bool {
    let Some(parent) = parent else {
        return true;
    };
    match parent.kind() {
        "variable_declarator" | "var_spec" => parent.child_by_field_name("value").is_some(),
        // A C++ condition's declaration has its value beside the declarator.
        "declaration" => {
            node.kind() == "init_declarator" || parent.child_by_field_name("value").is_some()
        }
        "parameter_declaration" => false,
        _ => true,
    }
}

/// The function a parameter is of: its nearest ancestor that's no
/// parameter, parameter list or declarator. A C prototype's is a
/// declaration.
fn parameter_owner(parameter: Node) -> Option<Node> {
    let mut at = parameter.parent();
    while let Some(node) = at {
        let kind = node.kind();
        if !(kind.contains("parameter") || kind.ends_with("declarator")) {
            return Some(node);
        }
        at = node.parent();
    }
    None
}

/// Whether a Python assignment target, under `parent`, is only annotated:
/// `x: int`, with no value.
fn annotation_only(parent: Option<Node>) -> bool {
    parent.is_some_and(|parent| {
        parent.kind() == "assignment" && parent.child_by_field_name("right").is_none()
    })
}

/// Adds the names a binding or assignment target binds to `out`: itself if
/// it's a name, the names in it if it's a pattern or parameter, and none
/// for a property, subscript or `this`. Defaults, computed keys and types
/// are left out.
fn targets<'t>(root: Node<'t>, out: &mut Vec<Node<'t>>) {
    let mut stack = vec![root];
    let mut cursor = root.walk();
    while let Some(node) = stack.pop() {
        match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => out.push(node),
            "assignment_pattern" | "object_assignment_pattern" => {
                stack.extend(node.child_by_field_name("left"));
            }
            "pair_pattern" => stack.extend(node.child_by_field_name("value")),
            // C and C++ declarators: the name in them, not an array's size
            // or an initialiser.
            "init_declarator" | "pointer_declarator" | "array_declarator" => {
                stack.extend(node.child_by_field_name("declarator"));
            }
            // A function pointer's name, `(*f)`; not a function's.
            "function_declarator" => stack.extend(
                (node.child_by_field_name("declarator"))
                    .filter(|it| it.kind() == "parenthesized_declarator"),
            ),
            "default_parameter" | "typed_default_parameter" => {
                stack.extend(node.child_by_field_name("name"));
            }
            "required_parameter" | "optional_parameter" => {
                stack.extend(node.child_by_field_name("pattern"));
                stack.extend(node.child_by_field_name("name"));
            }
            "object_pattern"
            | "array_pattern"
            | "rest_pattern"
            | "tuple_pattern"
            | "list_pattern"
            | "pattern_list"
            | "list_splat_pattern"
            | "dictionary_splat_pattern"
            | "typed_parameter"
            | "as_pattern_target"
            | "parenthesized_expression"
            | "non_null_expression"
            | "parenthesized_declarator"
            | "attributed_declarator"
            | "reference_declarator"
            | "variadic_declarator"
            | "structured_binding_declarator" => {
                stack.extend(node.named_children(&mut cursor));
            }
            _ => {}
        }
    }
}
