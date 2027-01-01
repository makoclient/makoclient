export const CLIENT_ICONS = {
  lunar: "moon",
  dawn: "sunrise",
  feather: "cube",
  badlion: "shield",
  labymod: "blocks",
  vanilla: "cube",
};

export function logoUrl(icon) {
  return typeof icon === "string" && /^data:image\/png;base64,[A-Za-z0-9+/=]+$/.test(icon)
    ? icon
    : "";
}

export const IMPORT_PATH = "Mods → Settings → Import";

export function plural(count, word) {
  return `${count} ${word}${count === 1 ? "" : "s"}`;
}

export function changedIds(plan) {
  return plan.groups
    .flatMap((group) => group.items)
    .filter((item) => item.selected && !item.unchanged)
    .map((item) => item.id);
}

export function offerText(label) {
  return `Coming from ${label}? Import your settings and play like you always do, with better FPS.`;
}

export function importedMessage(label, count) {
  return `Imported ${plural(count, "setting")} from ${label}`;
}

export function importErrorMessage(text) {
  if (/another settings import/i.test(text))
    return "Another import is still running. Wait for it to finish.";
  if (/is running\. close it first/i.test(text)) return "Close the game first.";
  if (/^sign in first/i.test(text)) return "Sign in first.";
  if (/backup does not exist/i.test(text)) return "That backup is gone.";
  if (/backup is damaged/i.test(text))
    return "That backup is damaged and cannot be restored.";
  const sentence = text.charAt(0).toUpperCase() + text.slice(1);
  return /[.!?]$/.test(sentence) ? sentence : `${sentence}.`;
}

export function offerSources(sources, plans) {
  return sources.filter((source) => {
    if (!source.supported) return false;
    const plan = plans.get(source.source);
    return !plan || changedIds(plan).length > 0;
  });
}

const GROUP_NAMES = {
  video: "Video",
  controls: "Controls",
  sound: "Sound",
  packs: "Resource packs",
  servers: "Servers",
  mods: "Mods",
  hud: "HUD",
};

export function groupSummary(plan, ids) {
  return plan.groups
    .map((group) => [
      GROUP_NAMES[group.group] ?? group.group,
      group.items.filter((item) => ids.includes(item.id)).length,
    ])
    .filter(([, count]) => count > 0)
    .map(([name, count]) => `${name} ${count}`)
    .join(" · ");
}

export function rowModel(source, entry) {
  const icon = CLIENT_ICONS[source.source] ?? "cube";
  switch (entry?.kind) {
    case "importing":
      return {
        state: "importing",
        icon,
        image: logoUrl(source.icon),
        text: offerText(source.label),
        summary: "",
        actions: [{ id: "busy", label: "Importing…", button: true }],
      };
    case "done":
      return {
        state: "done",
        icon: "check",
        text: entry.message,
        summary: entry.summary ?? "",
        actions: entry.backup ? [{ id: "undo", label: "Undo", icon: "undo" }] : [],
      };
    case "error":
      return {
        state: "error",
        icon: "info",
        text: entry.message,
        summary: "",
        actions: [{ id: "retry", label: "Try again", button: true }],
      };
    case "undoing":
      return { state: "importing", icon: "check", text: "Undoing…", summary: "", actions: [] };
    case "restored":
      return { state: "done", icon: "check", text: "Settings restored", summary: "", actions: [] };
    default:
      return {
        state: "offer",
        icon,
        image: logoUrl(source.icon),
        text: offerText(source.label),
        summary: "",
        actions: [
          { id: "import", label: "Import settings", button: true },
          { id: "later", label: "Not now" },
        ],
      };
  }
}
