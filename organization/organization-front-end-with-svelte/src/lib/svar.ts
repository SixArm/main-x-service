/**
 * TypeScript 7's Svelte content mapper reads a dependency's `.svelte` source, not the
 * `.svelte.d.ts` beside it, so every prop of an SVAR component without a default looks
 * required. SVAR's own declarations make them optional; this restores that.
 */
import type { Component } from "svelte";

export function optionalProps<
  Props extends Record<string, any>,
  Exports extends Record<string, any>,
  Bindings extends keyof Props | "",
>(component: Component<Props, Exports, Bindings>) {
  return component as Component<Partial<Props>, Exports, Bindings>;
}
