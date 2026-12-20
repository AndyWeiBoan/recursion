// Which plan Materials › 任務 shows, per chat: outside React so it survives the drawer re-mounting,
// and in a module of its own so what opens a plan (a reference, a swarm's card) needn't import Todos.
export const openList = new Map<string, string>();
export const openSubs = new Set<() => void>();

/** Show one plan (a reference to it was clicked); the Tasks tab follows. */
export function showTodoList(panel: string, id: string) {
  openList.set(panel, id);
  openSubs.forEach((f) => f());
}
