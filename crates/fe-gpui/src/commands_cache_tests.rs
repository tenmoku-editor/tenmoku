//! [`command_catalog`]'s registries are built once per thread and locale.

use super::*;

/// Set in the child process the locale test runs its body in: the locale is
/// process-wide, and other tests read titles.
const OWN_PROCESS: &str = "FE_GPUI_COMMANDS_CACHE_OWN_PROCESS";

/// The diff view's command whose title the test follows across locales.
const DIFF_COMMAND: &str = "diff.toggle_syntax";

fn title(list: &[CommandMeta]) -> String {
    (list.iter())
        .find(|meta| meta.id.as_str() == DIFF_COMMAND)
        .expect("the diff view's command is listed")
        .title
        .clone()
}

/// Every way in to the registries.
fn ask() -> [String; 2] {
    for _ in 0..2 {
        command_catalog();
        catalog_commands();
        command_list();
    }
    [title(&catalog_commands()), title(&command_list())]
}

#[test]
fn catalog_registries_are_built_once_per_locale() {
    if std::env::var_os(OWN_PROCESS).is_none() {
        let module = module_path!().split_once("::").unwrap().1;
        let name = format!("{module}::catalog_registries_are_built_once_per_locale");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&name, "--exact", "--test-threads=1"])
            .env(OWN_PROCESS, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "it ran: {stdout}");
        return;
    }
    kiln_l10n::set_locales(&["en-US".parse().unwrap()]);
    let english = ask();
    assert_eq!(CATALOG_BUILDS.get(), 1);

    // The pseudo-locale, made from the en-US catalogue.
    kiln_l10n::set_locales(&["en-XA".parse().unwrap()]);
    let pseudo = ask();
    assert_eq!(CATALOG_BUILDS.get(), 2);
    for (english, pseudo) in english.iter().zip(&pseudo) {
        assert_ne!(english, pseudo);
    }
}

#[test]
fn cached_catalog_answers_as_before() {
    let fresh = Catalog {
        editor: Rc::new(editor_registry()),
        vim: Rc::new(fe_vim::registry()),
        proposal: crate::view::proposal_registry(),
        diff: crate::diff_view::registry(),
        image: crate::image_viewer::registry(),
        hex: crate::hex_viewer::registry(),
        app: app_registry(),
    };
    // Cached already when asked the second time.
    command_catalog();
    let cached = command_catalog();
    let check = |catalog: &dyn CommandCatalog, id: &str| {
        catalog.check(&CommandId::parse(id).unwrap(), &Value::Null)
    };
    let answers = [
        ("editor.cut", "known"),
        (DIFF_COMMAND, "known"),
        ("nope.nothing", "unknown"),
        ("editor.insert", "bad args"),
    ];
    for (id, kind) in answers {
        let answer = check(&*cached, id);
        assert_eq!(answer, check(&fresh, id), "{id}");
        let answered = match answer {
            Ok(()) => "known",
            Err(CatalogError::UnknownCommand) => "unknown",
            Err(CatalogError::BadArgs(_)) => "bad args",
        };
        assert_eq!(answered, kind, "{id}");
    }
}
