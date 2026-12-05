// An agent's change to Knowledge, in the chat (knowledge.rs `Change`): a card when it is put to
// the human — yes, no, or change it first and say yes — and a line when it was done at once.
import { useState } from "react";
import { send } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import { diffValue, ItemForm, ItemView } from "./Knowledge";
import { groupsOf, KIND_ICON, openInHome, rowsOf, useHistory, useKnowledge, type KChange, type KItem } from "./knowledgeStore";

/** A field's (or name's, group's…) label, as the item calls it. */
const label = (it: KItem | undefined, key: string) => it?.fields.find((f) => f.key === key)?.label || t(`know.f.${key}`);

function Diff({ before, after, keys }: { before: KItem | undefined; after: KItem | undefined; keys: string[] }) {
  if (!before || !after || !keys.length) return null;
  return (
    <div className="kn-diff">
      {keys.map((k) => (
        <div key={k}>
          <span className="dim">{label(after, k)}</span>
          {diffValue(before, k) && <del>{diffValue(before, k)}</del>}
          <ins>{diffValue(after, k)}</ins>
        </div>
      ))}
    </div>
  );
}

export function KnowledgeChangeView({ panel, msg, c }: { panel: string; msg: string; c: KChange }) {
  const d = useKnowledge();
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  // The outcome line is for the agents: the card above already shows how it ended.
  if (c.outcome) return null;
  const current = d?.items.find((x) => x.id === c.item);
  const verb = t(`know.change.${c.action}`);
  if (c.state === "done") return <DoneLine c={c} verb={verb} open={open} setOpen={setOpen} />;
  const decide = (approve: boolean, item?: KItem, secrets?: Record<string, string>) => send({ t: "knowledge_decide", panel, msg, approve, item, secrets });
  // What it would change is gone (deleted since): nothing to say yes to, only no.
  const gone = c.state === "pending" && c.action !== "create" && !!d && (!current || !!current.deleted);
  return (
    <div className="row kc-row" data-msg={msg}>
      <div className={`kc-card ${c.state}`}>
        <div className="kc-head">
          <Icon name="knowledge" size={15} />
          <b>{t("know.proposal", { who: `@${c.by}`, verb, name: c.name })}</b>
          <span className={`kc-state ${c.state}`}>{t(`know.state.${c.state}`)}</span>
        </div>
        {c.reason && <p className="kc-why">「{c.reason}」</p>}
        {c.action === "update" && <Diff before={current} after={c.proposed} keys={c.changed ?? []} />}
        {c.action === "create" && c.proposed && (
          <div className="kc-new">
            <span className="dim">
              <Icon name={KIND_ICON[c.proposed.kind]} size={13} /> {t(`know.kind.${c.proposed.kind}`)} · {c.proposed.group || t("know.noGroup")}
            </span>
            <ItemView it={c.proposed} />
          </div>
        )}
        {c.action === "delete" && !gone && <p className="dim">{t("know.deleteGoesToTrash")}</p>}
        {gone ? (
          <div className="kc-actions">
            <span className="dim">{t("knowledge.err.gone")}</span>
            <button onClick={() => decide(false)}>
              <Icon name="close" size={13} /> {t("know.dismiss")}
            </button>
          </div>
        ) : c.state === "pending" ? (
          <div className="kc-actions">
            <button className="primary" onClick={() => decide(true)}>
              <Icon name="check" size={13} /> {t("know.approve")}
            </button>
            {c.proposed && (
              <button onClick={() => setEditing(true)}>
                <Icon name="edit" size={13} /> {t("know.editApprove")}
              </button>
            )}
            <button onClick={() => decide(false)}>
              <Icon name="close" size={13} /> {t("know.reject")}
            </button>
          </div>
        ) : (
          c.state === "approved" &&
          c.item && (
            <button className="kp-link" onClick={() => openInHome(c.item)}>
              <Icon name="open" size={12} /> {t("know.openInHome")}
            </button>
          )
        )}
      </div>
      {editing && c.proposed && (
        <ItemForm
          initial={c.proposed}
          groups={d ? groupsOf(rowsOf(d)) : []}
          title={t("know.editApproveTitle", { who: `@${c.by}` })}
          onClose={() => setEditing(false)}
          onSaved={() => {}}
          submit={(item, secrets) => (decide(true, item, secrets), setEditing(false))}
        />
      )}
    </div>
  );
}

/** Done at once (the human let agents do this without asking): one line, what changed a click away. */
function DoneLine({ c, verb, open, setOpen }: { c: KChange; verb: string; open: boolean; setOpen: (v: boolean) => void }) {
  const vs = useHistory(open && c.action === "update" ? c.item : null);
  const after = vs?.find((v) => v.item.version === c.to_v);
  const before = vs?.find((v) => v.item.version === c.from_v)?.item;
  return (
    <div className="kc-done">
      <button className="m-sys kc-line" onClick={() => (c.action === "update" ? setOpen(!open) : openInHome(c.action === "delete" ? "" : c.item))}>
        <Icon name="knowledge" size={13} /> {t("know.doneLine", { who: `@${c.by}`, verb, name: c.name })}
        {c.action === "update" && ` (v${c.from_v} → v${c.to_v}) · ${t("know.seeChanges")}`}
        {c.reason && <span className="dim"> 「{c.reason}」</span>}
      </button>
      {open && <Diff before={before} after={after?.item} keys={after?.changed ?? c.changed ?? []} />}
    </div>
  );
}
