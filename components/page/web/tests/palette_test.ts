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

/** The custom properties set in the block that starts at `from`, up to its first `}`. */
function properties(from: number): Map<string, string> {
  const block = css.slice(from, css.indexOf("}", from));
  const found = block.matchAll(/(--[\w-]+):\s*(#[0-9a-f]{6});/g);
  return new Map([...found].map(([, name, value]) => [name!, value!]));
}

const THEMES = {
  light: properties(css.indexOf(":root {")),
  dark: properties(
    css.indexOf(":root {", css.indexOf("prefers-color-scheme: dark")),
  ),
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
