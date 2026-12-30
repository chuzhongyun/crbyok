import { useCallback, useState } from "react";

type Library = { favorites: string[]; recent: string[] };
const key = (device: string) => "crbyok.library." + device;
export const forgetLibrary = (device: string) => localStorage.removeItem(key(device));
function read(device: string): Library {
  try {
    const value = JSON.parse(localStorage.getItem(key(device)) ?? "null");
    if (Array.isArray(value?.favorites) && Array.isArray(value?.recent)) return value;
  } catch {}
  return { favorites: [], recent: [] };
}

export function useChatLibrary(device: string) {
  const [stored, setStored] = useState(() => ({ device, data: read(device) }));
  const data = stored.device === device ? stored.data : read(device);
  const update = useCallback(
    (sid: string, action: keyof Library) => {
      if (!device) return;
      const next = read(device);
      const list = next[action];
      if (action === "recent" && list[0] === sid) return;
      const rest = list.filter((id) => id !== sid);
      if (action === "favorites") next.favorites = list.includes(sid) ? rest : [sid, ...list];
      else next.recent = [sid, ...rest].slice(0, 50);
      localStorage.setItem(key(device), JSON.stringify(next));
      setStored({ device, data: next });
    },
    [device],
  );
  return { ...data, update };
}
export type ChatLibrary = ReturnType<typeof useChatLibrary>;
