// Following the end of a chat log: at the bottom it keeps the newest message in view; scrolled up
// it stays put. Sending from history and "jump to latest" slide down. Who moved the view is told,
// not guessed from timing: the human's wheel, key or touch going up stops following at once, a
// jump to a message (`goTo`) does too, and where the log puts the view itself is marked (`mark`),
// so its scroll event isn't taken for the human. Kept apart from the component, with no DOM, so it
// can be tested (scripts/follow-test.mjs).

/** Closer than this to the bottom counts as at it. */
export const NEAR = 40;
/** A slide not at the bottom by then has been cut short (the trackpad took over, say). */
export const SLIDE_MS = 1200;

export type Geo = { scrollTop: number; scrollHeight: number; clientHeight: number };
export const atBottom = (g: Geo) => g.scrollHeight - g.scrollTop - g.clientHeight < NEAR;

export class Follow {
  /** Following the end. */
  stick = true;
  /** Sliding down: scroll events on the way are its own. */
  jumping = false;
  private slide = false;
  private followed: number | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private settle: () => void;
  private wait: number;
  /** A press or touch held in the log (dragging the scrollbar, a selection past the edge, a finger). */
  private holding = false;
  /** Where the log last put the view itself: the scroll event that lands there is its own. */
  private marked: number | null = null;

  /** `settle` takes where the view really is, as a scroll by the human would: called when a slide is given up. */
  constructor(settle: () => void, wait = SLIDE_MS) {
    this.settle = settle;
    this.wait = wait;
  }

  /** Sending from the bottom keeps the new message at the bottom in the same frame. */
  sent() {
    this.up = false;
    this.slide = !this.stick;
    this.stick = true;
    this.followed = null;
  }

  /** After a render: where to put the view, if anywhere. Only when the end moved: writing it on
   *  every render fought a slide or the trackpad's momentum at the edge, a small shake. */
  layout(g: Geo): { top: number; smooth: boolean } | null {
    const end = Math.max(0, g.scrollHeight - g.clientHeight);
    let out: { top: number; smooth: boolean } | null = null;
    if (this.stick && this.followed !== end) {
      // Marked sliding only when far from it: a slide of a few pixels may end without a scroll event.
      if (this.slide && end - g.scrollTop > NEAR) this.jump();
      // While sliding, an end that moves (a reply starting) is slid to as well.
      if (Math.abs(end - g.scrollTop) >= 1) out = { top: end, smooth: this.jumping };
      this.slide = false;
    }
    this.followed = end;
    return out;
  }

  /** "Jump to latest". */
  toLatest() {
    this.up = false;
    this.stick = true;
    this.aiming = false;
    this.jump();
  }

  /** Going to a message (from Materials, a thread, a hint): no longer following. Its first scroll
   *  events, still near the bottom, are on the way (not the human back at the end); where it lands
   *  is taken, or, with no scroll at all, after a while where it is. */
  goTo() {
    this.stick = false;
    this.marked = null;
    this.jumping = false;
    this.aiming = true;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      if (!this.aiming) return;
      this.aiming = false;
      this.settle();
    }, this.wait);
  }
  private aiming = false;
  /** Gone up by the human's hand: near the end is no longer at it, until they come down to it.
   *  (Chrome's wheel slides a notch over several scroll events: the first ones, still near the end,
   *  took following back, and the rest were then taken for the browser's own and put back at the
   *  end. A small wheel up snapped back.) */
  private up = false;
  private lastTop = 0;

  /** Whether the view is at the end, to follow it again: near it, unless the human went up and
   *  hasn't come back down. */
  reached(g: Geo): boolean {
    if (this.up && g.scrollTop > this.lastTop + 0.5 && atBottom(g)) this.up = false;
    this.lastTop = g.scrollTop;
    return !this.up && atBottom(g);
  }

  /** The log puts the view at `top` itself (keeping what is read in place, going to a message). */
  mark(top: number) {
    this.marked = top;
  }

  /** The human's own wheel, key or touch; `up`: towards older messages, which stops following at
   *  once (waiting for the scroll event let a reply growing in between pull the view back down). */
  input(up = false) {
    this.end();
    this.aiming = false;
    this.marked = null;
    if (up) (this.stick = false), (this.up = true), (this.lastTop = Infinity);
  }

  /** A press or touch held in the log, or let go. */
  hold(on: boolean) {
    this.holding = on;
    if (on) this.input();
  }

  /** A scroll event. False when the log put it there itself (`mark`). True: the human moved it, take where it is (settle). False: it was ours (a
   *  slide), or the browser's own while following the end: a node above put back, a height that
   *  went and came back in one change, which left the view short of the end it hadn't moved from.
   *  Taken for the human leaving the bottom, that showed "Jump to latest" mid-reply and stopped
   *  following. The end is followed again instead (`layout` puts it there). */
  scrolled(g: Geo): boolean {
    if (this.jumping) {
      if (atBottom(g)) this.end();
      return false;
    }
    if (this.aiming) {
      if (atBottom(g)) return false;
      this.aiming = false;
      clearTimeout(this.timer);
    }
    if (this.marked !== null && Math.abs(g.scrollTop - this.marked) < 1) {
      this.marked = null;
      return false;
    }
    if (this.stick && !atBottom(g) && !this.holding) {
      this.followed = null;
      return false;
    }
    return true;
  }

  dispose() {
    clearTimeout(this.timer);
  }

  private jump() {
    this.jumping = true;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      if (!this.jumping) return;
      this.jumping = false;
      this.settle();
    }, this.wait);
  }

  private end() {
    this.jumping = false;
    clearTimeout(this.timer);
  }
}

/** Each chat's follower, by panel: its composer says when it sends (`sent`), before the message comes back. */
export const following = new Map<string, Follow>();
