import type { Spell } from "./types";

/** A spell that started a debate or asked for a workflow, still in some people's lists: nothing does either any more, so it isn't shown. */
export const retiredSpell = (s: Spell) => s.action === "debate" || s.id === "workflow";
