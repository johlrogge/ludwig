// What `just verify` measures in the browser. `faults` runs in the page, as its source:
// it may use nothing from outside itself.

export interface Fault {
  /** The element, as a CSS path from the body; empty for the document. */
  readonly path: string;
  readonly what: string;
}

/**
 * The document if it scrolls sideways, and every element that sticks out of its parent
 * on the left or the right where the parent neither scrolls nor clips. Elements placed
 * absolutely or fixed are out of the flow, and left out.
 */
export function faults(): Fault[] {
  const found: Fault[] = [];
  const root = document.documentElement;
  if (root.scrollWidth > root.clientWidth) {
    found.push({
      path: "",
      what:
        `the document scrolls sideways: ${root.scrollWidth}px wide in a ${root.clientWidth}px window`,
    });
  }
  const name = (el: Element): string =>
    el.localName + (el.id ? `#${el.id}` : "") +
    [...el.classList].map((c) => `.${c}`).join("");
  const path = (el: Element): string => {
    const names: string[] = [];
    for (
      let at: Element | null = el;
      at && at !== document.body;
      at = at.parentElement
    ) {
      names.unshift(name(at));
    }
    return names.join(" > ");
  };
  const px = (n: number) => `${Math.round(n)}px`;
  const depth = (el: Element): number => {
    let n = 0;
    for (let at = el.parentElement; at; at = at.parentElement) n++;
    return n;
  };
  /** Its least width, as when it is laid out at its min-content width. */
  const least = (el: HTMLElement): number => {
    const width = el.style.width;
    el.style.width = "min-content";
    const least = el.getBoundingClientRect().width;
    el.style.width = width;
    return least;
  };
  /** The deepest element inside that can't be narrower than the column: the cause. */
  const widener = (el: Element, column: number): string => {
    let deepest: Element | null = null;
    for (const inner of el.querySelectorAll<HTMLElement>("*")) {
      if (getComputedStyle(inner).display === "inline") continue;
      if (least(inner) <= column + 0.5) continue;
      if (deepest === null || depth(inner) > depth(deepest)) deepest = inner;
    }
    return deepest === null ? "" : `; too wide for it: ${path(deepest)}`;
  };
  for (const el of document.body.querySelectorAll("*")) {
    const parent = el.parentElement!;
    if (getComputedStyle(parent).overflowX !== "visible") continue;
    const { position } = getComputedStyle(el);
    if (position === "absolute" || position === "fixed") continue;
    const box = el.getBoundingClientRect();
    if (box.width === 0 && box.height === 0) continue;
    const column = parent.getBoundingClientRect();
    const right = box.right - column.right;
    const left = column.left - box.left;
    if (right > 0.5 || left > 0.5) {
      found.push({
        path: path(el),
        what: `${px(box.width)} wide in a ${px(column.width)} ${name(parent)}` +
          (right > 0.5 ? `, ${px(right)} out on the right` : "") +
          (left > 0.5 ? `, ${px(left)} out on the left` : "") +
          widener(el, column.width),
      });
    }
  }
  return found;
}
