---
status: done
---

# Render markdown on the page

Joakim, 2026-12-22 (question 167): "markdown rendering will be the next big improvement". Issue bodies (#27), questions, messages and attached documents are markdown; the page shows them as plain text.

Done when they render as markdown: headings, lists, emphasis, code, links. Safe by construction: built as utsikt views from a parsed tree, never as HTML strings; links only http(s), opened in a new tab without referrer; images not loaded from the network. Joakim, question 173: use an existing TypeScript markdown parser, owned by Ludwig, not part of utsikt; utsikt provides what Ludwig needs to render the parsed result.

Plan: Ludwig uses `marked`'s lexer only (one ES module, no dependencies, typed tokens), never its HTML output; the file is vendored at a pinned version with its checksum checked by a `just` recipe, since the page is compiled by esbuild without bundling. Ludwig turns the tokens into utsikt views. utsikt adds the tags that needs: h3–h6, ol, pre, code, em, strong, blockquote, hr, and `rel`/`referrerpolicy` on `a`.
