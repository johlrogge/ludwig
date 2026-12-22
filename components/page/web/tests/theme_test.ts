import assert from "node:assert/strict";
import { runner } from "../src/effects.ts";
import { type Effect, update } from "../src/state.ts";
import {
  apply,
  keep,
  stored,
  type Theme,
  THEME_KEY,
  THEMES,
  type ThemeStore,
} from "../src/theme.ts";
import { FakeDocument } from "./dom.ts";
import { init } from "./sample.ts";

const html = () => new FakeDocument().createElement("html");

const unused = () => assert.fail("not expected");

/** A store in memory, like `localStorage`. */
function memory(entries: Record<string, string> = {}) {
  const kept = new Map(Object.entries(entries));
  const store: ThemeStore = {
    getItem: (key) => kept.get(key) ?? null,
    setItem: (key, value) => void kept.set(key, value),
    removeItem: (key) => void kept.delete(key),
  };
  return { kept, store: () => store };
}

const refusing = (): ThemeStore => {
  throw new DOMException("The operation is insecure.", "SecurityError");
};

/** What `<html>` has for `data-theme` once the theme is applied. */
function attributeFor(theme: Theme, before: string | null = "dark") {
  const root = html();
  if (before !== null) root.setAttribute("data-theme", before);
  apply(root, theme);
  return root.getAttribute("data-theme");
}

Deno.test("a theme is shown as an attribute on <html>; auto as none, for the device's own", () => {
  assert.deepEqual(THEMES.map((theme) => attributeFor(theme)), [
    null,
    "light",
    "dark",
  ]);
  assert.equal(attributeFor("light", null), "light");
});

Deno.test("each theme that is kept is what is read back; auto keeps nothing", () => {
  for (const theme of THEMES) {
    const { kept, store } = memory({ [THEME_KEY]: "dark" });
    keep(store, theme);
    assert.equal(stored(store), theme);
    assert.equal(kept.has(THEME_KEY), theme !== "auto");
  }
});

Deno.test("nothing kept, something else kept, or no store at all is auto", () => {
  assert.equal(stored(memory().store), "auto");
  assert.equal(stored(memory({ [THEME_KEY]: "sepia" }).store), "auto");
  assert.equal(stored(refusing), "auto");
  keep(refusing, "dark");
});

Deno.test("choosing a theme shows it and keeps it, once", () => {
  assert.equal(init.state.theme, "auto");
  const dark = update(init.state, { type: "theme", theme: "dark" });
  assert.equal(dark.state.theme, "dark");
  assert.deepEqual(dark.effects, [{ type: "theme", theme: "dark" }]);
  assert.deepEqual(
    update(dark.state, { type: "theme", theme: "dark" }).effects,
    [],
  );
  const auto = update(dark.state, { type: "theme", theme: "auto" });
  assert.equal(auto.state.theme, "auto");
  assert.deepEqual(auto.effects, [{ type: "theme", theme: "auto" }]);
});

Deno.test("the theme effect sets the attribute and keeps the choice in the browser", () => {
  const root = html();
  const { kept, store } = memory();
  const run = runner({
    fetch: unused,
    openEvents: unused,
    later: unused,
    reload: unused,
    unpaired: unused,
    preferences: store,
    root,
  });
  const theme = (theme: Theme): Effect => ({ type: "theme", theme });
  run(theme("light"), unused);
  assert.equal(root.getAttribute("data-theme"), "light");
  assert.equal(kept.get(THEME_KEY), "light");
  run(theme("auto"), unused);
  assert.equal(root.getAttribute("data-theme"), null);
  assert.equal(kept.has(THEME_KEY), false);
});

/** The inline script in a page's head, which runs before anything is drawn. */
function earlyScript(file: string): string {
  const html = Deno.readTextFileSync(
    new URL(`../src/${file}`, import.meta.url),
  );
  const found = html.match(/<script>([\s\S]*?)<\/script>/);
  assert.ok(found, `${file} has no inline script`);
  assert.ok(
    html.indexOf(found[0]) < html.indexOf('rel="stylesheet"'),
    `${file} applies the theme after the stylesheet`,
  );
  return found[1]!;
}

Deno.test("both pages apply the kept theme before the first paint, as the page does", () => {
  for (const file of ["index.html", "pair.html"]) {
    const early = new Function("localStorage", "document", earlyScript(file));
    const cases: [string, () => ThemeStore][] = [
      ...["light", "dark", "auto", "sepia"].map((
        value,
      ): [string, () => ThemeStore] => [
        value,
        memory({ [THEME_KEY]: value }).store,
      ]),
      ["nothing", memory().store],
      ["refusing", refusing],
    ];
    for (const [name, store] of cases) {
      const root = html();
      const storage = new Proxy({}, {
        get: (_, key) => {
          const target = store();
          return target[key as keyof ThemeStore].bind(target);
        },
      });
      early(storage, { documentElement: root });
      assert.equal(
        root.getAttribute("data-theme"),
        attributeFor(stored(store), null),
        `${file}, ${name}`,
      );
    }
  }
});
