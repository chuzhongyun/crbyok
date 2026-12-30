import { tr } from "../i18n";
import { statuses } from "../connection/state";
export function ConnectionStatus({
  status,
}: {
  status: keyof typeof statuses;
}) {
  return (
    <span role="status" className={"status " + status}>
      {tr(statuses[status])}
    </span>
  );
}
