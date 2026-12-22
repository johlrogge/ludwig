// Markdown as views. marked's lexer gives the tokens, and each one becomes a view; its HTML
// output is never used. Text is only ever a string child, so nothing in it is markup, and
// only http(s) links are links. What isn't supported shows as the text it was written as.

// @ts-types="./vendor/marked.d.ts"
import {
  getDefaults,
  Lexer,
  type Token,
  type Tokens,
} from "./vendor/marked.esm.js";
import { type View, viewsOf } from "./view.js";

/** Views without events, which fit in a view of any action. */
export type Markup = View<never>;

/** The level that a heading with one `#` gets; the page's own headings are above it. */
export type Level = 3 | 4 | 5 | 6;

const h = viewsOf<never>();

const HEADINGS = ["h3", "h4", "h5", "h6"] as const;

/** Elements inside each other this deep, about; what is deeper shows as its text. */
const MAX_DEPTH = 24;

/** A single line break is one, as people write in messages. */
const OPTIONS = { ...getDefaults(), breaks: true };

/** The blocks of a markdown text, with `#` as `h<top>`. Never throws. */
export function markdown(text: string, top: Level = 3): Markup[] {
  try {
    return blocks(Lexer.lex(text, OPTIONS), { top, depth: 0 });
  } catch {
    // The lexer gives up on input that it can't take, such as nesting past its stack.
    return [raw(text)];
  }
}

interface Context {
  readonly top: Level;
  /** How many elements this is inside of. */
  readonly depth: number;
}

function blocks(tokens: readonly Token[], context: Context): Markup[] {
  return tokens.flatMap((token) => block(token, context));
}

function block(token: Token, context: Context): Markup[] {
  if (context.depth >= MAX_DEPTH) return [raw(token.raw)];
  const inner = { ...context, depth: context.depth + 1 };
  const t = token as Tokens.Generic;
  switch (token.type) {
    case "space":
    case "def":
      return [];
    case "paragraph":
      return [h("p", {}, inline(children(t), inner))];
    case "heading":
      return [h(heading(context.top, t.depth), {}, inline(children(t), inner))];
    case "code":
      return [h("pre", {}, h("code", {}, t.text))];
    case "blockquote":
      return [h("blockquote", {}, blocks(children(t), inner))];
    case "list":
      return [
        h(
          t.ordered ? "ol" : "ul",
          {},
          (t.items as Tokens.ListItem[]).map((item) =>
            h(
              "li",
              {},
              blocks(item.tokens, { ...inner, depth: inner.depth + 1 }),
            )
          ),
        ),
      ];
    case "checkbox":
      return [t.checked ? "[x] " : "[ ] "];
    case "hr":
      return [h("hr", {})];
    // Text in a list item that isn't a paragraph of its own.
    case "text":
      return t.tokens ? inline(t.tokens, context) : [t.text];
    // Raw HTML, tables, and what isn't known: shown as written.
    default:
      return [raw(token.raw)];
  }
}

function inline(tokens: readonly Token[], context: Context): Markup[] {
  return tokens.flatMap((token) => span(token, context));
}

function span(token: Token, context: Context): Markup[] {
  if (context.depth >= MAX_DEPTH) return [token.raw];
  const inner = { ...context, depth: context.depth + 1 };
  const t = token as Tokens.Generic;
  switch (token.type) {
    case "text":
      return t.tokens ? inline(t.tokens, context) : [asWritten(t)];
    case "escape":
      return [t.text];
    case "strong":
      return [h("strong", {}, inline(children(t), inner))];
    case "em":
      return [h("em", {}, inline(children(t), inner))];
    case "codespan":
      return [h("code", {}, t.text)];
    case "br":
      return ["\n"];
    case "link":
      return link(t.href, inline(children(t), inner));
    // Nothing is fetched: an image is its description.
    case "image":
      return [t.text];
    // Raw HTML, strikethrough, and what isn't known: shown as written.
    default:
      return [token.raw];
  }
}

/** Only to a web page, opened apart from this one and told nothing; else just its text. */
function link(href: string, text: Markup[]): Markup[] {
  const url = webUrl(href);
  return url === null ? text : [
    h("a", {
      href: url,
      target: "_blank",
      rel: "noopener noreferrer",
      referrerpolicy: "no-referrer",
    }, text),
  ];
}

function webUrl(href: string): string | null {
  try {
    const url = new URL(href);
    return url.protocol === "http:" || url.protocol === "https:"
      ? url.href
      : null;
  } catch {
    return null;
  }
}

/**
 * The text of an inline text token as it was written. Where text has a numeric character
 * reference, marked decodes it and also turns each other `&` into `&amp;`, for HTML; here
 * text is never HTML, so only the references are decoded, from what was written.
 */
function asWritten(token: Tokens.Generic): string {
  return token.escaped === false
    ? token.raw.replace(NUMERIC_REFERENCE, character)
    : token.text;
}

const NUMERIC_REFERENCE = /&#(?:(\d{1,7})|[Xx]([A-Fa-f0-9]{1,6}));/g;

/** As marked decodes a reference: what isn't a character is U+FFFD. */
function character(_: string, decimal?: string, hex?: string): string {
  const code = decimal === undefined
    ? Number.parseInt(hex!, 16)
    : Number.parseInt(decimal, 10);
  const isCharacter = code > 0 && code <= 0x10ffff &&
    !(code >= 0xd800 && code <= 0xdfff);
  return isCharacter ? String.fromCodePoint(code) : "\uFFFD";
}

function heading(top: Level, depth: number): (typeof HEADINGS)[number] {
  const index = Math.min(top - 3 + depth - 1, HEADINGS.length - 1);
  return HEADINGS[Math.max(index, 0)]!;
}

function children(token: Tokens.Generic): Token[] {
  return token.tokens ?? [];
}

function raw(text: string): Markup {
  return h("p", { class: "raw" }, text.replace(/\n+$/, ""));
}
