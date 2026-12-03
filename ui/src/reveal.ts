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
