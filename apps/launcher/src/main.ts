import { invoke } from "@tauri-apps/api/core";
import {
  BookOpen,
  Box,
  createIcons,
  Grid3x3,
  MonitorPlay,
  MonitorUp,
  Settings,
  ShieldCheck,
  X,
} from "lucide";
import "./styles.css";

type ToolCard = {
  id: string;
  title: string;
  description: string;
  binary: string;
  enabled: boolean;
  available: boolean;
  version: string;
  platformNote: string | null;
};

type Labels = {
  title: string;
  docs: string;
  settings: string;
  save: string;
  language: string;
  theme: string;
  version: string;
  launching: string;
  unavailable: string;
  unsupportedOs: string;
  close: string;
  themeSystem: string;
  themeLight: string;
  themeDark: string;
  tagline: string;
  cancel: string;
};

type LauncherState = {
  language: string;
  theme: string;
  suiteVersion: string;
  labels: Labels;
  tools: ToolCard[];
};

type ToolVisual = {
  icon: string;
  accent: string;
};

const ICONS = {
  BookOpen,
  Box,
  Grid3x3,
  MonitorPlay,
  MonitorUp,
  Settings,
  ShieldCheck,
  X,
};

const TOOL_VISUALS: Record<string, ToolVisual> = {
  "studio-monitor": { icon: "monitor-play", accent: "#4f9dff" },
  "test-patterns": { icon: "grid-3x3", accent: "#f16aa8" },
  "access-manager": { icon: "shield-check", accent: "#49c9a1" },
  "screen-capture": { icon: "monitor-up", accent: "#f0aa4b" },
};

const FALLBACK_VISUAL: ToolVisual = { icon: "box", accent: "#8b94a5" };

const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");

let state: LauncherState | null = null;
let saving = false;
const launching = new Set<string>();
let toastTimer = 0;

function $<T extends HTMLElement = HTMLElement>(id: string): T {
  const element = document.getElementById(id);
  if (!element) throw new Error(`missing #${id}`);
  return element as T;
}

function applyTheme(theme: string) {
  const effective =
    theme === "system" ? (darkQuery.matches ? "dark" : "light") : theme;
  document.documentElement.dataset.theme = effective;
}

function showToast(message: string) {
  const toast = $("toast");
  toast.textContent = message;
  toast.hidden = false;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toast.hidden = true;
  }, 5000);
}

function renderLabels(labels: Labels) {
  $("docs-label").textContent = labels.docs;
  $("docs-btn").setAttribute("aria-label", labels.docs);
  $("docs-btn").setAttribute("title", labels.docs);
  $("settings-btn").setAttribute("aria-label", labels.settings);
  $("settings-btn").setAttribute("title", labels.settings);
  $("settings-title").textContent = labels.settings;
  $("language-label").textContent = labels.language;
  $("theme-label").textContent = labels.theme;
  $("save-settings").textContent = labels.save;
  $("cancel-settings").textContent = labels.cancel;
  $("settings-close").setAttribute("aria-label", labels.close);
  $("settings-tagline").textContent = labels.tagline;
  $("theme-system-label").textContent = labels.themeSystem;
  $("theme-light-label").textContent = labels.themeLight;
  $("theme-dark-label").textContent = labels.themeDark;
}

function renderTools(tools: ToolCard[]) {
  const grid = $<HTMLUListElement>("tool-grid");
  grid.replaceChildren();
  const labels = state?.labels;

  for (const tool of tools) {
    const isLaunching = launching.has(tool.id);
    const launchable = tool.enabled && tool.available && !isLaunching;
    const visual = TOOL_VISUALS[tool.id] ?? FALLBACK_VISUAL;
    const reason = !tool.enabled
      ? (tool.platformNote ?? labels?.unsupportedOs ?? "Unavailable")
      : !tool.available
        ? (labels?.unavailable ?? "Unavailable")
        : null;
    const tooltip = isLaunching
      ? (labels?.launching ?? "Launching…")
      : reason
        ? `${tool.description}\n${reason}`
        : tool.description;

    const item = document.createElement("li");
    item.className = "tool-item";
    const card = document.createElement("button");
    card.type = "button";
    card.className = "tool-card";
    card.dataset.tool = tool.id;
    card.style.setProperty("--accent", visual.accent);
    card.disabled = !launchable;
    card.setAttribute("aria-busy", isLaunching ? "true" : "false");
    card.dataset.tooltip = tooltip;
    card.setAttribute("aria-label", `${tool.title}. ${tooltip.replace(/\n/g, " ")}`);

    const iconWrap = document.createElement("span");
    iconWrap.className = "tool-icon";
    iconWrap.setAttribute("aria-hidden", "true");
    if (isLaunching) {
      const spinner = document.createElement("span");
      spinner.className = "spinner";
      iconWrap.append(spinner);
    } else {
      const icon = document.createElement("i");
      icon.dataset.lucide = visual.icon;
      iconWrap.append(icon);
    }

    const name = document.createElement("span");
    name.className = "tool-name";
    name.textContent = tool.title;

    card.append(iconWrap, name);
    item.append(card);
    grid.append(item);

    if (launchable) {
      card.addEventListener("click", async () => {
        launching.add(tool.id);
        renderTools(state?.tools ?? []);
        try {
          await invoke("launch_tool", { toolId: tool.id });
          window.setTimeout(() => {
            launching.delete(tool.id);
            if (state) renderTools(state.tools);
          }, 2000);
        } catch (error) {
          launching.delete(tool.id);
          showToast(String(error));
          if (state) renderTools(state.tools);
        }
      });
    }
  }

  createIcons({ icons: ICONS });
}

function applyState(next: LauncherState) {
  state = next;
  document.documentElement.lang = next.language;
  document.title = next.labels.title;
  applyTheme(next.theme);
  renderLabels(next.labels);
  renderTools(next.tools);
  $("footer-version").textContent = `${next.labels.version} ${next.suiteVersion}`;
}

function syncSettingsForm() {
  if (!state) return;
  const form = $<HTMLFormElement>("settings-form");
  const language = form.querySelector<HTMLInputElement>(
    `input[name="language"][value="${state.language}"]`,
  );
  const theme = form.querySelector<HTMLInputElement>(
    `input[name="theme"][value="${state.theme}"]`,
  );
  if (language) language.checked = true;
  if (theme) theme.checked = true;
}

function openSettings(open: boolean) {
  const dialog = $<HTMLDialogElement>("settings-dialog");
  if (open) {
    if (!state) return;
    syncSettingsForm();
    if (!dialog.open) {
      dialog.showModal();
      dialog
        .querySelector<HTMLInputElement>('input[name="language"]:checked')
        ?.focus();
    }
  } else if (dialog.open) {
    dialog.close();
  }
}

async function saveSettings(event: SubmitEvent) {
  event.preventDefault();
  if (saving || !state) return;

  const form = $<HTMLFormElement>("settings-form");
  const data = new FormData(form);
  const language = String(data.get("language") ?? state.language);
  const theme = String(data.get("theme") ?? state.theme);

  saving = true;
  const saveButton = $<HTMLButtonElement>("save-settings");
  const cancelButton = $<HTMLButtonElement>("cancel-settings");
  const closeButton = $<HTMLButtonElement>("settings-close");
  saveButton.disabled = true;
  cancelButton.disabled = true;
  closeButton.disabled = true;

  try {
    const next = await invoke<LauncherState>("save_settings", {
      args: { language, theme },
    });
    applyState(next);
    openSettings(false);
  } catch (error) {
    showToast(String(error));
  } finally {
    saving = false;
    saveButton.disabled = false;
    cancelButton.disabled = false;
    closeButton.disabled = false;
  }
}

async function boot() {
  createIcons({ icons: ICONS });

  try {
    applyState(await invoke<LauncherState>("get_launcher_state"));
  } catch (error) {
    showToast(String(error));
  }

  const dialog = $<HTMLDialogElement>("settings-dialog");
  $("settings-btn").addEventListener("click", () => openSettings(true));
  $("docs-btn").addEventListener("click", () => {
    void invoke("open_docs").catch((error) => showToast(String(error)));
  });
  $("settings-close").addEventListener("click", () => openSettings(false));
  $("cancel-settings").addEventListener("click", () => openSettings(false));
  $("settings-form").addEventListener("submit", (event) => {
    void saveSettings(event);
  });
  dialog.addEventListener("close", () => $("settings-btn").focus());
  dialog.addEventListener("cancel", (event) => {
    if (saving) event.preventDefault();
  });
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog && !saving) dialog.close();
  });
  darkQuery.addEventListener("change", () => {
    if (state?.theme === "system") applyTheme("system");
  });
}

void boot();
