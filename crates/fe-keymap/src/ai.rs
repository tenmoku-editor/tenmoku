//! The shipped tables without the AI features, for a run with
//! `experimental.ai` off: the full [`crate::DEFAULT`] and [`crate::MENUS`]
//! stay the default, and these drop what leads to an AI command.

use toml_edit::DocumentMut;

/// Whether `id` is a command the AI features own, which a run without them
/// hides.
pub fn is_ai_command(id: &str) -> bool {
    id.starts_with("chat.")
        || id.starts_with("agent.")
        || matches!(
            id,
            "ai.inline_edit"
                | "ai.show_changes"
                | "ai.changes_revert"
                | "problems.ask_agent"
                | "problems.explain"
                | "runs.ask_agent_about_failure"
                | "terminal.send_block_to_agent"
                | "git.draft_commit_message"
        )
}

/// `source` without the `[[table]]` entries, found by `path`, whose
/// `command` is an AI command. The rest is left byte for byte; text that
/// doesn't parse is returned as it is, for the loader to report.
fn without_ai_tables(source: &str, path: &[&str]) -> String {
    let Ok(mut doc) = source.parse::<DocumentMut>() else {
        return source.to_owned();
    };
    let keep = |table: &toml_edit::Table| {
        !table
            .get("command")
            .and_then(|command| command.as_str())
            .is_some_and(is_ai_command)
    };
    let Some((last, parents)) = path.split_last() else {
        return source.to_owned();
    };
    // Each parent is an array of tables (`[[menus]]`) or a table.
    fn walk(
        table: &mut toml_edit::Table,
        parents: &[&str],
        last: &str,
        keep: &dyn Fn(&toml_edit::Table) -> bool,
    ) {
        match parents.split_first() {
            None => {
                if let Some(array) = table
                    .get_mut(last)
                    .and_then(|item| item.as_array_of_tables_mut())
                {
                    array.retain(|entry| keep(entry));
                }
            }
            Some((first, rest)) => {
                if let Some(array) = table
                    .get_mut(first)
                    .and_then(|item| item.as_array_of_tables_mut())
                {
                    for entry in array.iter_mut() {
                        walk(entry, rest, last, keep);
                    }
                } else if let Some(inner) =
                    table.get_mut(first).and_then(|item| item.as_table_mut())
                {
                    walk(inner, rest, last, keep);
                }
            }
        }
    }
    walk(doc.as_table_mut(), parents, last, &keep);
    doc.to_string()
}

/// The keymap `keymap` without any binding to an AI command.
pub fn without_ai_bindings(keymap: &str) -> String {
    without_ai_tables(keymap, &["bindings"])
}

/// The menus `menus` without any item for an AI command.
pub fn without_ai_items(menus: &str) -> String {
    without_ai_tables(menus, &["menus", "items"])
}
