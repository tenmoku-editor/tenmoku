//! The `.m` sniff (see `m_file_sniff.rs`) lexes a line's strings and
//! comments to tell Objective-C from MATLAB: a `%` is C's modulo after an
//! operand in a C-looking statement and a MATLAB comment otherwise, a `'` in
//! a double-quoted string opens no char array, and a C character literal in
//! `fprintf`'s arguments is not a MATLAB format (T2136 follow-ups).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fe_syntax::{GrammarSpec, detect_language, register_language, unregister_language};

/// Picks `matlab`.
const MATLAB: &[&str] = &[
    // A MATLAB `%` comment with a `;` after it and before a `/*`.
    "x = 1 % a; /* b\nclc\n",
    "x = 1; % a; /* b\nclc\n",
    "y = f(x) % a; /* b\nfunction g\n",
    "x = 1 % a; /* b */ c; /* d\nclc\n",
    // MATLAB escapes in strings.
    "disp('It''s 100%');\n",
    "disp(\"Progress: \"\"100%\"\"\");\n",
    "s = 'it''s /* x';\nclc\n",
    // A variable named like a C type, or a MATLAB string with `\''`.
    "id = 1 % note /* c\nclc\n",
    "sample_t = 1 % note /* c\nclc\n",
    "fprintf(fid, '\\''%d', x);\n",
    "id(1) = 1 % note /* c\nclc\n",
    "sample_t(1) = 1 % note /* c\nclc\n",
    "id{2} = 1 % note /* c\nclc\n",
    "fprintf(fid, '\\'' %d', x);\n",
    "fprintf(fid, '\\'': %d', x);\n",
    // A single-quoted format that is the whole first argument.
    "fprintf('%d\\n', 3)\n",
    "fprintf( '%d' , 3);\n",
    "fprintf(sprintf('%d', 3));\n",
    "fprintf(fid, '%d\\n', 3);\n",
    // `clear` with options is a command.
    "clear -regexp ^tmp;\nx = 1;\n",
    "clear -except a b\n",
    "clear all\n",
];

/// Picks `objc`.
const OBJC: &[&str] = &[
    // A C comment ending in `*/;` before a statement.
    "int n; /* a\nfunction f\n*/;\n#import \"Foo.h\"\n",
    "int n = 1; /* a */; /* b\nclc\n*/\n",
    "int n; /* x */; /* y\n% z\nfunction f\n*/\n@end\n",
    // C modulo after a comment or `++`.
    "int r = a /* units */ % b; /* c\nclc\n*/\n",
    "int r = a++ % b; /* c\nclc\n*/\n",
    "int r = a-- % b; /* c\nclc\n*/\n",
    "fprintf(stderr, \"%d\", '\\''%2); // 100%\n",
    "fprintf(stderr, \"%c%c\", '\\'', '\\''); // 100%\n",
    "return (a) % b; /* c\nclc\n*/\n",
    // C modulo before a C comment.
    "int r = a % b; /* c\nfunction f\nclc\n*/\n",
    "unsigned r = a % b; /* c\nclc\n*/\n",
    "NSInteger r = (a + 1) % n; /* c\nclc\n*/\n",
    "static int r = a%b; /* c\nclc\n*/\n",
    "return a % b; /* c\nclc\n*/\n",
    // A `'` in a double-quoted string opens no char array.
    "printf(\"it's %d\", x);\n#import \"Foo.h\"\n",
    "printf(\"it's %d\", x);\nclc = 1;\n",
    "printf(\"it's /* x\", x);\nint n;\n",
    "NSLog(@\"don't\");\nint n; /* c\nclc\n*/\n",
    // C character literals in fprintf's stream expression.
    "fprintf(c == '%' ? stdout : stderr, \"%c\", c);\n",
    "fprintf(streams['%'], \"%d\", n);\n",
    "fprintf('%' == c ? stdout : stderr, \"%c\", c);\n",
    // An escaped apostrophe later in the call.
    "fprintf(stderr, \"%c\", '\\''); // 100%\n",
    "fprintf(stderr, \"%c\", '\\''); /* 100% */\n",
    // `clear` as a call or an assignment target is not a marker.
    "clear(x);\n",
    "clear = 3;\n",
];

fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn registered(languages: &[&str]) {
    for name in ["objc", "matlab"] {
        unregister_language(name);
    }
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo");
    let wasm = PathBuf::from(manifest).join("tests/fixtures/tree-sitter-json.wasm");
    for language in languages {
        register_language(&GrammarSpec {
            language: (*language).into(),
            wasm: wasm.clone(),
            extensions: vec!["m".into()],
            ..GrammarSpec::default()
        })
        .unwrap();
    }
}

fn assert_all(texts: &[&str], want: &str) {
    for text in texts {
        let got = detect_language(Some(Path::new("a.m")), text, "");
        assert_eq!(got, Some(want), "{text:?}");
    }
}

#[test]
fn the_lexing_picks_the_language() {
    let _lock = lock();
    for order in [["objc", "matlab"], ["matlab", "objc"]] {
        registered(&order);
        assert_all(MATLAB, "matlab");
        assert_all(OBJC, "objc");
    }
}
