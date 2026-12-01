// Open a folder as a project: pick it, then what to open in it first. A folder that is already a
// project goes to it. Home is not the project of the home folder, so picking that makes one.
import { t } from "./i18n";
import { getSnapshot, pickFolder, send } from "./client";
import { requestKind } from "./picker";

export async function openProject() {
  const cwd = await pickFolder();
  if (!cwd) return;
  const trim = (p: string) => p.replace(/\/+$/, "");
  const open = getSnapshot().state?.sessions.find((s) => !s.home && trim(s.cwd) === trim(cwd));
  if (open) return send({ t: "session_select", session: open.id });
  const name = cwd.replace(/\/+$/, "").split("/").pop() || cwd;
  requestKind(t("session.openIn", { name }), null, (kind) => send({ t: "session_create", name, cwd, kind }));
}
