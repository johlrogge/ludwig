import assert from "node:assert/strict";
import { type Level, markdown, type Markup } from "../src/markdown.ts";

/**
 * Views written out as HTML, to compare. Text is escaped here, so a `<` in the output is
 * an element and `&lt;` is text.
 */
function show(views: readonly Markup[]): string {
  return views.map((view) => {
    if (typeof view === "string") {
      return view.replaceAll("&", "&amp;").replaceAll("<", "&lt;");
    }
    const attrs = Object.entries(view.attrs)
      .map(([name, value]) => ` ${name}="${value}"`)
      .join("");
    return `<${view.tag}${attrs}>${show(view.children)}</${view.tag}>`;
  }).join("");
}

const md = (text: string, top?: Level) => show(markdown(text, top));

/** Every element in the views, outermost first. */
function elements(views: readonly Markup[]): Exclude<Markup, string>[] {
  return views.flatMap((view) =>
    typeof view === "string" ? [] : [view, ...elements(view.children)]
  );
}

const LINK =
  'target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer"';

Deno.test("paragraphs, and a single line break is one", () => {
  assert.equal(md("one\ntwo\n\nthree"), "<p>one\ntwo</p><p>three</p>");
});

Deno.test("headings start at the level given, h3 unless told", () => {
  assert.equal(
    md("# One\n## Two\n### Three\n#### Four"),
    "<h3>One</h3><h4>Two</h4><h5>Three</h5><h6>Four</h6>",
  );
  assert.equal(
    md("# One\n##### Five\n###### Six"),
    "<h3>One</h3><h6>Five</h6><h6>Six</h6>",
  );
  assert.equal(md("# One\n## Two", 5), "<h5>One</h5><h6>Two</h6>");
  assert.equal(
    md("Title\n=====\n\n## *Two*"),
    "<h3>Title</h3><h4><em>Two</em></h4>",
  );
});

Deno.test("lists, ordered and not, nested, tight and loose", () => {
  assert.equal(
    md("- a\n- b\n  1. c\n  2. d\n- e"),
    "<ul><li>a</li><li>b<ol><li>c</li><li>d</li></ol></li><li>e</li></ul>",
  );
  assert.equal(
    md("1. a\n\n2. **b**"),
    "<ol><li><p>a</p></li><li><p><strong>b</strong></p></li></ol>",
  );
  assert.equal(
    md("- [x] done\n- [ ] not"),
    "<ul><li>[x] done</li><li>[ ] not</li></ul>",
  );
});

Deno.test("code, fenced and inline, is its text as it is", () => {
  assert.equal(
    md("```ts\nconst a = <b>1</b>;\n  *x*\n```"),
    "<pre><code>const a = &lt;b>1&lt;/b>;\n  *x*</code></pre>",
  );
  assert.equal(md("    indented"), "<pre><code>indented</code></pre>");
  assert.equal(
    md("a `<i>*b*</i>` c"),
    "<p>a <code>&lt;i>*b*&lt;/i></code> c</p>",
  );
});

Deno.test("strong and emphasis, inside each other", () => {
  assert.equal(
    md("**a *b* c** _d_ __e__"),
    "<p><strong>a <em>b</em> c</strong> <em>d</em> <strong>e</strong></p>",
  );
});

Deno.test("quotes and rules", () => {
  assert.equal(
    md("> one\n>\n> > two\n\n---\n\nthree"),
    "<blockquote><p>one</p><blockquote><p>two</p></blockquote></blockquote><hr></hr><p>three</p>",
  );
});

Deno.test("a web link opens apart from the page and tells it nothing", () => {
  assert.equal(
    md("[the *docs*](https://example.com/a?b=1#c) and http://example.org"),
    `<p><a href="https://example.com/a?b=1#c" ${LINK}>the <em>docs</em></a> and ` +
      `<a href="http://example.org/" ${LINK}>http://example.org</a></p>`,
  );
});

Deno.test("a link anywhere but the web is only its text", () => {
  for (
    const href of [
      "javascript:alert(1)",
      "JaVaScRiPt:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "vbscript:x",
      "file:///etc/passwd",
      "mailto:a@example.com",
      "/files/1/0",
      "relative/path",
      "",
    ]
  ) {
    assert.equal(md(`[click *me*](${href})`), "<p>click <em>me</em></p>", href);
  }
  assert.equal(md("<javascript:alert(1)>"), "<p>javascript:alert(1)</p>");
  assert.equal(md("[x]: javascript:alert(1)\n\n[go][x]"), "<p>go</p>");
});

Deno.test("an image is its description, and nothing is fetched", () => {
  assert.equal(md("![a *cat*](https://example.com/cat.png)"), "<p>a *cat*</p>");
  assert.equal(md('![a](https://e.example/a.png "title")'), "<p>a</p>");
  assert.equal(
    md('![x](x" onerror="alert(1))'),
    '<p>![x](x" onerror="alert(1))</p>',
  );
});

Deno.test("text shows as written, with numeric references decoded", () => {
  assert.equal(md("AT&T &#169;"), "<p>AT&amp;T ©</p>");
  assert.equal(md("AT&T"), "<p>AT&amp;T</p>");
  assert.equal(
    md("# A&B &#x41;\n\n- a &amp; b &#38; &#0; c"),
    "<h3>A&amp;B A</h3><ul><li>a &amp;amp; b &amp; \uFFFD c</li></ul>",
  );
  assert.equal(
    md("[&#169; & x](https://e.example/) **&#169; &**"),
    `<p><a href="https://e.example/" ${LINK}>© &amp; x</a> ` +
      "<strong>© &amp;</strong></p>",
  );
});

Deno.test("raw HTML is shown as written", () => {
  assert.equal(
    md("<script>alert(1)</script>"),
    '<p class="raw">&lt;script>alert(1)&lt;/script></p>',
  );
  assert.equal(
    md("a <img src=x onerror=alert(1)> b <b>c</b>"),
    "<p>a &lt;img src=x onerror=alert(1)> b &lt;b>c&lt;/b></p>",
  );
  assert.equal(
    md("<div>\n*x*\n</div>"),
    '<p class="raw">&lt;div>\n*x*\n&lt;/div></p>',
  );
});

Deno.test("tables and strikethrough are their text as written", () => {
  assert.equal(
    md("| a | b |\n|---|---|\n| 1 | 2 |"),
    '<p class="raw">| a | b |\n|---|---|\n| 1 | 2 |</p>',
  );
  assert.equal(md("a ~~b~~ c"), "<p>a ~~b~~ c</p>");
});

Deno.test("unclosed markers stay as they were typed", () => {
  assert.equal(md("**a *b `c [d](e"), "<p>**a *b `c [d](e</p>");
  assert.equal(md("```\nnever closed"), "<pre><code>never closed</code></pre>");
});

Deno.test("deep nesting renders, and past a depth as text, without throwing", () => {
  for (
    const text of [
      ">".repeat(10_000) + " deep",
      Array.from({ length: 250 }, (_, i) => "  ".repeat(i) + "- x").join("\n"),
      "*_".repeat(5000) + "x" + "_*".repeat(5000),
      "[".repeat(5000) + "x" + "](http://a)".repeat(5000),
    ]
  ) {
    const views = markdown(text);
    assert.ok(views.length > 0);
    let depth = 0;
    const deepest = (vs: readonly Markup[], d: number): void =>
      vs.forEach((v) => {
        if (typeof v === "string") return;
        depth = Math.max(depth, d);
        deepest(v.children, d + 1);
      });
    deepest(views, 1);
    assert.ok(depth <= 30, `${depth} deep`);
  }
});

Deno.test("a 64 KiB text of everything at once renders safely", () => {
  const piece =
    "# h\n\n**b** *i* `c` [l](javascript:x) [w](https://w.example/) ![i](https://i.example/i.png)\n\n" +
    "<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n> q\n\n- l\n  - m\n\n```\nc\n```\n\n| t |\n|---|\n";
  const text = piece.repeat(Math.ceil(65_536 / piece.length)).slice(0, 65_536);
  const all = elements(markdown(text));
  const tags = new Set(all.map(({ tag }) => tag));
  const allowed = [
    "p",
    "h3",
    "strong",
    "em",
    "code",
    "pre",
    "a",
    "blockquote",
    "ul",
    "li",
  ];
  assert.deepEqual([...tags].filter((tag) => !allowed.includes(tag)), []);
  for (const { tag, attrs } of all) {
    if (tag === "a") assert.equal(attrs.href, "https://w.example/");
    else assert.ok(Object.keys(attrs).every((name) => name === "class"));
  }
});

Deno.test("the page imports only marked's lexer, and makes no HTML", async () => {
  const src = new URL("../src/", import.meta.url);
  const vendored = /["']\.\/vendor\//;
  for await (const { name, isFile } of Deno.readDir(src)) {
    if (!isFile || !name.endsWith(".ts")) continue;
    const code = await Deno.readTextFile(new URL(name, src));
    assert.doesNotMatch(
      code,
      /innerHTML|outerHTML|insertAdjacentHTML|DOMParser|document\.write|createContextualFragment/,
      name,
    );
    assert.doesNotMatch(code, /import\s*\(/, name);
    const imports = [
      ...code.matchAll(/import\s*([^;]*?)\s*from\s*(["'][^"']*["'])/g),
    ]
      .filter(([, , from]) => vendored.test(from!));
    if (name !== "markdown.ts") {
      assert.deepEqual(imports, [], `${name} imports from vendor/`);
      continue;
    }
    assert.equal(imports.length, 1);
    const [, what, from] = imports[0]!;
    assert.equal(from, '"./vendor/marked.esm.js"');
    const names = what!.replace(/^\{|\}$/g, "").split(",").map((n) => n.trim())
      .filter((n) => n !== "");
    assert.deepEqual(names, [
      "getDefaults",
      "Lexer",
      "type Token",
      "type Tokens",
    ]);
  }
});
