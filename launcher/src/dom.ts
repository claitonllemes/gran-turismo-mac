// Monta elementos sem innerHTML: caminhos e mensagens entram como texto.

type Child = Node | string | null | undefined | false;
type Props = Record<string, unknown> & { class?: string };

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Props | null = null,
  ...children: (Child | Child[])[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [key, value] of Object.entries(props ?? {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key === "class") element.className = String(value);
    else if (key.startsWith("on") && typeof value === "function")
      element.addEventListener(key.slice(2), value as EventListener);
    else if (key in element) (element as unknown as Record<string, unknown>)[key] = value;
    else element.setAttribute(key, value === true ? "" : String(value));
  }
  for (const child of children.flat()) {
    if (child === null || child === undefined || child === false) continue;
    element.append(child);
  }
  return element;
}

export function card(title: string, ...children: (Child | Child[])[]): HTMLElement {
  return h("section", { class: "card" }, h("h2", null, title), ...children);
}

export function note(kind: "ok" | "warn" | "error" | "info", ...children: Child[]): HTMLElement {
  return h("div", { class: `note ${kind}` }, ...children);
}

export function code(text: string): HTMLElement {
  return h("code", { class: "copy", title: "Clique para copiar", onclick: () => navigator.clipboard?.writeText(text) }, text);
}

export function kib(value: number): string {
  return value >= 1024 ? `${(value / 1024).toFixed(1).replace(".", ",")} MiB` : `${value} KiB`;
}

export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
