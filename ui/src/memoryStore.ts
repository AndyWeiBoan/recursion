// A project's memory (memory.rs in the daemon): lessons the agents wrote (always in effect until
// turned off), what happened (tasks, doubts), and its terms with their other names (中英). Read
// on the Knowledge page; tidied only when the human asks.
import { useEffect, useSyncExternalStore } from "react";
import { send } from "./client";

export type Lesson = {
  id: string;
  num: number;
  at: number;
  updated: number;
  chat: string;
  by: string;
  when: string;
  tried: string;
  worked: string;
  evidence: number[];
  /** Turned off: why. */
  off?: string;
  /** The events it was learned from (ids): what went wrong. */
  events?: string[];
  /** The kind of mistake it is about: broad (大類) and close (小類). */
  group?: string;
  category?: string;
  /** "note": what works, with no mistake behind it (N<n>); a lesson otherwise (L<n>). */
  kind?: string;
};
/** `lesson`: the id of the lesson learned from it; `model`: what the member ran on then. */
export type MemEvent = { id: string; at: number; chat: string; by: string; alias: string; kind: string; text: string; outcome?: string; msgs?: number[]; model?: string; lesson?: string; group?: string; category?: string };
/** The kinds of event that are a mistake (memory.rs MISTAKES). */
export const MISTAKES = ["task_failed", "task_back", "doubt", "thumbs_down", "lesson"];
/** A mistake, for the Dashboard's 錯誤 tab (memory_stats). */
export type Mistake = { project: string; project_name: string; id: string; at: number; chat: string; chat_title: string; chat_open: boolean; alias: string; kind: string; text: string; model: string; lesson: string; group: string; category: string; msgs: number[] };
export type MistakeLesson = { project: string; id: string; label: string; at: number; when: string; off: boolean; group: string; category: string };
export type Mistakes = { project: string | null; mistakes: Mistake[]; lessons: MistakeLesson[] };
export type MemTerm = { name: string; desc: string; aliases?: string[] };
export type Memory = { project: string; lessons: Lesson[]; events: MemEvent[]; terms: MemTerm[] };
/** A tidy now or last: working, then done (its report) or failed. */
export type Tidy = { state: "working" | "done" | "failed"; report?: string; error?: string };

const mem = new Map<string, Memory>();
let mistakes: Mistakes | null = null;
const tidy = new Map<string, Tidy>();
const watching = new Map<string, number>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const subscribe = (f: () => void) => (subs.add(f), () => subs.delete(f));

export function onMemoryEvent(m: { t: string; [k: string]: unknown }) {
  const project = m.project as string;
  switch (m.t) {
    case "memory":
      mem.set(project, m as unknown as Memory);
      break;
    case "memory_stats":
      mistakes = m as unknown as Mistakes;
      break;
    case "memory_changed":
      if (watching.get(project)) send({ t: "memory_list", project });
      // The row counts on the Knowledge page.
      send({ t: "knowledge_list" });
      return;
    case "memory_tidy":
      tidy.set(project, { state: m.state as Tidy["state"], report: m.report as string | undefined, error: m.error as string | undefined });
      break;
  }
  changed();
}

export function useMemory(project: string): Memory | undefined {
  useEffect(() => {
    watching.set(project, (watching.get(project) ?? 0) + 1);
    send({ t: "memory_list", project });
    return () => void watching.set(project, (watching.get(project) ?? 1) - 1);
  }, [project]);
  return useSyncExternalStore(subscribe, () => mem.get(project));
}
export const useTidy = (project: string) => useSyncExternalStore(subscribe, () => tidy.get(project));

export const isNote = (l: Lesson) => l.kind === "note";
export const lessonLabel = (l: Lesson) => `${isNote(l) ? "N" : "L"}${l.num}`;
export const setLessonOff = (project: string, id: string, off: string) => send({ t: "lesson_set", project, id, off });
export const deleteLesson = (project: string, id: string) => send({ t: "lesson_set", project, id, delete: true });
export const tidyMemory = (project: string) => {
  tidy.set(project, { state: "working" });
  changed();
  send({ t: "memory_tidy", project });
};

/** The mistakes made, every project's (null) or one's: asked for again on `tick`. */
export function useMistakes(project: string | null, tick: number): Mistakes | null {
  useEffect(() => {
    send({ t: "memory_stats", project });
  }, [project, tick]);
  const v = useSyncExternalStore(subscribe, () => mistakes);
  return v && (v.project ?? null) === project ? v : null;
}
