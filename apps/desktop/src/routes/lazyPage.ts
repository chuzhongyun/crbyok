import { createElement, lazy, type ComponentType } from "react";
import { mark, measure } from "../app/performance";
import { ConnectedRegion } from "../shell/ConnectedRegion";
import { RoutePlaceholder } from "../shell/RoutePlaceholder";

// Load the route concurrently with the handshake. React.lazy caches its promise.
export function lazyPage(name: string, loader: () => Promise<{ default: ComponentType }>) {
  return lazy(async () => {
    const route = `app.route.${name}`;
    mark(route + ".start");
    const { default: Page } = await loader();
    mark(route + ".loaded");
    measure(route + ".load", route + ".start", route + ".loaded");
    if (performance.getEntriesByName("byok:app.ready").length) {
      measure(route, "app.ready", route + ".loaded");
    } else {
      measure(route, route + ".loaded", route + ".loaded");
    }
    if (name === "settings") return { default: Page };
    return {
      default: () =>
        createElement(ConnectedRegion, {
          needsHistory: ["calls", "usage", "call-details"].includes(name),
          controls: true,
          fallback: createElement(RoutePlaceholder),
          children: createElement(Page),
        }),
    };
  });
}
