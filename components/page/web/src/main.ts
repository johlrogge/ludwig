import { start } from "./app.js";
import { runner, save, saved } from "./effects.js";
import { page } from "./page.js";
import { renderer } from "./reconcile.js";
import { initWith, update } from "./state.js";

const root = document.getElementById("app")!;

start({ init: initWith(saved(sessionStorage)), update, view: page }, {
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
      save(sessionStorage, drafts);
      location.reload();
    },
  }),
  // Not requestAnimationFrame: it stops in a background tab, where the title has to
  // keep showing how much is waiting.
  schedule: (draw) => queueMicrotask(draw),
});
