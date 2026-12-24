// When the WebView is asked to free what the page is done with (pageMemory.ts): apart, to be tested.

const EVERY = 120_000;
/** With no quiet moment (agents writing without a pause), after this long all the same. */
const AT_MOST = 300_000;
/** Nothing typed, clicked or scrolled for this long: a pause of some tens of ms isn't felt. */
const QUIET = 2_500;

/** Whether to ask now. `last`, `touched`: ms since it was asked, and since the human did something. */
export const due = (changed: boolean, last: number, touched: number, writing: boolean) =>
  changed && touched >= QUIET && last >= (writing ? AT_MOST : EVERY);
