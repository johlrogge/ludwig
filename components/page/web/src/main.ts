import { start } from "./app.js";
import { runner, save, saved } from "./effects.js";
import { reporter } from "./failure.js";
import { page } from "./page.js";
import { renderer } from "./reconcile.js";
import { initWith, update } from "./state.js";
import { stored } from "./theme.js";

const root = document.getElementById("app")!;
const failed = document.getElementById("failed")!;
/** This page's version, which the daemon that served it put in. */
const version = document
  .querySelector<HTMLMetaElement>('meta[name="ludwig-version"]')!.content;
const store = () => sessionStorage;
const preferences = () => localStorage;

start({
  init: initWith(version, saved(store), stored(preferences)),
  update,
  view: page,
}, {
  mount: (dispatch) => {
    const render = renderer(root, document, dispatch);
    return ({ title, body }) => {
      document.title = title;
      render(body);
    };
  },
  run: runner({
    fetch: (url, init) => fetch(url, init),
    openEvents: (url) => new EventSource(url),
    later: (run, delayMs) => setTimeout(run, delayMs),
    reload: (drafts) => {
      save(store, drafts);
      location.reload();
    },
    unpaired: () => location.assign("/pair"),
    preferences,
    root: document.documentElement,
  }),
  // Not requestAnimationFrame: it stops in a background tab, where the title has to
  // keep showing how much is waiting.
  schedule: (draw) => queueMicrotask(draw),
  report: reporter(failed, console.error),
});
