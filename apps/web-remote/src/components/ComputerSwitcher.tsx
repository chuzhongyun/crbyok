import { tr } from "../i18n";
import type { Connection } from "../connection/state";
export function ComputerSwitcher({ connection }: { connection: Connection }) {
  const { devices, current } = connection.get();
  const others = devices.filter(
    (d) =>
      d.route !== current?.route &&
      d.online &&
      !d.paused &&
      d.allowed !== false,
  );
  return (
    <div className="computer">
      <strong>{current?.alias}</strong>
      {!!others.length && (
        <select
          aria-label={tr("切换电脑")}
          value=""
          onChange={(e) => {
            const next = others.find((d) => d.id === e.target.value);
            if (next) void connection.switchComputer(next.route);
          }}
        >
          <option value="" disabled>
            {tr("切换电脑")}
          </option>
          {others.map((d) => (
            <option key={d.route} value={d.id}>
              {d.alias} · {d.id.slice(0, 8)}
            </option>
          ))}
        </select>
      )}
    </div>
  );
}
