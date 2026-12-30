import { useMemo } from "react";
import type { LinkSkill } from "../bridge";
import type { Strings } from "../i18n/strings";

interface SlashSkillMenuProps {
  query: string | null;
  skills: LinkSkill[];
  strings: Strings;
  onSelect: (skill: LinkSkill) => void;
}

export function SlashSkillMenu({
  query,
  skills,
  strings,
  onSelect,
}: SlashSkillMenuProps) {
  const matches = useMemo(() => {
    if (query === null) return [];
    const needle = query.trim().toLowerCase();
    return skills
      .filter((s) => s.enabled)
      .filter(
        (s) =>
          !needle ||
          s.name.toLowerCase().includes(needle) ||
          s.description.toLowerCase().includes(needle),
      )
      .slice(0, 6);
  }, [query, skills]);

  if (query === null || matches.length === 0) return null;

  return (
    <div className="slash-menu">
      <div className="slash-menu-head">{strings.skills}</div>
      {matches.map((skill) => (
        <button
          key={`${skill.source}:${skill.name}`}
          type="button"
          className="slash-menu-row"
          onClick={() => onSelect(skill)}
        >
          <span className="slash-skill-name">/{skill.name}</span>
          {skill.description && (
            <span className="slash-skill-desc">{skill.description}</span>
          )}
        </button>
      ))}
    </div>
  );
}
