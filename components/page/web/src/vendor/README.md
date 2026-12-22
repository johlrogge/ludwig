# Vendored

- `marked.esm.js`, `marked.d.ts`: [marked](https://github.com/markedjs/marked) 18.4.4, the
  ES module build and its types from the npm tarball, unchanged. MIT licence, in `LICENSE`.

The page uses only its lexer, for tokens that `markdown.ts` turns into views; never its HTML
output. A test in `tests/markdown_test.ts` holds the page's source to that.

`just check` compares each file with the sha256 pinned in the `justfile`, so none is ever
edited here. To update: set `marked_version` and `marked_integrity` in the `justfile` (the
`dist.integrity` of `https://registry.npmjs.org/marked/<version>`), run `just vendor-marked`,
which checks the tarball against it, and pin the sums it prints as `marked_sha256`. Then read
marked's release notes for changes to the tokens, and update this file.
