//! Template islands shaded in a real workbench, a test per template language
//! over its extension's sample (`extensions/grammars/<language>/test/`): the
//! template's own code, its `@template.island` captures, and not its HTML.
//! Each list is the sample's islands, whole and in order. Liquid is left out
//! (`liquid_is_left_out_and_the_others_capture_islands`).
//!
//! Ignored: the grammars are WebAssembly, which only
//! `scripts/build-grammar-wasm.sh jinja erb ejs handlebars razor vue svelte
//! astro` builds (and checks the samples' goldens). Then
//! `cargo nextest run -p fe-workbench --run-ignored all islands2`.

use std::path::{Path, PathBuf};

use fe_editor::decorations::Decoration;
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};

use super::{marks, open, workbench, write};
use crate::{Workbench, embedded_shading::shade};

/// Read at run time: the shared target can keep a compile-time path to a
/// deleted snapshot.
fn repository() -> PathBuf {
    Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..")
}

/// Registers the extension `language`'s grammar, from `wasm` in
/// `target/grammar-wasm`, with its queries, for its sample's extension, and
/// returns the sample.
pub(in crate::tests) fn load(language: &str, wasm: &str, sample: &str) -> PathBuf {
    fe_syntax::set_grammar_deadlines(fe_syntax::GrammarDeadlines {
        load: std::time::Duration::from_secs(120),
        parse: std::time::Duration::from_secs(120),
    });
    let dir = repository().join("extensions/grammars").join(language);
    let wasm = repository().join("target/grammar-wasm").join(wasm);
    assert!(
        wasm.is_file(),
        "{} doesn't exist: build it with scripts/build-grammar-wasm.sh {language}",
        wasm.display()
    );
    let manifest = std::fs::read_to_string(dir.join("extension.toml")).unwrap();
    let sample = dir.join("test").join(sample);
    let extension = sample.extension().unwrap().to_str().unwrap().to_owned();
    fe_syntax::register_language(&fe_syntax::GrammarSpec {
        language: language.to_owned(),
        wasm,
        extensions: vec![extension],
        highlights: Some(dir.join("highlights.scm")),
        injections: Some(dir.join("injections.scm")),
        earlier_patterns_win: manifest.contains("earlier_patterns_win = true"),
        ..fe_syntax::GrammarSpec::default()
    })
    .unwrap_or_else(|error| panic!("{language}: {error}"));
    sample
}

/// Opens `language`'s sample with shading on, and checks its islands are
/// `expected` ([`check`]).
fn shades_islands(
    cx: &mut TestAppContext,
    language: &str,
    wasm: &str,
    sample: &str,
    expected: &[&str],
) {
    let sample = load(language, wasm, sample);
    let text = std::fs::read_to_string(&sample).unwrap();
    let name = sample.file_name().unwrap().to_str().unwrap();
    let (workbench, cx) = workbench(cx, true);
    // Tall enough to show the whole sample, as the marks are set only near
    // the rows in view.
    cx.simulate_resize(size(px(1200.), px(4000.)));
    check(&workbench, language, name, &text, expected, cx);
}

/// Opens `text` as a file `name` of `language`, and checks its islands are
/// `expected`, whole and in order, each in a region of the language's own,
/// and that the editor shows each as one block: these and no other marks.
fn check(
    workbench: &Entity<Workbench>,
    language: &str,
    name: &str,
    text: &str,
    expected: &[&str],
    cx: &mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let editor = open(workbench, &write(&dir, name, text), cx);
    let (found, shaded) = editor.read_with(cx, |view, _| {
        let syntax = view.syntax().expect("the file is parsed");
        assert_eq!(syntax.language().name(), language);
        let regions = syntax.embedded_regions(0..text.len());
        let snapshot = view.model().snapshot();
        let mut shaded: Vec<Decoration> = Vec::new();
        for region in &regions {
            for range in &region.ranges {
                shade(snapshot.text(), range.clone(), &mut shaded);
            }
        }
        (regions, shaded)
    });
    assert!(
        found.iter().all(|region| region.language == language),
        "{language}: {:?}",
        (found.iter())
            .map(|region| region.language)
            .collect::<Vec<_>>()
    );
    let islands: Vec<&str> = (found.iter())
        .flat_map(|region| region.ranges.iter().map(|range| &text[range.clone()]))
        .collect();
    assert_eq!(islands, expected, "{language}: {name}");

    // The editor's marks: each island one block, through its rows.
    let shaded: Vec<_> = (shaded.into_iter())
        .map(|mark| (mark.kind, text[mark.range].to_owned()))
        .collect();
    assert_eq!(marks(workbench, &editor, cx), shaded, "{language}: {name}");
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh jinja"]
fn jinja_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(cx, "jinja", "tree-sitter-jinja.wasm", "sample.jinja", JINJA);
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh erb"]
fn erb_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(
        cx,
        "erb",
        "tree-sitter-embedded-template.wasm",
        "sample.erb",
        ERB,
    );
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh ejs"]
fn ejs_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(
        cx,
        "ejs",
        "tree-sitter-embedded-template.wasm",
        "sample.ejs",
        EJS,
    );
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh handlebars"]
fn handlebars_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(
        cx,
        "handlebars",
        "tree-sitter-handlebars.wasm",
        "sample.hbs",
        HANDLEBARS,
    );
}

/// The template grammars that capture islands, and Liquid, which is left
/// out: the body of its `{% raw %}` block, printed as it is, is no node of
/// its tree (`raw_content` is empty), so no capture can cut it out of an
/// island and leave the block's tags in. Without islands, Liquid's injected
/// layers are shaded as any language's are.
#[test]
fn liquid_is_left_out_and_the_others_capture_islands() {
    let query = |language: &str| {
        let path = repository()
            .join("extensions/grammars")
            .join(language)
            .join("injections.scm");
        std::fs::read_to_string(path).unwrap()
    };
    let captures = |language: &str| query(language).contains("@template.island");
    for language in [
        "jinja",
        "erb",
        "ejs",
        "handlebars",
        "razor",
        "vue",
        "svelte",
        "astro",
    ] {
        assert!(captures(language), "{language}");
    }
    assert!(!captures("liquid"));
    assert!(!query("liquid").contains("@template.text"));
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh razor"]
fn razor_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(
        cx,
        "razor",
        "tree-sitter-razor.wasm",
        "sample.cshtml",
        RAZOR,
    );
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh vue"]
fn vue_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(cx, "vue", "tree-sitter-vue.wasm", "sample.vue", VUE);
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh svelte"]
fn svelte_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(
        cx,
        "svelte",
        "tree-sitter-svelte.wasm",
        "sample.svelte",
        SVELTE,
    );
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh astro"]
fn astro_shades_its_islands_not_html(cx: &mut TestAppContext) {
    shades_islands(cx, "astro", "tree-sitter-astro.wasm", "sample.astro", ASTRO);
}

const JINJA: &[&str] = &[
    "{# A product page: extends a base layout, imports helpers, and fills blocks. #}",
    "{% extends \"layouts/base.html\" %}",
    "{% from \"macros/forms.html\" import field, button as btn with context %}",
    "{% from \"macros/util.html\" import table %}",
    "{% macro price(amount, currency=\"EUR\", digits=2) -%}",
    "{{ currency | upper }}",
    "{{- \"%.*f\" | format(digits, amount) }} {{ currency }}",
    "{%- endmacro %}",
    "{% block title %}{{ product.name | title }}",
    "{{ site.name }}{% endblock %}",
    "{% block content %}",
    "{{ product.id }}",
    "{{ product.name | e }}",
    "{% set discount = product.discount | default(0) %}",
    "{% set tags = [\"new\", 'sale', \"say \\\"hi\\\"\"] %}",
    "{% set limits = {\"min\": 1, \"max\": 99, \"ratio\": 0.75, \"mask\": 0xff, \"nil\": none} %}",
    "{% if product.stock > 0 and not product.hidden %}",
    "{{ product.stock }}",
    "{% elif product.preorder is defined %}",
    "{{ product.preorder.until | date(\"%d %b\") }}",
    "{% else %}",
    "{% endif %}",
    "{{ price(product.price * (1 - discount / 100), currency=site.currency) }}",
    "{% for tag in tags | sort if tag is string %}",
    "{{ loop.cycle('odd', 'even') }}",
    "{{ loop.index }}",
    "{{ tag }}",
    "{% else %}",
    "{% endfor %}",
    "{% with total = product.reviews | length, shown = 3 %}",
    "{% for review in product.reviews if review.score >= 4 %}",
    "{% if loop.index is divisibleby 2 %}{% continue %}{% endif %}",
    "{{ review.text | truncate(120, true) ~ \"...\" }}",
    "{% endfor %}",
    "{{ total }}",
    "{{ shown }}",
    "{% endwith %}",
    "{% filter upper %}",
    "{{ limits.max }}",
    "{% endfilter %}",
    "{% filter trim | striptags | upper %}",
    "{{ site.tagline }}",
    "{% endfilter %}",
    "{% filter trim | striptags | lower | upper | escape | title %}",
    "{% endfilter %}",
    "{% call(row) table(product.variants, columns=[\"size\", \"colour\"]) %}",
    "{{ row.size }}",
    "{{ row.colour | default(none) }}",
    "{% endcall %}",
    "{% set notes %}",
    "{{ product.lead_time or 2 }}",
    "{% endset %}",
    "{{ notes | safe }}",
    "{% autoescape false %}{{ product.description_html }}{% endautoescape %}",
    "{% include \"partials/share.html\" ignore missing %}",
    "{{ _(\"Back to the shop\") }}",
    "{% raw %}",
    "{% endraw %}",
    "{%- if product.related is iterable and product.related | length > 0 +%}",
    "{{ btn(\"See related\", kind=\"link\", disabled=false) }}",
    "{%- endif %}",
    "{% endblock %}",
];

const ERB: &[&str] = &[
    "<%# app/views/orders/show.html.erb: one order, its items and a total. %>",
    r#"<%
  # Work out the totals once, before any markup.
  TAX_RATE = 0.13
  subtotal = @order.items.sum { |item| item.price * item.quantity }
  total = (subtotal * (1 + TAX_RATE)).round(2)
  status = @order.shipped? ? :shipped : :pending
  greeting = "Thanks, #{@order.customer.first_name}!\n"
%>"#,
    "<%= @order.reference %>",
    "<%= stylesheet_link_tag \"orders\", media: \"all\" %>",
    "<%= status %>",
    "<%= @order.id %>",
    "<%= greeting.strip %>",
    "<%= @order.reference %>",
    "<%= @order.created_at.strftime(\"%-d %B %Y\") %>",
    "<%- if @order.items.empty? -%>",
    "<%- else -%>",
    "<% @order.items.each_with_index do |item, index| %>",
    "<%= index.even? ? 'even' : 'odd' %>",
    "<%= link_to item.name, product_path(item.product_id) %>",
    "<%= item.quantity %>",
    "<%= number_to_currency(item.price, unit: \"$\") %>",
    "<% end %>",
    "<%- end -%>",
    "<%# Totals: tax is added here, not stored on the order. %>",
    "<%= number_to_currency(subtotal) %>",
    "<%= (TAX_RATE * 100).to_i %>",
    "<%= number_to_currency(total - subtotal) %>",
    "<%= number_to_currency(total, precision: 2) %>",
    "<% unless @order.notes.nil? || @order.notes.blank? %>",
    "<%= simple_format(h(@order.notes)) %>",
    "<% end %>",
    "<%= form_with model: @order, method: :patch do |form| %>",
    "<%= form.label :notes, \"Notes\" %>",
    "<%= form.text_area :notes, rows: 4, placeholder: 'Anything we should know?' %>",
    "<%= form.submit \"Save\", class: \"button primary\" %>",
    "<% end %>",
    "<%= @order.id.to_json %>",
];

const EJS: &[&str] = &[
    "<%# views/orders/show.ejs: one order, its items and a total. %>",
    r#"<%
  // Work out the totals once, before any markup.
  const TAX_RATE = 0.13;
  const subtotal = order.items.reduce((sum, item) => sum + item.price * item.quantity, 0);
  const total = Math.round(subtotal * (1 + TAX_RATE) * 100) / 100;
  const status = order.shipped ? "shipped" : "pending";
  const greeting = `Thanks, ${order.customer.firstName}!\n`;
%>"#,
    "<%= order.reference %>",
    "<%= status %>",
    "<%= order.id %>",
    "<%- include(\"partials/header\", { user: order.customer }) %>",
    "<%= greeting.trim() %>",
    "<%= order.reference %>",
    "<%= new Date(order.createdAt).toLocaleDateString(\"en-GB\") %>",
    "<% if (order.items.length === 0) { -%>",
    "<% } else { -%>",
    "<%_ order.items.forEach(function (item, index) { _%>",
    "<%= index % 2 === 0 ? 'even' : 'odd' %>",
    "<%= item.productId %>",
    "<%= item.name %>",
    "<%= item.quantity %>",
    "<%= formatCurrency(item.price, { unit: \"$\" }) %>",
    "<%_ }); _%>",
    "<% } -%>",
    "<%# Totals: tax is added here, not stored on the order. %>",
    "<%= formatCurrency(subtotal) %>",
    "<%= Math.trunc(TAX_RATE * 100) %>",
    "<%= formatCurrency(total - subtotal) %>",
    "<%= formatCurrency(total, { precision: 2 }) %>",
    "<% if (order.notes != null && order.notes.trim() !== \"\") { %>",
    "<%= order.notes %>",
    "<% } %>",
    "<%= order.id %>",
    "<%- JSON.stringify(order.id) %>",
];

const HANDLEBARS: &[&str] = &[
    "{{!-- A page layout: block comment --}}",
    "{{! a short comment }}",
    "{{title}}",
    "{{site.name}}",
    "{{bodyClass}}",
    "{{> header user=currentUser}}",
    "{{user.firstName}} {{this.lastName}}",
    "{{{rawHtml}}}",
    "{{greet \"say \\\"hi\\\"\" 'it\\'s'}}",
    "{{&ampersand}}",
    "{{#if items}}",
    "{{#each items as |item index|}}",
    "{{index}}",
    "{{if item.active \"on\" 'off'}}",
    "{{item.name}}",
    "{{formatPrice item.price 2 currency=\"USD\"}}",
    "{{#if (gt item.stock 0)}}",
    "{{else if item.preorder}}",
    "{{else}}",
    "{{/if}}",
    "{{else}}",
    "{{/each}}",
    "{{else}}",
    "{{/if}}",
    "{{#unless hidden}}",
    "{{lookup names 0}} {{flags true false null 42 -3.5}}",
    "{{/unless}}",
    "{{#with person}}",
    "{{~name~}}",
    "{{../parent.title}}",
    "{{array.[property-name]}}",
    "{{/with}}",
    "{{#> layout title=\"Main\"}}",
    "{{/layout}}",
    "{{#*inline \"row\"}}",
    "{{cell}}",
    "{{/inline}}",
    "{{{{raw}}}}",
    "{{{{/raw}}}}",
];

const RAZOR: &[&str] = &[
    "@page \"/orders/{id:int}\"",
    "@model Shop.Pages.OrderModel",
    "@using System.Globalization",
    "@using Shop.Services",
    "@inject IPriceService Prices",
    "@addTagHelper *, Microsoft.AspNetCore.Mvc.TagHelpers",
    "@Model.Number",
    "@Model.Customer.Name",
    "@Model.Placed.ToString(\"d\", CultureInfo.InvariantCulture)",
    "@(Model.Lines.Count + Model.Extras)",
    "@if (Model.Lines.Count == 0)",
    "{",
    "}",
    "else",
    "{",
    "@foreach (var line in Model.Lines)",
    "{",
    "@line.Product",
    "@line.Quantity",
    "@Prices.Format(line.Total)",
    "}",
    "}",
    "@* The page's helpers: a summary line and the empty check. *@",
    r#"@code {
    // Discounts above this many items, in percent.
    private const int BulkThreshold = 10;
    private static readonly decimal BulkRate = 0.15m;

    /* The label shown under the table. */
    private string Summary(int count, decimal total)
    {
        var tab = "\t";
        if (count >= BulkThreshold && total > 100.0m)
        {
            return $"Bulk order:{tab}{count} items, {BulkRate * 100}% off\n";
        }
        return count == 1 ? "One item" : $"{count} items";
    }

    private bool IsEmpty => Model.Lines is null || Model.Lines.Count == 0;
}"#,
];

const VUE: &[&str] = &[
    "{ done: remaining === 0 }",
    "{{ title.toUpperCase() }}",
    "items.length > 0",
    "{{ remaining }}",
    "{{ items.length }}",
    "{{ percent(remaining) }}",
    "add",
    "draft",
    "draft.length === 0",
    "(item, index) in items",
    "item.id",
    "index === 0",
    "toggle(item)",
    "{ opacity: item.done ? 0.5 : 1 }",
    "{{ item.text }}",
    "item",
    "{ count }",
    "items.length",
    "{{ count }}",
    r#"import { computed, ref } from "vue";
import TodoFooter from "./TodoFooter.vue";

interface Item {
  id: number;
  text: string;
  done: boolean;
}

type Filter = "all" | "open" | "done";

const props = defineProps<{ title: string; filter?: Filter }>();
const emit = defineEmits<{ (event: "changed", count: number): void }>();

const highlightAttr = "data-first";
const draft = ref("");
const items = ref<Item[]>([
  { id: 1, text: "Write the \"hello\" page\n", done: false },
  { id: 2, text: 'Ship it\t✓', done: true },
]);
let nextId = 0x10;

// How many are left to do.
const remaining = computed(() => items.value.filter((item) => !item.done).length);

/* As a whole percentage of the list. */
function percent(left: number): number {
  if (items.value.length === 0) {
    return 0;
  }
  return Math.round((left / items.value.length) * 100.0);
}

function add(): void {
  const text = draft.value.trim();
  if (!text) return;
  items.value.push({ id: nextId++, text, done: false });
  draft.value = "";
  emit("changed", items.value.length);
}

async function toggle(item: Item): Promise<void> {
  item.done = !item.done;
  await Promise.resolve(props.filter ?? "all");
}"#,
    r#"/* Finished items fade out. */
.todo li {
  cursor: pointer;
  padding: 0.25rem 1em;
}

.todo.done h1::after {
  content: " \2714";
  color: #3c9a5f;
}"#,
    "export const unquoted: number = 1;",
    r#".unquoted {
  color: red;
}"#,
];

const SVELTE: &[&str] = &[
    r#"// A to-do list: runes, a typed store and an async loader.
  import { onMount } from 'svelte';
  import type { Snippet } from 'svelte';

  interface Todo {
    id: number;
    title: string;
    done: boolean;
  }

  type Filter = 'all' | 'open' | 'done';

  let { heading = 'Things to do', footer }: { heading?: string; footer?: Snippet } = $props();

  let todos: Todo[] = $state([]);
  let filter: Filter = $state('all');
  let draft = $state('');
  const MAX_TODOS = 0x40;

  /* Derived values recompute when their inputs change. */
  let visible = $derived(
    todos.filter((todo) => filter === 'all' || (filter === 'done') === todo.done),
  );

  function add(title: string): void {
    if (!title.trim() || todos.length >= MAX_TODOS) return;
    todos.push({ id: Date.now(), title: title.trim(), done: false });
    draft = '';
  }

  async function load(url: string): Promise<Todo[]> {
    const response = await fetch(url);
    if (!response.ok) throw new Error(`HTTP ${response.status}\n`);
    return (await response.json()) as Todo[];
  }

  let loading = load('/api/todos?limit=25');

  onMount(() => console.log("mounted, with \"quotes\" and a tab:\t", 1.5e3));"#,
    "{heading}",
    "{#snippet row(todo: Todo, index: number)}",
    "{todo.done}",
    "{todo.done}",
    "{index + 1}",
    "{todo.title}",
    "{/snippet}",
    "{heading}",
    "{(event) => { event.preventDefault(); add(draft); }}",
    "{draft}",
    "{!draft}",
    "{#await loading}",
    "{:then loaded}",
    "{loaded.length}",
    "{todos.length}",
    "{:catch error}",
    "{error.message}",
    "{/await}",
    "{#if visible.length === 0}",
    "{:else if visible.length > 10}",
    "{:else}",
    "{#each visible as todo, index (todo.id)}",
    "{@const label = `#${todo.id}`}",
    "{@render row(todo, index)}",
    "{label}",
    "{label}",
    "{/each}",
    "{/if}",
    "{#key filter}",
    "{filter}",
    "{/key}",
    "{@html '<em>Rendered</em> as HTML'}",
    "{@debug todos, filter}",
    "{#if footer}{@render footer()}{/if}",
    r#"/* Scoped to this component. */
  h1 {
    font-size: 2rem;
    color: #ff3e00;
  }

  li.done span {
    text-decoration: line-through;
    opacity: 0.6;
  }

  .error::before {
    content: "\26A0  ";
  }"#,
    r#".done {
    opacity: 0.5;
  }"#,
];

const ASTRO: &[&str] = &[
    r#"---
// The blog's post list: frontmatter runs on the server, as TypeScript.
import Layout from "../layouts/Layout.astro";
import { getCollection, type CollectionEntry } from "astro:content";

interface Props {
  title: string;
  limit?: number;
}

type Post = CollectionEntry<"blog">;

const { title, limit = 10 } = Astro.props as Props;
const ratio = 0.75;
const banner = 'Tabs\tand "quotes" and a newline\n';

/* Newest first, at most `limit` of them. */
function newest(posts: Post[], count: number): Post[] {
  return posts
    .filter((post) => !post.data.draft)
    .sort((a, b) => b.data.date.valueOf() - a.data.date.valueOf())
    .slice(0, count);
}

const posts = newest(await getCollection("blog"), limit);
const heading = `${title} (${posts.length} of ${0x10})`;
---"#,
    "{title}",
    "{ratio * 100}",
    "{heading}",
    "{[\"intro\", { hidden: posts.length === 0 }]}",
    "{banner}",
    "{posts.map((post) => (",
    "{`/blog/${post.slug}/`}",
    "{post.data.title}",
    "{post.data.date.toISOString()}",
    "{post.data.date.toLocaleDateString(\"en-CA\")}",
    "))}",
    "{posts.length === 0 &&",
    "}",
    r##"// Client-side: Astro bundles this as TypeScript.
  const button = document.querySelector<HTMLButtonElement>("#top");
  let clicks: number = 0;

  function scrollToTop(event: MouseEvent): void {
    clicks += 1;
    window.scrollTo({ top: 0, behavior: "smooth" });
    console.log(`clicked ${clicks} times`, event.type);
  }

  button?.addEventListener("click", scrollToTop);"##,
    r#"/* Scoped to this component. */
  .posts {
    max-width: 42rem;
    margin: 0 auto;
    color: #333;
  }

  .posts h1::after {
    content: "\2014";
  }

  @media (max-width: 600px) {
    .posts {
      padding: 0 1rem;
    }
  }"#,
];
