//! Every operator token highlights as `operator`, in the languages whose
//! crate queries capture only some (Rust, Python, JavaScript, TypeScript,
//! TSX, Go, C, C++, Java). Tokens that are operators only in some places keep
//! their other highlights elsewhere: generics' `<>` and closures' `|` bracket,
//! a macro call's `!` stays the macro's.

use std::ops::Range;

use fe_buffer::Buffer;
use fe_syntax::{Syntax, language_by_name};

#[allow(dead_code)] // every caller is feature-gated
struct Spans<'a> {
    text: &'a str,
    spans: Vec<(Range<usize>, &'static str)>,
}

#[allow(dead_code)] // every caller is feature-gated
fn spans<'a>(language: &str, text: &'a str) -> Spans<'a> {
    let mut syntax = Syntax::new(
        language_by_name(language).unwrap(),
        Buffer::new(text).current(),
    );
    syntax.finish(syntax.parse_job().run());
    let spans = syntax
        .highlights(0..text.len())
        .into_iter()
        .map(|span| (span.range, span.highlight.name()))
        .collect();
    Spans { text, spans }
}

/// The characters operators are made of, and word characters: a token's
/// neighbours must be neither of its own kind, so `<` isn't found in `<<=`.
#[allow(dead_code)] // every caller is feature-gated
fn same_kind(a: char, b: char) -> bool {
    let operator = |c: char| "!%&*+-./:<=>?@^|~".contains(c);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    (operator(a) && operator(b)) || (word(a) && word(b))
}

#[allow(dead_code)] // every caller is feature-gated
impl Spans<'_> {
    /// Where `token` stands alone in the text.
    fn occurrences(&self, token: &str) -> Vec<Range<usize>> {
        let first = token.chars().next().unwrap();
        let last = token.chars().next_back().unwrap();
        self.text
            .match_indices(token)
            .map(|(start, _)| start..start + token.len())
            .filter(|range| {
                let before = self.text[..range.start].chars().next_back();
                let after = self.text[range.end..].chars().next();
                !before.is_some_and(|c| same_kind(c, first))
                    && !after.is_some_and(|c| same_kind(c, last))
            })
            .collect()
    }

    /// The highlight of the span covering `range`, if one does. Neighbouring
    /// tokens with one highlight share a span: `>(` is one bracket span.
    fn covering(&self, range: Range<usize>) -> Option<&'static str> {
        self.spans
            .iter()
            .find(|(span, _)| span.start <= range.start && range.end <= span.end)
            .map(|(_, highlight)| *highlight)
    }

    /// The highlight of the `nth` (from 0) `token` standing alone.
    fn at(&self, token: &str, nth: usize) -> Option<&'static str> {
        self.covering(self.occurrences(token).get(nth)?.clone())
    }

    /// The highlight of the first `needle` in the first `context`.
    fn within(&self, context: &str, needle: &str) -> Option<&'static str> {
        self.covering(self.find(context, needle))
    }

    /// Whether an operator span overlaps the first `needle` in the first
    /// `context`.
    fn operator_over(&self, context: &str, needle: &str) -> bool {
        let range = self.find(context, needle);
        self.spans.iter().any(|(span, highlight)| {
            *highlight == "operator" && span.start < range.end && range.start < span.end
        })
    }

    fn find(&self, context: &str, needle: &str) -> Range<usize> {
        let start = self.text.find(context).expect(context) + context.find(needle).expect(needle);
        start..start + needle.len()
    }

    /// Whether `token` stands alone somewhere, and everywhere it does is
    /// highlighted `highlight`.
    fn all_are(&self, token: &str, highlight: &str) -> bool {
        let all = self.occurrences(token);
        !all.is_empty()
            && all
                .into_iter()
                .all(|range| self.covering(range) == Some(highlight))
    }

    /// Whether `token` stands alone somewhere highlighted operator.
    fn has_operator(&self, token: &str) -> bool {
        self.occurrences(token)
            .into_iter()
            .any(|range| self.covering(range) == Some("operator"))
    }

    fn missing_operators<'t>(&self, tokens: &[&'t str]) -> Vec<&'t str> {
        tokens
            .iter()
            .copied()
            .filter(|token| !self.has_operator(token))
            .collect()
    }

    fn dump(&self) -> Vec<(&str, &'static str)> {
        self.spans
            .iter()
            .map(|(span, highlight)| (&self.text[span.clone()], *highlight))
            .collect()
    }
}

#[cfg(feature = "rust")]
mod rust {
    use super::spans;

    const OPERATORS: &str = "\
fn f(a: i32, b: i32) -> Option<i32> {
    let mut x = a + b - a * b / a % b;
    x += 1; x -= 1; x *= 1; x /= 1; x %= 1;
    x &= 1; x |= 1; x ^= 1; x <<= 1; x >>= 1;
    let y = a << 1 >> 1 ^ b | a & b;
    let c = a == b && a != b || a < b && a > b || a <= b && a >= b;
    let n = !c;
    let r = 0..1; let s = 0..=1;
    let v = g()?;
    match x { 0 ... 9 => {} m @ 10 => {} 11 | 12 => {} _ => {} }
    let t = S { a: 1, ..u };
    let S { a, .. } = t;
    None
}
fn h<T: ?Sized>() {}
fn l<'a>(x: &'a str) -> &'a str { x }
extern \"C\" { fn printf(f: *const u8, ...); }
";

    #[test]
    fn every_operator_token_is_an_operator() {
        let all = spans("rust", OPERATORS);
        let tokens = [
            "!=", "%", "%=", "&&", "&=", "*=", "+", "+=", "-", "-=", "->", "..", "...", "..=", "/",
            "/=", "<<", "<<=", "<=", "=", "==", "=>", ">=", ">>", ">>=", "?", "@", "^", "^=", "|=",
            "||", "!", "<", ">", "|", "*", "&",
        ];
        assert_eq!(
            all.missing_operators(&tokens),
            Vec::<&str>::new(),
            "{:?}",
            all.dump()
        );
        // `?Sized`, an or-pattern, a struct base, a rest pattern, a binding.
        for (context, token) in [
            ("?Sized", "?"),
            ("11 | 12", "|"),
            ("..u", ".."),
            ("a, .. }", ".."),
            ("m @ 10", "@"),
            ("<'a>", "'"),
            ("&'a str)", "'"),
        ] {
            assert_eq!(
                all.within(context, token),
                Some("operator"),
                "{context}: {:?}",
                all.dump()
            );
        }
    }

    #[test]
    fn token_trees_have_operators() {
        let text = "fn f() { m!(a < b > c | d ! e / f && g); }\n#[cfg(a = \"b\")]\nfn g() {}\n";
        let all = spans("rust", text);
        for token in ["<", ">", "|", "/", "&&", "="] {
            assert!(all.all_are(token, "operator"), "{token}: {:?}", all.dump());
        }
        assert_eq!(all.at("!", 0), Some("function.macro"), "{:?}", all.dump());
        assert_eq!(all.at("!", 1), Some("operator"), "{:?}", all.dump());
        assert_eq!(all.at("\"b\"", 0), Some("string"), "{:?}", all.dump());
    }

    #[test]
    fn generics_and_closures_bracket() {
        let text = "fn f<T>(v: Vec<T>) -> ! {\n    let c = |a, b| a;\n    let d = || 1;\n    let e = Vec::<u8>::new();\n    loop {}\n}\n";
        let all = spans("rust", text);
        assert!(all.all_are("<", "punctuation.bracket"), "{:?}", all.dump());
        assert!(all.all_are("|", "punctuation.bracket"), "{:?}", all.dump());
        // A closure with no parameters is two `|` tokens, not `||`.
        assert_eq!(
            all.within("|| 1", "||"),
            Some("punctuation.bracket"),
            "{:?}",
            all.dump()
        );
        // `->` is an operator; the never type's `!` isn't.
        assert_eq!(all.at("->", 0), Some("operator"), "{:?}", all.dump());
        assert!(!all.operator_over("-> !", "!"), "{:?}", all.dump());
        for context in ["<T>", "<T>)", "<u8>"] {
            assert_eq!(
                all.within(context, ">"),
                Some("punctuation.bracket"),
                "{context}: {:?}",
                all.dump()
            );
        }
    }

    #[test]
    fn macro_attribute_and_doc_comment_marks_keep_their_highlights() {
        let text = "//! Crate.\n#![allow(dead_code)]\n/// Doc.\nfn f() { println!(\"x\"); }\n";
        let all = spans("rust", text);
        assert!(!all.has_operator("!"), "{:?}", all.dump());
        assert!(!all.has_operator("/"), "{:?}", all.dump());
        let bang = text.find("println!").unwrap() + "println".len();
        assert!(
            all.spans
                .iter()
                .any(|(span, highlight)| span.contains(&bang) && *highlight == "function.macro"),
            "{:?}",
            all.dump()
        );
    }
}

#[cfg(feature = "python")]
#[test]
fn python_matrix_multiplication_is_an_operator_and_a_decorator_is_not() {
    let all = spans("python", "@cache\ndef f(a, b):\n    return a @ b\n");
    assert_eq!(
        all.within("a @ b", "@"),
        Some("operator"),
        "{:?}",
        all.dump()
    );
    assert!(!all.operator_over("@cache", "@"), "{:?}", all.dump());
}

#[cfg(feature = "javascript")]
#[test]
fn javascript_ternary_spread_and_rest_are_operators() {
    let text = "const a = b ? c : d;\nconst e = [...f];\nconst { g, ...h } = i;\nfunction j(...k) {}\nconst l = { m: 1 };\n";
    let all = spans("javascript", text);
    assert!(all.all_are("?", "operator"), "{:?}", all.dump());
    assert!(all.all_are("...", "operator"), "{:?}", all.dump());
    assert_eq!(
        all.within("c : d", ":"),
        Some("operator"),
        "{:?}",
        all.dump()
    );
    assert!(!all.operator_over("m: 1", ":"), "{:?}", all.dump());
}

#[cfg(feature = "typescript")]
mod typescript {
    use super::spans;

    const TEXT: &str = "\
function f<T>(x: T, ...r: T[]): T | null { return x ? x! : null; }
const e = [...a];
interface I { a?: number; }
type C<T> = T extends string ? 1 : 2;
type R<T extends unknown[]> = [...T];
const v = new Map<string, number>();
";

    fn check(language: &str) {
        let all = spans(language, TEXT);
        // Ternary, spread and rest, a conditional type, a tuple type's rest.
        for (context, token) in [
            ("x ? x!", "?"),
            ("x! : null", ":"),
            ("string ? 1", "?"),
            ("1 : 2", ":"),
            ("...r", "..."),
            ("[...a]", "..."),
            ("[...T]", "..."),
        ] {
            assert_eq!(
                all.within(context, token),
                Some("operator"),
                "{context}: {:?}",
                all.dump()
            );
        }
        // An optional member's `?` and type annotations' `:` are type syntax.
        for (context, token) in [("a?:", "?"), ("a?:", ":"), ("x: T", ":"), ("): T", ":")] {
            assert!(
                !all.operator_over(context, token),
                "{context}: {:?}",
                all.dump()
            );
        }
        // Non-null `!` and a union's `|` were operators already.
        assert_eq!(all.within("x!", "!"), Some("operator"), "{:?}", all.dump());
        assert_eq!(
            all.within("T | null", "|"),
            Some("operator"),
            "{:?}",
            all.dump()
        );
        // Type parameters and arguments bracket.
        assert!(all.all_are("<", "punctuation.bracket"), "{:?}", all.dump());
        assert!(all.all_are(">", "punctuation.bracket"), "{:?}", all.dump());
    }

    #[test]
    fn typescript_operators() {
        check("typescript");
    }

    #[test]
    fn tsx_operators() {
        check("tsx");
    }
}

#[cfg(feature = "go")]
#[test]
fn go_bit_clear_is_an_operator() {
    let all = spans(
        "go",
        "package p\n\nfunc f(a, b int) int {\n\ta &^= b\n\treturn a &^ b\n}\n",
    );
    assert_eq!(
        all.within("a &^= b", "&^="),
        Some("operator"),
        "{:?}",
        all.dump()
    );
    assert_eq!(
        all.within("a &^ b", "&^"),
        Some("operator"),
        "{:?}",
        all.dump()
    );
}

/// C's operators, every one C++ has too.
#[cfg(any(feature = "c", feature = "cpp"))]
const C_OPERATORS: &str = "\
int f(int a, int b) {
    int x = !a % b / a ^ b | ~a;
    x %= 1; x &= 1; x *= 1; x /= 1; x <<= 1; x >>= 1; x ^= 1; x |= 1;
    x = a << 1 >> 1;
    x = a <= b && a >= b || a < b || a > b || a == b || a != b;
    x = a ? b : -a;
    x++; x--; x += 1; x -= 1;
    int *p = &x;
    switch (x) { case 1: break; }
    return *p + p->y;
}
";

#[cfg(any(feature = "c", feature = "cpp"))]
const C_TOKENS: &[&str] = &[
    "!", "%", "%=", "&=", "*=", "/", "/=", "<<", "<<=", "<=", ">=", ">>", ">>=", "^", "^=", "|",
    "|=", "~", "?", ":", "--", "-", "-=", "->", "=", "!=", "*", "&", "&&", "+", "++", "+=", "<",
    "==", ">", "||",
];

#[cfg(feature = "c")]
#[test]
fn c_every_operator_token_is_an_operator() {
    let all = spans("c", C_OPERATORS);
    assert_eq!(
        all.missing_operators(C_TOKENS),
        Vec::<&str>::new(),
        "{:?}",
        all.dump()
    );
    // A case label's `:` isn't the conditional's.
    assert_eq!(
        all.within("b : -a", ":"),
        Some("operator"),
        "{:?}",
        all.dump()
    );
    assert!(!all.operator_over("case 1:", ":"), "{:?}", all.dump());
}

#[cfg(feature = "cpp")]
mod cpp {
    use super::{C_OPERATORS, C_TOKENS, spans};

    #[test]
    fn every_operator_token_is_an_operator() {
        let all = spans("cpp", C_OPERATORS);
        assert_eq!(
            all.missing_operators(C_TOKENS),
            Vec::<&str>::new(),
            "{:?}",
            all.dump()
        );
        let text = "\
bool g(A a, A b, int A::*m, int (A::*n)(), A *p) {
    auto c = a <=> b;
    int d = a.*m + (p->*n)();
    return a and b or not a xor b bitand c bitor compl c not_eq b;
}
void h(int x) { x and_eq 1; x or_eq 1; x xor_eq 1; x = ~x; }
";
        let all = spans("cpp", text);
        let tokens = [
            "<=>", ".*", "->*", "and", "or", "not", "xor", "bitand", "bitor", "compl", "not_eq",
            "and_eq", "or_eq", "xor_eq", "~",
        ];
        assert_eq!(
            all.missing_operators(&tokens),
            Vec::<&str>::new(),
            "{:?}",
            all.dump()
        );
    }

    #[test]
    fn templates_bracket_and_a_destructor_keeps_its_tilde() {
        let text = "\
template <typename T> struct A { ~A(); };
std::vector<std::vector<int>> v;
";
        let all = spans("cpp", text);
        assert!(!all.has_operator("<"), "{:?}", all.dump());
        assert!(!all.has_operator(">"), "{:?}", all.dump());
        assert!(!all.has_operator(">>"), "{:?}", all.dump());
        assert!(all.all_are("<", "punctuation.bracket"), "{:?}", all.dump());
        assert!(all.all_are(">", "punctuation.bracket"), "{:?}", all.dump());
        // Both characters of a nested template's `>>`, each its own list's.
        let nested = text.find("int>>").unwrap() + "int".len();
        for offset in [nested, nested + 1] {
            assert_eq!(
                all.covering(offset..offset + 1),
                Some("punctuation.bracket"),
                "{offset}: {:?}",
                all.dump()
            );
        }
        assert!(!all.has_operator("~"), "{:?}", all.dump());
    }
}

#[cfg(feature = "java")]
mod java {
    use super::spans;

    #[test]
    fn every_operator_token_is_an_operator() {
        let text = "\
class A {
    int f(int a, int b) {
        int x = !c ? a % b / a ^ b | ~a & b : -a * +b;
        x %= 1; x &= 1; x *= 1; x /= 1; x <<= 1; x >>= 1; x >>>= 1; x ^= 1; x |= 1;
        x += 1; x -= 1; x++; x--;
        x = a << 1 >> 1 >>> 1;
        boolean y = a <= b && a >= b || a < b || a > b || a == b || a != b;
        Runnable r = () -> {};
        return switch (x) { case 1 -> 2; default -> 3; };
    }
}
";
        let all = spans("java", text);
        let tokens = [
            "!", "!=", "%", "%=", "&", "&&", "&=", "*", "*=", "+", "++", "+=", "-", "--", "-=",
            "->", "/", "/=", "<<", "<<=", "<=", "=", "==", ">=", ">>", ">>=", ">>>", ">>>=", "^",
            "^=", "|", "|=", "||", "~", "<", ">", "?", ":",
        ];
        assert_eq!(
            all.missing_operators(&tokens),
            Vec::<&str>::new(),
            "{:?}",
            all.dump()
        );
    }

    #[test]
    fn generics_and_a_wildcard_are_not_operators() {
        let text = "\
class A<T> {
    java.util.List<? extends T> l = new java.util.ArrayList<>();
    @Override
    public String toString() { return \"\"; }
}
";
        let all = spans("java", text);
        assert!(!all.has_operator("<"), "{:?}", all.dump());
        assert!(!all.has_operator(">"), "{:?}", all.dump());
        assert!(!all.has_operator("<>"), "{:?}", all.dump());
        assert!(!all.has_operator("?"), "{:?}", all.dump());
    }
}
