import type { SessionView } from "@crbyok/remote-ui";
import { useLayoutEffect, useRef, useState } from "react";
import type { Client } from "../connection/client";
import { Subscription } from "../session/subscription";
export function useSession(
  client: Client,
  epoch: number,
  sid: string | null,
  ready: boolean,
) {
  const sub = useRef<Subscription | null>(null);
  const [retry, setRetry] = useState(0);
  const [state, setState] = useState<{ view?: SessionView; error?: string }>(
    {},
  );
  useLayoutEffect(() => {
    setState({});
    if (!sid || !ready) return;
    const owner = new Subscription(client, sid, epoch, (view, error) => {
      if (owner === sub.current) setState({ view, error });
    });
    sub.current = owner;
    void owner.start();
    return () => {
      sub.current = null;
      owner.stop();
    };
  }, [client, epoch, sid, retry, ready]);
  return {
    ...state,
    earlier: () => sub.current?.earlier(),
    retry: () => setRetry((r) => r + 1),
  };
}
