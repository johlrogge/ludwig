// `just verify`: renders the page from the sample in a headless browser, at each width,
// writes a screenshot of each, and fails when an element sticks out of the box it is in
// or the document scrolls sideways. Run from the web directory, with the output
// directory as the argument.

import { Cdp } from "./cdp.ts";
import { type Fault, faults } from "./layout.ts";

const WIDTHS = [400, 1400];
const HEIGHT = 900;

const dir = Deno.args[0];
if (dir === undefined) throw new Error("usage: verify.ts <output directory>");
const out = await Deno.realPath(
  await Deno.mkdir(dir, { recursive: true }).then(() => dir),
);
const site = `${out}/site`;
await Deno.mkdir(site, { recursive: true });
await build(site);

// The browser's profile, under the output: wiped before each run, so that none is left
// behind, even by a run that was killed.
const profile = `${out}/profile`;
await Deno.remove(profile, { recursive: true }).catch((error) => {
  if (!(error instanceof Deno.errors.NotFound)) throw error;
});
await Deno.mkdir(profile);
const browser = new Deno.Command("chromium", {
  args: [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-gpu",
    "--disable-breakpad",
    "--disable-crash-reporter",
    "--disable-component-update",
    "--disable-background-networking",
    "--hide-scrollbars",
    "about:blank",
  ],
  stdin: "null",
  stdout: "null",
  stderr: "piped",
}).spawn();

let failed = false;
try {
  const cdp = await Cdp.connect(await devtoolsUrl(browser.stderr));
  try {
    const { targetId } = await cdp.send("Target.createTarget", {
      url: "about:blank",
    });
    const { sessionId } = await cdp.send("Target.attachToTarget", {
      targetId,
      flatten: true,
    }) as { sessionId: string };
    const tab = (method: string, params: object = {}) =>
      cdp.send(method, params, sessionId);
    const url = new URL(`file://${site}/index.html`).href;
    for (const width of WIDTHS) {
      await tab("Emulation.setDeviceMetricsOverride", {
        width,
        height: HEIGHT,
        deviceScaleFactor: 1,
        mobile: width < 600,
      });
      await tab("Page.navigate", { url });
      await rendered(tab);
      const found: Fault[] = await evaluate(tab, `(${faults})()`);
      const shot = `${out}/page-${width}.png`;
      await screenshot(tab, shot);
      console.log(`verify: ${width}px: ${shot}`);
      for (const fault of found) console.log(`  ${describe(fault)}`);
      failed ||= found.length > 0;
    }
  } finally {
    await cdp.send("Browser.close").catch(() => {});
    cdp.close();
  }
} finally {
  await closed(browser);
  await removed(profile);
}
if (failed) {
  console.error("verify: layout faults; see above");
  Deno.exit(1);
}
console.log("verify: no layout faults");

/** Waits for the browser to exit, as Browser.close asks; kills it if it takes long. */
async function closed(browser: Deno.ChildProcess): Promise<void> {
  const timeout = setTimeout(() => {
    try {
      browser.kill("SIGKILL");
    } catch {
      // It has exited already.
    }
  }, 5_000);
  await browser.status;
  clearTimeout(timeout);
}

/**
 * Removes the profile. The browser's helpers can still be writing to it for a moment
 * after the browser has exited, so it tries again for a while before it gives up.
 */
async function removed(dir: string): Promise<void> {
  for (let tries = 1;; tries++) {
    try {
      return await Deno.remove(dir, { recursive: true });
    } catch (error) {
      if (tries === 50) throw error;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  }
}

function describe({ path, what }: Fault): string {
  return path === "" ? what : `${path}: ${what}`;
}

/** The page's scripts as one, the page's style, and a page that loads them. */
async function build(dir: string): Promise<void> {
  const esbuild = await new Deno.Command("esbuild", {
    args: [
      "verify/page.ts",
      "--bundle",
      "--format=iife",
      "--target=es2022",
      "--charset=utf8",
      "--log-level=warning",
      `--outfile=${dir}/page.js`,
    ],
  }).output();
  if (!esbuild.success) {
    throw new Error(
      `esbuild failed:\n${new TextDecoder().decode(esbuild.stderr)}`,
    );
  }
  await Deno.copyFile("src/style.css", `${dir}/style.css`);
  const index = await Deno.readTextFile("src/index.html");
  await Deno.writeTextFile(
    `${dir}/index.html`,
    index
      .replace('href="/style.css"', 'href="style.css"')
      .replace(
        '<script type="module" src="/main.js"></script>',
        '<script defer src="page.js"></script>',
      ),
  );
}

/** The browser's DevTools address, from the line it prints when it listens. */
async function devtoolsUrl(
  stderr: ReadableStream<Uint8Array<ArrayBuffer>>,
): Promise<string> {
  const lines = stderr.pipeThrough(new TextDecoderStream()).getReader();
  let seen = "";
  const timeout = setTimeout(() => lines.cancel(), 20_000);
  try {
    while (true) {
      const { value, done } = await lines.read();
      if (done) throw new Error(`chromium did not start:\n${seen}`);
      seen += value;
      const found = seen.match(/DevTools listening on (ws:\/\/\S+)/);
      if (found?.[1] !== undefined) {
        // Keep reading, so that the browser never blocks on a full pipe.
        (async () => {
          while (!(await lines.read().catch(() => ({ done: true }))).done) {
            // Its later output is not needed.
          }
        })();
        return found[1];
      }
    }
  } finally {
    clearTimeout(timeout);
  }
}

type Send = (
  method: string,
  params?: object,
) => Promise<Record<string, unknown>>;

async function evaluate<T>(tab: Send, expression: string): Promise<T> {
  const { result, exceptionDetails } = await tab("Runtime.evaluate", {
    expression,
    returnByValue: true,
  }) as { result: { value: T }; exceptionDetails?: unknown };
  if (exceptionDetails !== undefined) {
    throw new Error(`in the page: ${JSON.stringify(exceptionDetails)}`);
  }
  return result.value;
}

/** Waits until the page has drawn the sample. */
async function rendered(tab: Send): Promise<void> {
  for (let i = 0; i < 100; i++) {
    const done = await evaluate<boolean>(
      tab,
      'document.readyState === "complete" && document.documentElement.dataset.rendered === "yes"',
    );
    if (done) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  const failed = await evaluate<string>(
    tab,
    'document.getElementById("failed")?.textContent ?? ""',
  );
  throw new Error(`the page did not render ${failed}`);
}

/** The whole page, not only what fits in the window. */
async function screenshot(tab: Send, file: string): Promise<void> {
  const { cssContentSize } = await tab("Page.getLayoutMetrics") as {
    cssContentSize: { width: number; height: number };
  };
  const { data } = await tab("Page.captureScreenshot", {
    format: "png",
    captureBeyondViewport: true,
    clip: {
      x: 0,
      y: 0,
      width: cssContentSize.width,
      height: cssContentSize.height,
      scale: 1,
    },
  }) as { data: string };
  await Deno.writeFile(
    file,
    Uint8Array.from(atob(data), (c) => c.charCodeAt(0)),
  );
}
