/** macOS renderer: Cmd takes the place of Ctrl for app shortcuts (Ctrl stays a terminal key there). */
export const MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);
/** The shortcut modifier as shown to the user. */
export const MOD = MAC ? "⌘" : "Ctrl";
/** Whether the platform's shortcut modifier is held. */
export const modKey = (e: { ctrlKey: boolean; metaKey: boolean }) => (MAC ? e.metaKey : e.ctrlKey);
