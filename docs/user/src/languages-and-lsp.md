# Languages and LSP

> Status: stub

Syntax highlighting, grammar extensions, and language-server features such as completion, hover and diagnostics.

## CSS custom properties

css-variables-language-server is a built-in add-on: it runs beside a file's
main language server, for CSS, SCSS, Less, HTML, JavaScript, TypeScript, TSX,
Vue, Svelte and Astro. It completes, hovers, goes to the definition of and
colours the custom properties that the stylesheets under the project declare.
It reads saved files only.

Tenmoku doesn't install it. Install it with
`npm install -g css-variables-language-server`.

Its settings are the stylesheets it scans (`lookupFiles`) and the folders it
leaves out (`blacklistFolders`). Settings of your own replace the built-in
ones, so give both:

```toml
[lsp.servers.css-variables-language-server.settings.cssVariables]
lookupFiles = ["styles/**/*.css"]
blacklistFolders = ["**/node_modules", "**/dist"]
```

To turn it off:

```toml
[lsp.servers.css-variables-language-server]
enabled = false
```
