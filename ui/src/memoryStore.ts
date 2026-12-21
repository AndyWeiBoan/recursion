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
};
export type MemEvent = { id: string; at: number; chat: string; by: string; alias: string; kind: string; text: string; outcome?: string; msgs?: number[] };
export type MemTerm = { name: string; desc: string; aliases?: string[] };
export type Memory = { project: string; lessons: Lesson[]; events: MemEvent[]; terms: MemTerm[] };
/** A tidy now or last: working, then done (its report) or failed. */
export type Tidy = { state: "working" | "done" | "failed"; report?: string; error?: string };

const mem = new Map<string, Memory>();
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

export const lessonLabel = (l: Lesson) => `L${l.num}`;
export const setLessonOff = (project: string, id: string, off: string) => send({ t: "lesson_set", project, id, off });
export const deleteLesson = (project: string, id: string) => send({ t: "lesson_set", project, id, delete: true });
export const tidyMemory = (project: string) => {
  tidy.set(project, { state: "working" });
  changed();
  send({ t: "memory_tidy", project });
};
