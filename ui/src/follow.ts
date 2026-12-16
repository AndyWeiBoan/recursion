// Following the end of a chat log: at the bottom it keeps the newest message in view; scrolled up
// it stays put. Sending from history and "jump to latest" slide down. While
// it slides, its own scroll events aren't the human leaving the bottom. Kept apart from the
// component, with no DOM, so it can be tested (scripts/follow-test.mjs).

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

  /** `settle` takes where the view really is, as a scroll by the human would: called when a slide is given up. */
  constructor(settle: () => void, wait = SLIDE_MS) {
    this.settle = settle;
    this.wait = wait;
  }

  /** Sending from the bottom keeps the new message at the bottom in the same frame. */
  sent() {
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
    this.stick = true;
    this.jump();
  }

  /** The human's own wheel or touch: whatever slide was going on is theirs now. */
  input() {
    this.jumping = false;
  }

  /** A scroll event. True: the human moved it, take where it is (settle). */
  scrolled(g: Geo): boolean {
    if (!this.jumping) return true;
    if (atBottom(g)) this.end();
    return false;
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
