//! Reassigned variables and parameters, from `queries/reassigned/`.
//!
//! Each fixture is source text with every name expected to be marked in
//! `«` and `»`: the markers are taken out, the text is parsed, and the marks
//! found are put back in, to compare.

#![cfg(all(feature = "javascript", feature = "typescript", feature = "python"))]

use fe_buffer::Buffer;
use fe_syntax::{
    NoReassigned, Reassigned, Syntax, language_by_name, reassigned, reassigned_job,
    reassigned_supported,
};

/// `text` parsed whole as `language`.
fn parsed(language: &str, text: &str) -> Syntax {
    let buffer = Buffer::new(text);
    let mut syntax = Syntax::new(language_by_name(language).unwrap(), buffer.current());
    syntax.finish(syntax.parse_job().run());
    assert!(
        !syntax.tree().unwrap().root_node().has_error(),
        "the {language} fixture parses without errors"
    );
    syntax
}

/// The fixture without its markers.
fn source(fixture: &str) -> String {
    fixture.replace(['«', '»'], "")
}

/// What `language` finds in `fixture`'s text.
fn found(language: &str, fixture: &str) -> Vec<Reassigned> {
    reassigned(&parsed(language, &source(fixture))).unwrap()
}

/// `fixture`'s text with what `language` finds in markers.
fn marked(language: &str, fixture: &str) -> String {
    let text = source(fixture);
    let mut out = String::new();
    let mut at = 0;
    for it in found(language, fixture) {
        out.push_str(&text[at..it.range.start]);
        out.push('«');
        out.push_str(&text[it.range.clone()]);
        out.push('»');
        at = it.range.end;
    }
    out.push_str(&text[at..]);
    out
}

fn assert_marks(language: &str, fixture: &str) {
    assert_eq!(marked(language, fixture), fixture, "{language}");
}

/// The text of each mark that is a parameter's.
fn parameters(language: &str, fixture: &str) -> Vec<String> {
    let text = source(fixture);
    (found(language, fixture).into_iter())
        .filter(|it| it.parameter)
        .map(|it| text[it.range].to_owned())
        .collect()
}

const SCRIPT: &str = "\
function f(«a», b, «c» = 1) {
  «a» = «a» + b;
  «c»++;
  let «count» = 0;
  «count» += 1;
  let [«x», y] = [1, 2];
  [«x»] = [y];
  let { «z», w: «v» } = { z: 1, w: 2 };
  ({ «z», w: «v» } = { z: «v», w: «z» });
  const k = 1;
  let once = 2;
  let later;
  later = 3;
  for (let i of [1, 2]) {
    once + i;
  }
  return k + once + later + «count» + «x»;
}

let «n» = 1;
{
  let n = 2;
  n + 1;
}
«n» = 3;

let «m» = 0;
const inc = () => {
  «m»--;
};
for (let «j» = 0; «j» < 3; «j»++) {
  inc(«j»);
}
try {
  inc();
} catch («e») {
  «e» = null;
}

let «g» = 0;
const h = function g() {
  g = 1;
};
«g» = 2;
";

#[test]
fn script_lets_and_parameters_assigned_again_are_marked_at_every_use() {
    assert_marks("javascript", SCRIPT);
    assert_eq!(
        parameters("javascript", SCRIPT),
        ["a", "c", "a", "a", "c"],
        "parameters are told apart"
    );
}

const TYPESCRIPT: &str = "\
function g(«p»: number, q?: string, «r»: number = 1): number {
  «p» = 2;
  «r» *= «p»;
  const done: boolean = true;
  let «t»: number = 1;
  «t» -= 1;
  return «p» + «r» + «t» + (q ? 1 : 0) + (done ? 1 : 0);
}

class Box {
  constructor(private «size»: number) {
    «size»++;
  }
  grow(by: number): number {
    let «s» = this.size;
    «s» += by;
    return «s»;
  }
}

let «total» = 0;
function add(total: number) {
  return total + 1;
}
«total» = add(«total»);
";

#[test]
fn typescript_marks_typed_parameters_and_lets_but_not_consts_or_shadows() {
    assert_marks("typescript", TYPESCRIPT);
}

const TSX: &str = "\
let «label» = 'a';
«label» = 'b';
const name = 'c';
export const View = ({ «on» }: { on: boolean }) => {
  «on» = !«on»;
  return <div title={name}>{«label»}{«on» ? 1 : 0}</div>;
};
";

#[test]
fn tsx_marks_in_jsx_and_leaves_tags_alone() {
    assert_marks("tsx", TSX);
}

#[test]
fn script_eval_and_with_mark_nothing() {
    for text in [
        "let a = 1;\na = 2;\neval('a = 3');\n",
        "let a = 1;\na = 2;\nwith (Math) { a = PI; }\n",
    ] {
        assert_eq!(found("javascript", text), [], "{text}");
    }
}

const PYTHON: &str = "\
def f(«a», b, «c»=1, *«rest»):
    «a» = «a» + 1
    «c» += 1
    «rest» = ()
    «total» = 0
    for «total» in b:
        pass
    «k» = 0
    if («k» := len(b)):
        pass
    once = 2
    for i in b:
        print(i, once)
    with open(b) as handle:
        handle.read()
    return «a», «c», «total», «k»


«counter» = 0
name = 'x'


def bump():
    global «counter»
    «counter» = «counter» + 1


def local():
    counter = 5
    return counter


def outer():
    «x» = 1

    def inner():
        nonlocal «x»
        «x» = 2

    inner()
    return «x»


def single():
    y = 1
    return y


def guard():
    «err» = None
    try:
        pass
    except ValueError as «err»:
        pass
    with open('a') as «err»:
        pass
    return «err»


class Kind:
    size = 1
    size = 2

    def area(self, «w»):
        «w» += self.size
        return «w»
";

#[test]
fn python_marks_reassigned_names_and_resolves_global_and_nonlocal() {
    assert_marks("python", PYTHON);
    assert_eq!(
        parameters("python", PYTHON),
        [
            "a", "c", "rest", "a", "a", "c", "rest", "a", "c", "w", "w", "w"
        ],
    );
}

#[test]
fn python_single_initialising_assignments_mark_nothing() {
    let text = "\
x = 1
y: int = 2
z: int


def f(p, q=x):
    r = p + q
    s = [r for r in range(3)]
    return r, s, y, z
";
    assert_eq!(found("python", text), []);
}

#[test]
fn python_defaults_resolve_outside_the_function() {
    // The default `i` is the loop's, not the parameter: the parameter is
    // bound once.
    assert_marks(
        "python",
        "\
for «i» in range(3):
    pass
«i» = 0


def f(i=«i»):
    return i
",
    );
}

#[test]
fn python_star_imports_exec_and_globals_mark_nothing() {
    for text in [
        "from os import *\nx = 1\nx = 2\n",
        "x = 1\nx = 2\nexec('x = 3')\n",
        "x = 1\nx = 2\nglobals()['x'] = 3\n",
    ] {
        assert_eq!(found("python", text), [], "{text}");
    }
}

#[test]
fn only_scripts_and_python_are_supported() {
    for language in ["javascript", "typescript", "tsx", "python"] {
        assert!(reassigned_supported(language), "{language}");
    }
    assert!(!reassigned_supported("rust"));
    let rust = parsed("rust", "fn main() { let mut a = 1; a = 2; }\n");
    assert_eq!(reassigned(&rust).err(), Some(NoReassigned::Unsupported));
}

#[test]
fn a_cancelled_job_stops() {
    let syntax = parsed("javascript", "let a = 1;\na = 2;\n");
    let job = reassigned_job(&syntax).unwrap();
    assert_eq!(job.version(), syntax.version());
    assert_eq!(job.run(&|| true).err(), Some(NoReassigned::Cancelled));
}
