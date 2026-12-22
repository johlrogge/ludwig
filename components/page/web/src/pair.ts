import { start } from "./app.js";
import { reporter } from "./failure.js";
import { init, runner, update, view } from "./pairing.js";
import { renderer } from "./reconcile.js";

const root = document.getElementById("app")!;
const failed = document.getElementById("failed")!;

start({ init: init(location.hash), update, view }, {
  mount: (dispatch) => {
    const render = renderer(root, document, dispatch);
    return ({ title, body }) => {
      document.title = title;
      render(body);
    };
  },
  run: runner({
    fetch: (url, init) => fetch(url, init),
    enter: () => location.assign("/"),
  }),
  schedule: (draw) => queueMicrotask(draw),
  report: reporter(failed, console.error),
});
