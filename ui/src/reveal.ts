// A chat draws only its latest messages (see Transcript in WorkspaceView). Something that wants
// to show an older one ("jump to the original", the Dashboard) asks the chats to draw back to it.
const revealers = new Set<(msg: string) => boolean>();

/** A chat on screen: draws back to `msg` if it has it, saying whether it did. */
export function onReveal(f: (msg: string) => boolean) {
  revealers.add(f);
  return () => void revealers.delete(f);
}

/** Has the chat that holds `msg` draw it; false when no chat on screen has it. */
export function revealInChat(msg: string) {
  for (const f of revealers) if (f(msg)) return true;
  return false;
}

// Going to a message on screen (showInChat): the chat holding it stops following its end first.
const goers = new Set<(el: Element) => void>();

/** A chat on screen: told before the view goes to `el` (one of its messages, or not). */
export function onGoTo(f: (el: Element) => void) {
  goers.add(f);
  return () => void goers.delete(f);
}

export function goingTo(el: Element) {
  for (const f of goers) f(el);
}
