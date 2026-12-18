//! The log viewer's `log.*` highlight names (fe-logstyle's `names`) are
//! aliases of colours already in the vocabulary.

use fe_syntax::Highlight;

/// fe-logstyle's `names::ALL`, with the name each is drawn as.
const LOG_NAMES: &[(&str, &str)] = &[
    ("log.timestamp", "comment"),
    ("log.level.fatal", "comment.fixme"),
    ("log.level.error", "comment.fixme"),
    ("log.level.warning", "comment.warn"),
    ("log.level.info", "comment.note"),
    ("log.level.debug", "comment"),
    ("log.level.trace", "comment"),
    ("log.key", "property"),
    ("log.string", "string"),
    ("log.number", "number"),
    ("log.literal", "constant.builtin"),
    ("log.id", "constant"),
    ("log.address", "markup.link.url"),
    ("log.source", "module"),
];

#[test]
fn every_log_name_resolves_to_an_existing_colour() {
    for (name, colour) in LOG_NAMES {
        let resolved =
            Highlight::from_capture(name).unwrap_or_else(|| panic!("{name} resolves to nothing"));
        assert_eq!(resolved.name(), *colour, "{name}");
    }
}

#[test]
fn a_longer_log_name_falls_back_to_its_parent() {
    let key = Highlight::from_capture("log.key").unwrap();
    assert_eq!(Highlight::from_capture("log.key.nested"), Some(key));
    assert_eq!(Highlight::from_capture("log"), None);
}
