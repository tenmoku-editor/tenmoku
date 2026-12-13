# Debugging

> Status: stub

Breakpoints, starting a debug session, stepping and inspecting variables.

## Ports a program listens on

In a remote window, a `[[launch]]` entry in `.tenmoku/launch.toml` can say
which ports its program listens on:

```toml
[[launch]]
name = "server"
adapter = "lldb-dap"
program = "${workspaceFolder}/target/debug/server"
ports = [8080]
```

When the configuration starts, each is forwarded to this machine as it
appears, in the same forms and by the same rules as
[a task's ports](terminal.md#ports-a-task-listens-on), while the configuration
is starting or its session runs. A bad `ports` is
reported, and its configuration is left out. `.vscode/launch.json` has no such
key.
