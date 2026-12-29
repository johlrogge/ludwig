---
status: open
roadmap: reliable
---

# `just verify` can hang on a silent browser, or misreport its failure

Found in review of #57 (components/page/web/verify/verify.ts):

- `Browser.close` and tab commands have no timeout: a browser that keeps the socket open but stops answering hangs the run before the 5s kill.
- A failed profile remove in the outer `finally` replaces the error that was on its way out, so the run fails for the wrong stated reason.
- The kill signals only chromium's main process; on the kill path nothing checks its helpers are gone.

Done when each has a test or a forced run showing the run ends, with the first error, and no chromium left.
