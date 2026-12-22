// The page's colors, as this browser was told to show them: the device's own choice, or
// always light, or always dark. Kept in the browser, never on the daemon. The inline
// script at the top of `index.html` and `pair.html` does what `stored` and `apply` do
// before the page is first drawn; `theme_test.ts` holds them to the same.

export type Theme = "auto" | "light" | "dark";

/** In the order the switch shows them. */
export const THEMES: readonly Theme[] = ["auto", "light", "dark"];

export const THEME_KEY = "ludwig.theme";

/** The part of `localStorage` in use. */
export interface ThemeStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

/** The part of `<html>` in use. */
export interface ThemeRoot {
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
}

const isTheme = (value: string | null): value is Theme =>
  THEMES.some((theme) => theme === value);

/**
 * What this browser keeps; anything else, a store that throws included, is "auto". The
 * store is a getter, since a browser that keeps none throws already for `localStorage`.
 */
export function stored(store: () => ThemeStore): Theme {
  try {
    const value = store().getItem(THEME_KEY);
    return isTheme(value) ? value : "auto";
  } catch {
    return "auto";
  }
}

/** Keeps the choice if the store lets it; a store that is off or full only forgets it. */
export function keep(store: () => ThemeStore, theme: Theme): void {
  try {
    if (theme === "auto") store().removeItem(THEME_KEY);
    else store().setItem(THEME_KEY, theme);
  } catch {
    // Shown until the page is loaded again; the page itself matters more.
  }
}

/** `data-theme` on `<html>`, which `style.css` reads; none follows the device. */
export function apply(root: ThemeRoot, theme: Theme): void {
  if (theme === "auto") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", theme);
}
