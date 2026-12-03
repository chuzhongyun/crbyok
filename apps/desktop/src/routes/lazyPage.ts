import { lazy, type ComponentType } from "react";
import { mark, measure } from "../app/performance";

/**
 * Splits a page into its own bundle and marks when it finished loading.
 *
 * The mark lets a profile answer the shell budget question directly: how long
 * after `app.ready` did the route the user asked for become interactive.
 */
export function lazyPage(name: string, loader: () => Promise<{ default: ComponentType }>) {
  return lazy(async () => {
    const module = await loader();
    mark(`app.route.${name}.loaded`);
    measure(`app.route.${name}`, "app.ready", `app.route.${name}.loaded`);
    return module;
  });
}
