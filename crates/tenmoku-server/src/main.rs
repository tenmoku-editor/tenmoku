//! `tenmoku-server --stdio | daemon | --open | --version`: see the library's
//! docs.

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    use fe_remote_proto::BUILD;
    use std::process::ExitCode;
    use tenmoku_server::{Config, Daemon, Paths, ShimConfig, log_line, shim, stdio};

    let fail = |what: &str, e: std::io::Error| -> ExitCode {
        log_line(format_args!("{what}: {e}"));
        ExitCode::FAILURE
    };
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // A terminal's `tenmoku`: what follows is the command's own.
    if args.first().is_some_and(|arg| arg == "--open") {
        return shim::run(args.drain(..).skip(1));
    }
    let args: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    match args.iter().map(|arg| &**arg).collect::<Vec<_>>()[..] {
        ["--stdio"] => match (Paths::from_env(BUILD), std::env::current_exe()) {
            (Ok(paths), Ok(exe)) => match stdio::attach(&paths, &exe) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail("can't reach the daemon", e),
            },
            (Err(e), _) | (_, Err(e)) => fail("can't attach", e),
        },
        ["daemon"] => {
            let claimed = Paths::from_env(BUILD).and_then(|paths| {
                let shim = ShimConfig {
                    exe: std::env::current_exe()?,
                    dir: paths.shim_dir(),
                };
                let config = Config {
                    shim: Some(shim),
                    ..Config::default()
                };
                Daemon::claim(paths, config)
            });
            match claimed {
                Ok(Some(daemon)) => {
                    daemon.run();
                    ExitCode::SUCCESS
                }
                // Another daemon took the lock first, and serves.
                Ok(None) => ExitCode::SUCCESS,
                Err(e) => fail("can't start the daemon", e),
            }
        }
        ["--version"] => {
            println!("tenmoku-server {BUILD}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: tenmoku-server --stdio | daemon | --open | --version");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("tenmoku-server runs on Linux and macOS hosts (and in WSL)");
    std::process::ExitCode::FAILURE
}
