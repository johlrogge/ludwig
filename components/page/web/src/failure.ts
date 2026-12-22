// What the page does with an error that utsikt caught: it logs it, and says so in a
// line of its own, outside what the view draws, so that the line shows even when
// the view is what throws.

export const FAILED =
  "Something on this page failed; it shows what it last could. Reload to try again.";

/** The line that says so: an element that the view doesn't draw. */
export interface FailureLine {
  textContent: string | null;
  hidden: boolean;
}

/** The host's `report`. It must not throw itself, so it only logs and sets text. */
export function reporter(
  line: FailureLine,
  log: (error: unknown) => void,
): (error: unknown) => void {
  return (error) => {
    log(error);
    line.textContent = FAILED;
    line.hidden = false;
  };
}
