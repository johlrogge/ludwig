import assert from "node:assert/strict";
import type { Color } from "../src/api.ts";

const css = Deno.readTextFileSync(new URL("../src/style.css", import.meta.url));

/** Every color of the palette, as `api.ts` has it: the type checker sees that none is missing. */
const EVERY: Readonly<Record<Color, true>> = {
  red: true,
  blue: true,
  green: true,
  orange: true,
  violet: true,
  teal: true,
  pink: true,
  olive: true,
  sky: true,
  amber: true,
};
const PALETTE = Object.keys(EVERY) as Color[];

/** The colors at the top, each `light-dark(<light>, <dark>)`. */
const ROOT = css.slice(css.indexOf(":root {"), css.indexOf("}"));
const COLORS = [
  ...ROOT.matchAll(
    /(--[\w-]+):\s*light-dark\((#[0-9a-f]{6}), (#[0-9a-f]{6})\);/g,
  ),
];

const THEMES = {
  light: new Map(COLORS.map(([, name, light]) => [name!, light!])),
  dark: new Map(COLORS.map(([, name, , dark]) => [name!, dark!])),
};

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((at) => {
    const c = parseInt(hex.slice(at, at + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x! + 0.05) / (y! + 0.05);
}

Deno.test("each color of the palette reads as text on every background, in both themes", () => {
  for (const [theme, set] of Object.entries(THEMES)) {
    for (const color of PALETTE) {
      const shade = set.get(`--repo-${color}`);
      assert.ok(shade, `${theme} has no --repo-${color}`);
      for (const background of ["--bg", "--field", "--ask-bg"]) {
        const ratio = contrast(shade, set.get(background)!);
        assert.ok(
          ratio >= 4.5,
          `${theme} ${color} on ${background}: ${ratio.toFixed(2)}`,
        );
      }
    }
  }
});

Deno.test("each color of the palette, and the neutral one, has its class", () => {
  for (const color of [...PALETTE, "none"]) {
    assert.match(css, new RegExp(`\\.color-${color} \\{\\n  --repo: `), color);
  }
});

Deno.test("every color is set once at the top, for both themes", () => {
  const set = [...ROOT.matchAll(/^\s*--[\w-]+:/gm)];
  assert.equal(COLORS.length, set.length, "a color without both themes");
  const elsewhere = css.replace(ROOT, "").match(
    /#[0-9a-f]{3,8}\b|\b(rgba?|hsla?|light-dark)\(/gi,
  );
  assert.equal(elsewhere, null, "a color outside the palette at the top");
  assert.equal(css.match(/prefers-color-scheme/g), null);
});

Deno.test("what waits for the operator reads as text on what it stands on", () => {
  for (const [theme, set] of Object.entries(THEMES)) {
    for (const background of ["--bg", "--field", "--ask-bg"]) {
      const ratio = contrast(set.get("--ask-ink")!, set.get(background)!);
      assert.ok(ratio >= 4.5, `${theme} on ${background}: ${ratio.toFixed(2)}`);
    }
  }
});
