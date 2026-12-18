// Workflow and Debate are giving way to agents that message each other: their ways in are hidden
// (starting one, writing one, the agents' workflow tools). Their code stays, and what was run with
// them still shows and can be stopped, until the mailbox does what they did.
import type { Spell } from "./types";

export const WORKFLOWS = false;

/** A spell that starts a debate or asks for a workflow: out of the menu while they are hidden. */
export const retiredSpell = (s: Spell) => !WORKFLOWS && (s.action === "debate" || s.id === "workflow");
