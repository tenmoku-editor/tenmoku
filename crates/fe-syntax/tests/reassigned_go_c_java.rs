//! Reassigned locals and parameters in Go, C, C++ and Java, from
//! `queries/reassigned/`. Each fixture marks every name expected in `«` and
//! `»` ([`support`]). C++ is an extension by default: its fixture runs with
//! `--features cpp`.

#![cfg(all(feature = "go", feature = "c", feature = "java"))]

#[path = "support/reassigned.rs"]
mod support;

use fe_syntax::reassigned_supported;
use support::{assert_marks, found, parameters};

const GO: &str = "\
package main

import \"fmt\"

type point struct{ x, y int }

var total = 0

func f(«a» int, b int, «rest» ...int) (n int, err error) {
	«a» = «a» + b
	«rest» = nil
	«count» := 0
	«count» += len(«rest»)
	«i» := 0
	«i»++
	x, err := parse()
	y, err := parse()
	n = x + y
	once := 1
	var later int
	later = 2
	const k = 3
	for _, v := range []int{1} {
		fmt.Println(v, once)
	}
	total = 1
	return «a» + «count» + «i» + once + later + k, err
}

func (s *point) move(«dx» int) {
	«dx» *= 2
	s.x += «dx»
	«x» := 0
	«x»--
	q := point{x: «x», y: 1}
	for «j» := 0; «j» < 3; «j»++ {
		g := func() {
			«dx»--
		}
		g()
	}
	if «v», ok := lookup(); ok {
		«v» = 0
		fmt.Println(«v», q)
	}
	_ = s
}

func step() error {
	«err» := check()
	if «err» != nil {
		return «err»
	}
	«err» = check()
	return «err»
}

func shadow() int {
	«n» := 1
	{
		n := 2
		fmt.Println(n)
	}
	«n» = 3
	return «n»
}

func parse() (int, error) { return 0, nil }
func lookup() (int, bool) { return 0, true }
func check() error        { return nil }
";

#[test]
fn go_marks_assigned_incremented_and_compound_assigned_locals_and_parameters() {
    assert_marks("go", GO);
    assert_eq!(
        parameters("go", GO),
        [
            "a", "rest", "a", "a", "rest", "rest", "a", "dx", "dx", "dx", "dx"
        ],
        "parameters are told apart"
    );
}

#[test]
fn go_redeclaring_short_variable_declarations_mark_nothing() {
    let text = "\
package main

func two() (int, error) { return 0, nil }

func f() error {
	a, err := two()
	b, err := two()
	_, _ = a, b
	for _, c := range []int{a} {
		_ = c
	}
	return err
}
";
    assert_eq!(found("go", text), []);
}

const C: &str = "\
#include <stdio.h>
#define LIMIT 3

int total = 0;
int helper(int a, int b);

static int step(int «a», int b, const char *«s») {
  «a» = «a» + b;
  «s»++;
  int «count» = 0;
  «count» += «a»;
  int «i»;
  for («i» = 0; «i» < LIMIT; «i»++) {
    «count»--;
  }
  const int k = 1;
  int once = 2;
  int later;
  later = 3;
  int *const p = &once;
  *p = 4;
  int arr[2] = {0};
  arr[0] = 1;
  total = 5;
  int add(int x, int y);
  int (*«op»)(int, int) = helper;
  «op» = add;
  int «n» = 1;
  {
    int n = 2;
    printf(\"%d\", n);
  }
  «n» = 3;
  return «count» + k + once + later + arr[0] + b + *«s» + «op»(«n», 1);
}
";

#[test]
fn c_marks_reassigned_locals_and_parameters_but_not_const_ones() {
    assert_marks("c", C);
    assert_eq!(
        parameters("c", C),
        ["a", "s", "a", "a", "s", "a", "s"],
        "parameters are told apart"
    );
}

#[test]
fn a_c_prototypes_parameters_bind_nothing() {
    // `x` here is the prototype's parameter, not `f`'s local: were it bound
    // as one, the local would be written twice.
    let text = "\
void f(void) {
  int g(int x);
  int x = 1;
  g(x);
}
";
    assert_eq!(found("c", text), []);
}

#[cfg(feature = "cpp")]
const CPP: &str = "\
#include <utility>
#include <vector>

namespace util {
int limit = 3;
}

int scale(int «a», int &r, const std::vector<int> &xs, int «step» = 1) {
  «a» *= «step»;
  «step» = 2;
  r = «a»;
  int &alias = r;
  alias = 4;
  int «sum» = 0;
  for (const auto &x : xs) {
    «sum» += x;
  }
  for (auto «v» : xs) {
    «v» = «v» * 2;
  }
  const int k = 1;
  int «limit» = util::limit;
  «limit»++;
  auto add = [&«sum»](int «d») {
    «d»++;
    «sum» += «d»;
  };
  add(k);
  auto [first, second] = std::pair<int, int>(1, 2);
  return «sum» + «limit» + alias + first + second + k;
}
";

#[cfg(feature = "cpp")]
#[test]
fn cpp_marks_reassigned_locals_and_parameters_but_not_references_or_const_ones() {
    assert_marks("cpp", CPP);
    assert_eq!(
        parameters("cpp", CPP),
        ["a", "step", "a", "step", "step", "a", "d", "d", "d"],
        "parameters are told apart"
    );
}

const JAVA: &str = "\
package demo;

import java.util.List;
import java.util.function.IntUnaryOperator;

class Counter {
    private int count;
    private int total;

    int start() {
        return 0;
    }

    int sum(List<Integer> items, int «start», final int limit, boolean even, int... «more») {
        «start» += limit + start();
        «more» = new int[0];
        int «total» = «start»;
        for (int «i» = 0; «i» < limit; «i»++) {
            «total» += «i»;
        }
        for (final int item : items) {
            «total» = «total» + item;
        }
        final int k;
        if (even) {
            k = 1;
        } else {
            k = 2;
        }
        int once = 2;
        int later;
        later = 3;
        count = once;
        this.total = «total»;
        Runnable bump = () -> count++;
        try (java.io.StringReader reader = new java.io.StringReader(\"x\")) {
            reader.read();
        } catch (Exception «e») {
            «e» = null;
        }
        total:
        for (int «j» = 0; «j» < 1; «j»++) {
            break total;
        }
        IntUnaryOperator twice = «n» -> «n» *= 2;
        return «total» + k + once + later + «more».length;
    }
}
";

#[test]
fn java_marks_reassigned_locals_and_parameters_but_not_final_ones() {
    assert_marks("java", JAVA);
    assert_eq!(
        parameters("java", JAVA),
        ["start", "more", "start", "more", "start", "n", "n", "more"],
        "parameters are told apart; a catch clause's isn't one"
    );
}

#[test]
fn go_c_and_java_are_supported() {
    for language in ["go", "c", "cpp", "java"] {
        assert!(reassigned_supported(language), "{language}");
    }
}
