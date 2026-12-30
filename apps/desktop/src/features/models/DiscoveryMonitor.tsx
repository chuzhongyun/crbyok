import { isPluginEnabled } from "../../shared/utils/modelProvider";
import { usePlugins } from "../../api/plugins";
import { useNavigate } from "react-router-dom";
import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useProviderCatalog } from "../../api/providers";
import { readLocal, writeLocal, useExperience } from "../../app/experience";
import { useMessage } from "../../ui/message";
import { addModels, candidates, decision, settings } from "./discovery";

type Scan = { last: string[]; seen: string[] };
// Only compare successful directory refreshes. Removing a configured model never
// counts as a new discovery, even when auto-add is on.
export default function DiscoveryMonitor() {
  const query = useProviderCatalog(),
    plugins = usePlugins(),
    navigate = useNavigate(),
    cache = useQueryClient(),
    prefs = useExperience(),
    message = useMessage();
  const running = useRef(false);
  useEffect(() => {
    if (!query.data || query.isError || running.current) return;
    const data = settings(),
      history = readLocal<Record<string, Scan>>("discovery-scans", {});
    const alerts = new Set<string>(),
      fresh = [],
      now = Date.now();
    for (const p of query.data.items) {
      if (!p.discovered_models.length) continue;
      const past = history[p.id],
        last = new Set(past?.last),
        seen = new Set(past?.seen);
      if (past && p.enabled) {
        for (const x of candidates([p], [])) {
          if (last.has(x.name)) continue;
          const again = seen.has(x.name);
          if (again && prefs.returning === "auto") continue;
          const state = decision(x, data, now);
          if (state === "auto" && (!again || prefs.returning !== "ask")) fresh.push(x);
          else if (state !== "ignored" && data.modes[p.id] !== "silent") alerts.add(p.name);
        }
      }
      history[p.id] = { last: p.discovered_models, seen: Array.from(new Set([...seen, ...p.discovered_models])) };
    }
    if (plugins.data && !plugins.isError) {
      for (const plugin of plugins.data) {
        if (!isPluginEnabled(plugin) || plugin.loadError) continue;
        for (const channel of plugin.providers) {
          const source = JSON.stringify([plugin.id, channel.id]);
          const pending = candidates([], [{ ...plugin, providers: [channel] }]).filter((x) => !x.disabled);
          const last = new Set(history[source]?.last);
          for (const x of pending) {
            if (last.has(x.name)) continue;
            const result = decision(x, data, now);
            if (result === "auto") fresh.push(x);
            else if (result !== "ignored" && data.modes[source] !== "silent") alerts.add(x.label);
          }
          history[source] = { last: pending.map((x) => x.name), seen: [] };
        }
      }
    }
    if (alerts.size)
      message(t("新模型") + " · " + Array.from(alerts).join(", "), {
        duration: 6500,
        action: { label: t("查看"), run: () => navigate("/discovery") },
      });
    if (!writeLocal("discovery-scans", history) || !fresh.length) return;
    running.current = true;
    void addModels(fresh)
      .then(({ done, failed }) => {
        if (done.length) message(t("已添加") + " · " + done.length);
        if (failed.length) message(failed.join(" · "));
        if (done.length) void cache.invalidateQueries();
      })
      .finally(() => {
        running.current = false;
      });
  }, [query.data, query.isError, plugins.data, plugins.isError, navigate, cache, prefs.returning, message]);
  return null;
}
