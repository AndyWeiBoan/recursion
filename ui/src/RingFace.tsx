import type { ReactNode } from "react";

/** A face (an agent's avatar or brand mark) inside a thin ring that fills with `pct` (0–1): white on
 *  a faint track, no colors. A click on it (when given) is the face's own action. */
export function RingFace({ pct, size = 32, title, onClick, children }: { pct?: number; size?: number; title?: string; onClick?: (e: React.MouseEvent<HTMLElement>) => void; children: ReactNode }) {
  const r = 15;
  const len = 2 * Math.PI * r;
  const fill = pct === undefined ? 0 : Math.max(0, Math.min(1, pct)) * len;
  const Tag = onClick ? "button" : "span";
  return (
    <Tag className={`ring-face${onClick ? " act" : ""}`} style={{ width: size, height: size }} title={title} onClick={onClick} type={onClick ? "button" : undefined}>
      <svg viewBox="0 0 34 34" aria-hidden>
        <circle className="rf-track" cx="17" cy="17" r={r} />
        {pct !== undefined && <circle className="rf-fill" cx="17" cy="17" r={r} strokeDasharray={`${fill} ${len}`} />}
      </svg>
      <span className="rf-face">{children}</span>
    </Tag>
  );
}
