import { tr } from "../i18n";
import type { LinkSkill } from "@crbyok/remote-ui";
import type { Client } from "../connection/client";
import { useState } from "react";
export function SkillPicker({
  client,
  pick,
}: {
  client: Client;
  pick: (name: string) => void;
}) {
  const [skills, set] = useState<LinkSkill[]>(),
    [message, note] = useState("");
  async function load() {
    note(tr("读取中…"));
    try {
      const result = await client.request<{ skills: LinkSkill[] }>("skills", {
        client: "cursor",
      });
      const list = result.skills.filter((s) => s.enabled);
      set(list);
      note(list.length ? "" : tr("暂无可用技能"));
    } catch {
      note(tr("技能列表读取失败"));
    }
  }
  return (
    <>
      <button type="button" onClick={load}>
        {tr("技能")}
      </button>
      {message && <small>{message}</small>}
      {!!skills?.length && (
        <select
          value=""
          aria-label={tr("选择技能")}
          onChange={(e) => {
            pick(e.target.value);
            set(undefined);
          }}
        >
          <option disabled value="">
            {tr("选择技能")}
          </option>
          {skills.map((s, i) => (
            <option key={i} value={s.name}>
              {s.name} · {s.description}
            </option>
          ))}
        </select>
      )}
    </>
  );
}
