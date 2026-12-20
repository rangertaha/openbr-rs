// Keyboard shortcuts.

/// A key event as a string such as "ctrl+o", "shift+?" or "j".
export function keyName(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">): string {
  const mods: string[] = [];
  if (e.ctrlKey || e.metaKey) mods.push("ctrl");
  if (e.altKey) mods.push("alt");
  const key = e.key.toLowerCase();
  if (e.shiftKey && e.key.length > 1) mods.push("shift");
  return [...mods, key === " " ? "space" : key].join("+");
}

/// True when the event comes from a field the operator is typing in, where
/// single-key shortcuts must not fire.
export function isTyping(target: EventTarget | null): boolean {
  if (!target || typeof (target as HTMLElement).tagName !== "string") return false;
  const el = target as HTMLElement;
  const tag = el.tagName.toLowerCase();
  return tag === "input" || tag === "textarea" || tag === "select" || el.isContentEditable === true;
}
