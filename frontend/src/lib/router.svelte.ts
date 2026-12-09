// The app's pages by URL, without reloads: links that carry `use:link`
// change the URL with the History API, and the current route follows it.
import { SvelteURLSearchParams } from "svelte/reactivity";

export const route = $state({
  path: location.pathname,
  search: location.search,
});

function update(): void {
  route.path = location.pathname;
  route.search = location.search;
}

addEventListener("popstate", update);

/** Goes to `href`, an address of this app, without a reload. */
export function navigate(href: string): void {
  history.pushState(null, "", href);
  update();
}

/** A query parameter of the current route. */
export function param(name: string): string {
  return new SvelteURLSearchParams(route.search).get(name) ?? "";
}

/** Makes a plain click on a link of this app change the page without a
 * reload; other clicks (new tab, modifiers) keep the browser's behaviour. */
export function link(node: HTMLAnchorElement): { destroy: () => void } {
  const click = (event: MouseEvent) => {
    if (
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey ||
      node.target === "_blank" ||
      node.origin !== location.origin
    ) {
      return;
    }
    event.preventDefault();
    navigate(node.pathname + node.search);
  };
  node.addEventListener("click", click);
  return { destroy: () => node.removeEventListener("click", click) };
}
