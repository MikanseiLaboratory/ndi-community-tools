import { invoke } from "@tauri-apps/api/core";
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
  subtitle: string;
  settings: string;
  save: string;
  language: string;
  theme: string;
  version: string;
  launch: string;
  launching: string;
  unavailable: string;
  unsupportedOs: string;
  close: string;
  themeSystem: string;
  themeLight: string;
  themeDark: string;
  tagline: string;
};

type LauncherState = {
  language: string;
  theme: string;
  suiteVersion: string;
  labels: Labels;
  tools: ToolCard[];
};

type Visual = { accent: string; icon: string };

const VISUALS: Record<string, Visual> = {
  "studio-monitor": {
    accent: "#4f9dff",
    icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M8 20h8M12 16.5V20"/><path d="M7 11.5l2.7-2.7 2.4 2.4 4.9-4.9"/></svg>`,
  },
  "test-patterns": {
    accent: "#f16aa8",
    icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><rect x="3.5" y="5" width="17" height="14" rx="2"/><path d="M8 5v14M12 5v14M16 5v14M3.5 10h17M3.5 14h17"/></svg>`,
  },
  "access-manager": {
    accent: "#49c9a1",
    icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><path d="M12 3l7 3v5c0 4.4-2.9 8.2-7 10-4.1-1.8-7-5.6-7-10V6l7-3Z"/><path d="M9 12l2.1 2.1L15.5 10"/></svg>`,
  },
  "screen-capture": {
    accent: "#f0aa4b",
    icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8M12 17v4"/><circle cx="12" cy="10.5" r="2.2"/></svg>`,
  },
};

let state: LauncherState | null = null;
const launching = new Set<string>();
let toastTimer = 0;

function $(id: string): HTMLElement {
  const element = document.getElementById(id);
  if (!element) throw new Error(`missing #${id}`);
  return element;
}

function applyTheme(theme: string) {
  if (theme === "system") {
    delete document.documentElement.dataset.theme;
  } else {
    document.documentElement.dataset.theme = theme;
  }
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
  $("title-text").textContent = labels.title;
  $("subtitle-text").textContent = labels.subtitle;
  $("settings-btn").setAttribute("aria-label", labels.settings);
  $("settings-title").textContent = labels.settings;
  $("language-label").textContent = labels.language;
  $("theme-label").textContent = labels.theme;
  $("save-settings").textContent = labels.save;
  $("settings-close").setAttribute("aria-label", labels.close);
  $("tagline").textContent = labels.tagline;
  const themeSelect = $("theme-select") as HTMLSelectElement;
  themeSelect.options[0].text = labels.themeSystem;
  themeSelect.options[1].text = labels.themeLight;
  themeSelect.options[2].text = labels.themeDark;
}

function renderTools(tools: ToolCard[]) {
  const grid = $("tool-grid");
  grid.innerHTML = "";
  for (const tool of tools) {
    const visual = VISUALS[tool.id] ?? {
      accent: "#8b94a5",
      icon: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><rect x="5" y="5" width="14" height="14" rx="3"/></svg>`,
    };
    const button = document.createElement("button");
    button.type = "button";
    button.className = "tool-card";
    button.style.setProperty("--accent", visual.accent);
    button.dataset.tool = tool.id;
    const launchable = tool.enabled && tool.available && !launching.has(tool.id);
    button.disabled = !launchable;
    if (!tool.enabled) {
      button.classList.add("is-unavailable");
    } else if (!tool.available) {
      button.classList.add("is-missing");
    }

    const icon = document.createElement("span");
    icon.className = "tool-icon";
    icon.setAttribute("aria-hidden", "true");
    icon.innerHTML = visual.icon;
    const copy = document.createElement("span");
    copy.className = "tool-copy";
    const name = document.createElement("span");
    name.className = "tool-name";
    name.textContent = tool.title;
    const description = document.createElement("span");
    description.className = "tool-description";
    description.textContent = tool.description;
    const meta = document.createElement("span");
    meta.className = "tool-meta";
    meta.textContent = launching.has(tool.id)
      ? (state?.labels.launching ?? "Launching…")
      : !tool.enabled
        ? (tool.platformNote ?? state?.labels.unavailable ?? "Unavailable")
        : !tool.available
          ? (state?.labels.unavailable ?? "Tool binary not found")
          : `v${tool.version}`;
    copy.append(name, description, meta);
    const arrow = document.createElement("span");
    arrow.className = "tool-arrow";
    arrow.setAttribute("aria-hidden", "true");
    arrow.textContent = "→";
    button.append(icon, copy, arrow);

    if (launchable) {
      button.addEventListener("click", async () => {
        launching.add(tool.id);
        renderTools(state?.tools ?? []);
        try {
          await invoke("launch_tool", { toolId: tool.id });
          window.setTimeout(() => {
            launching.delete(tool.id);
            if (state) renderTools(state.tools);
          }, 2500);
        } catch (error) {
          launching.delete(tool.id);
          showToast(String(error));
          if (state) renderTools(state.tools);
        }
      });
    }
    grid.appendChild(button);
  }
}

function applyState(next: LauncherState) {
  state = next;
  applyTheme(next.theme);
  renderLabels(next.labels);
  renderTools(next.tools);
  $("footer-version").textContent = `${next.labels.version} ${next.suiteVersion}`;
  (document.getElementById("language-select") as HTMLSelectElement).value = next.language;
  (document.getElementById("theme-select") as HTMLSelectElement).value = next.theme;
}

function openSettings(open: boolean) {
  $("settings-backdrop").hidden = !open;
  if (open && state) {
    (document.getElementById("language-select") as HTMLSelectElement).value = state.language;
    (document.getElementById("theme-select") as HTMLSelectElement).value = state.theme;
  }
}

async function boot() {
  try {
    applyState(await invoke<LauncherState>("get_launcher_state"));
  } catch (error) {
    showToast(String(error));
  }

  $("settings-btn").addEventListener("click", () => openSettings(true));
  $("settings-close").addEventListener("click", () => openSettings(false));
  $("settings-backdrop").addEventListener("click", (event) => {
    if (event.target === $("settings-backdrop")) openSettings(false);
  });
  $("save-settings").addEventListener("click", async () => {
    const language = (document.getElementById("language-select") as HTMLSelectElement).value;
    const theme = (document.getElementById("theme-select") as HTMLSelectElement).value;
    try {
      applyState(await invoke<LauncherState>("save_settings", { args: { language, theme } }));
      openSettings(false);
    } catch (error) {
      showToast(String(error));
    }
  });
}

void boot();
