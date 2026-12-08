//! Rainbow variables' colours come from a fixed hash of the name: the same
//! name is the same colour in every file, session and machine, and names
//! spread over all five.

use std::collections::HashSet;

use fe_editor::decorations::{
    RAINBOW_VARIABLES, fnv1a, rainbow_index, rainbow_variable, rainbow_variable_in,
};

#[test]
fn the_hash_is_fnv_1a() {
    // The FNV-1a 32-bit reference values.
    assert_eq!(fnv1a(b""), 0x811c_9dc5);
    assert_eq!(fnv1a(b"a"), 0xe40c_292c);
    assert_eq!(fnv1a(b"foobar"), 0xbf9c_f968);
}

#[test]
fn golden_names_keep_their_colours() {
    for (name, index) in [
        ("x", 1),
        ("item", 2),
        ("name", 3),
        ("i", 3),
        ("value", 4),
        ("count", 5),
        ("index", 5),
    ] {
        assert_eq!(rainbow_index(name), index, "{name}");
        assert_eq!(
            rainbow_variable(name),
            format!("variable.rainbow.{index}"),
            "{name}"
        );
    }
}

#[test]
fn the_same_name_is_the_same_colour() {
    for name in ["count", "a_much_longer_identifier", "größe", "$el", ""] {
        let index = rainbow_index(name);
        assert!((1..=5).contains(&index), "{name}: {index}");
        let copy: String = name.chars().collect();
        assert_eq!(rainbow_index(&copy), index, "{name}");
        assert_eq!(rainbow_variable(name), RAINBOW_VARIABLES[index - 1]);
        // In pieces, as a rope's chunks give it, the same colour.
        for (at, _) in name.char_indices() {
            let (a, b) = name.split_at(at);
            assert_eq!(
                rainbow_variable_in([a, b]),
                rainbow_variable(name),
                "{name} at {at}"
            );
        }
        assert_eq!(rainbow_variable_in([] as [&str; 0]), rainbow_variable(""));
    }
}

#[test]
fn fifty_names_spread_over_all_five() {
    let names = "i j k n x y a b s t count index value result total item items key name \
                 path text line row col start end offset len size node parent child left \
                 right first last prev next acc sum max min data buf err ctx config options \
                 args event";
    let names: Vec<&str> = names.split_whitespace().collect();
    assert_eq!(names.len(), 50);
    let mut counts = [0usize; 5];
    for name in &names {
        counts[rainbow_index(name) - 1] += 1;
    }
    assert!(counts.iter().all(|&n| n > 0), "{counts:?}");
    // No colour takes more than twice its share.
    assert!(counts.iter().all(|&n| n <= 20), "{counts:?}");
    let used: HashSet<&str> = names.iter().map(|name| rainbow_variable(name)).collect();
    assert_eq!(used.len(), 5);
}
