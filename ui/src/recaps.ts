// Recaps (#55): a stretch of a chat put away for good, with a summary, chapters and a glossary.
// What the daemon says about the one being made, each chat's list, a recap's messages, and the
// read-only view that shows them. Outside React: the menus start things, the views show them.
import { useEffect, useSyncExternalStore } from "react";
import { send, toast } from "./client";
import { t as tr } from "./i18n";
import type { Msg } from "./types";

/** At most this many characters in a summary (as the daemon checks). */
export const SUMMARY_MAX = 100;

export type RecapMark = { kind: "decision" | "agent_decision" | "proposal" | "todo"; text: string; at: number; proposed_at?: number; agreed_at?: number; review?: string; was?: string };
export type RecapChapter = { title: string; desc: string; from: number; to: number; marks?: RecapMark[] };
export type RecapTerm = { name: string; desc: string; sources: string[] };
export type RecapDraft = { title: string; summary: string; chapters: RecapChapter[]; glossary: RecapTerm[] };
export type Recap = RecapDraft & { id: number; chat: string; chat_label: string; from: number; to: number; count: number; start: number; end: number; created: number; by: string; opening?: string; closing?: string; hidden?: boolean };
/** What a chat keeps of a recap of its own. */
export type RecapRef = { id: number; project: string; from: number; to: number; title: string; deleted?: boolean };

/** Whether a recap has been summed up (a recap is made at once, summed up later if asked). */
export const summed = (r: Recap) => r.chapters.length > 0;
/** A recap's name: its title, or its range before it has one. */
export const recapName = (r: { title: string; from: number; to: number }) => r.title || `#${r.from}–#${r.to}`;

/** The summary being written in a chat: its recap and range, then who is writing it, then its draft (or why not). */
export type Making = { id: number; from: number; to: number; compact: boolean; since?: number; writing?: { by: string; try: number; model?: string; chars?: number }; draft?: RecapDraft; by?: string; error?: string; hidden?: boolean };

const making = new Map<string, Making>();
const lists = new Map<string, Recap[]>();
const messages = new Map<string, Msg[]>();
/** The recap open in a chat's read-only view, and the message to bring into view. */
const viewing = new Map<string, { id: number; seq?: number }>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const subscribe = (f: () => void) => (subs.add(f), () => subs.delete(f));

/** The daemon's recap_* messages; false for anything else. */
export function onRecapEvent(m: { t: string; panel: string; [k: string]: unknown }): boolean {
  const now = making.get(m.panel);
  switch (m.t) {
    case "recap_pending":
      if (m.id == null) making.delete(m.panel);
      // Written in the background: its card shows in the Recaps tab, the dialog only for the draft.
      else making.set(m.panel, { hidden: true, ...(now?.id === m.id ? now : {}), id: m.id as number, from: m.from as number, to: m.to as number, compact: false, since: m.since as number | undefined });
      break;
    case "recap_changed":
      // Made, summed up, taken off the list or deleted: the list again.
      send({ t: "recap_index", panel: m.panel });
      return true;
    case "recap_writing":
      if (now) making.set(m.panel, { ...now, writing: { by: m.by as string, try: m.try as number, model: m.model as string | undefined }, error: undefined });
      break;
    case "recap_progress":
      // How much of the draft has come in so far, as it is written.
      if (now?.writing && now.id === m.id) making.set(m.panel, { ...now, writing: { ...now.writing, chars: m.chars as number } });
      break;
    case "recap_draft":
      making.set(m.panel, { ...(now ?? { id: m.id as number, from: m.from as number, to: m.to as number, compact: false }), draft: m.draft as RecapDraft, by: m.by as string, writing: undefined, error: undefined });
      break;
    case "recap_error":
      if (now) making.set(m.panel, { ...now, writing: undefined, error: m.error as string });
      break;
    case "recap_index":
      lists.set(m.panel, m.recaps as Recap[]);
      break;
    case "recap_batch":
      if (m.end) batches.delete(m.panel);
      else batches.set(m.panel, { done: m.done as number, total: m.total as number });
      break;
    case "recap_messages":
      messages.set(`${m.panel}/${m.id}`, m.messages as Msg[]);
      break;
    case "recap_found":
      if (m.id == null) toast(tr("recap.notFound"));
      else openRecap(m.panel, m.id as number, m.seq as number);
      return true;
    default:
      return false;
  }
  changed();
  return true;
}

/** A recap asked for and not yet confirmed: up to which message (undefined: all so far), and summed up right away or not. */
const asking = new Map<string, { upto?: number; summarize: boolean }>();
export function askRecap(panel: string, upto: number | undefined, summarize: boolean) {
  asking.set(panel, { upto, summarize });
  changed();
}
export function unask(panel: string) {
  asking.delete(panel);
  changed();
}
export function useAsking(panel: string) {
  return useSyncExternalStore(subscribe, () => asking.get(panel));
}

/** Put the chat away up to message `upto` (everything so far without one), at once: a recap with no summary yet,
 *  or one being summed up (`summarize`); with `compact` every agent compacts its own conversation too. */
export function clearChat(panel: string, upto: number | undefined, summarize: boolean, compact: boolean) {
  send({ t: "recap_clear", panel, upto, summarize, compact });
}
/** Have recap `id` summed up by an agent, in the background; the draft comes back to look over. */
export function summarizeRecap(panel: string, id: number) {
  send({ t: "recap_summarize", panel, id });
}
/** Every recap of the chat summed up again, each saved as written; the Wiki sorted out once after. */
export function summarizeAll(panel: string) {
  send({ t: "recap_summarize_all", panel });
}
/** All of a chat's recaps being summed up again: how far. */
const batches = new Map<string, { done: number; total: number }>();
export const useBatch = (panel: string) => useSyncExternalStore(subscribe, () => batches.get(panel));
/** Save the draft as recap `id`'s summary (over any it had). */
export function saveRecap(panel: string, id: number, draft: RecapDraft) {
  send({ t: "recap_save", panel, id, draft });
}
/** Take a recap off the list (its messages stay readable), or put it back. */
export function listRecap(panel: string, id: number, hidden: boolean) {
  send({ t: "recap_hide", panel, id, hidden });
}
/** Put the latest recap back into the chat; its card goes. */
export function restoreRecap(panel: string, id: number) {
  messages.delete(`${panel}/${id}`);
  send({ t: "recap_restore", panel, id });
}
/** Delete a recap for good, messages and all. */
/** The model recaps are summed up on (null: the default, Sonnet). */
export function setRecapModel(model: string | null) {
  send({ t: "set_recap_model", model });
}
export function deleteRecap(panel: string, id: number) {
  messages.delete(`${panel}/${id}`);
  send({ t: "recap_delete", panel, id });
}
export function cancelRecap(panel: string) {
  making.delete(panel);
  changed();
  send({ t: "recap_cancel", panel });
}

/** Tuck the dialog away while the draft is written (the chat stays usable), or bring it back. */
export function hideRecap(panel: string, hidden: boolean) {
  const now = making.get(panel);
  if (now) making.set(panel, { ...now, hidden });
  changed();
}

/** Change the draft being looked over (kept here: closing it and coming back keeps the changes). */
export function editDraft(panel: string, f: (d: RecapDraft) => void) {
  const now = making.get(panel);
  if (!now?.draft) return;
  const d = structuredClone(now.draft);
  f(d);
  making.set(panel, { ...now, draft: d });
  changed();
}
export function useMaking(panel: string) {
  return useSyncExternalStore(subscribe, () => making.get(panel));
}

/** The recaps of a chat's project, asked for while `active` (again when the chat has `n` of its own). */
export function useRecaps(panel: string, active: boolean, n: number): Recap[] | undefined {
  useEffect(() => {
    if (active && !foreign.has(panel)) send({ t: "recap_index", panel });
  }, [panel, active, n]);
  return useSyncExternalStore(subscribe, () => lists.get(panel));
}

/** One recap's messages, whole; undefined while they load. */
export function useRecapMessages(panel: string, id: number | null): Msg[] | undefined {
  // Another project's recap (shown in Knowledge) is asked for by its project, kept apart by it.
  const project = foreign.get(panel);
  const at = project ? `${panel}@${project}` : panel;
  const key = `${at}/${id}`;
  useEffect(() => {
    if (id === null || messages.has(key)) return;
    if (project) send({ t: "knowledge_recap_messages", panel: at, project, id });
    else send({ t: "recap_messages", panel, id });
  }, [panel, id, key]);
  return useSyncExternalStore(subscribe, () => (id === null ? undefined : messages.get(key)));
}

/** Show a message that left the chat, by id, in the recap it went into. */
export function findInRecaps(panel: string, msg: string) {
  send({ t: "recap_find", panel, msg });
}

export function openRecap(panel: string, id: number, seq?: number) {
  viewing.set(panel, { id, seq });
  changed();
}
/** Open a recap of any project in the read-only view of a page that isn't its chat (Knowledge). */
const foreign = new Map<string, string>();
export function openForeignRecap(panel: string, project: string, list: Recap[], id: number, seq?: number) {
  foreign.set(panel, project);
  lists.set(panel, list);
  openRecap(panel, id, seq);
}
/** Whether a page's view shows another project's recap: nothing to sum up from there. */
export const isForeign = (panel: string) => foreign.has(panel);
export function closeRecap(panel: string) {
  viewing.delete(panel);
  changed();
}
export function useViewing(panel: string) {
  return useSyncExternalStore(subscribe, () => viewing.get(panel));
}

/** The recap of the chat a message number went into, if it did: a link to it opens the view. */
export function recapOf(recaps: RecapRef[] | undefined, seq: number) {
  return recaps?.find((r) => seq >= r.from && seq <= r.to);
}
