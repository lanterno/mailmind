import { createStore } from "./store";

// Settings' places, each a tab of its own: the accounts, how MailMind looks and behaves, its notifications and AI.
export type SettingsSection = "connections" | "preferences" | "notifications" | "ai";

export const settingsOpen = createStore(false);
export const settingsSection = createStore<SettingsSection>("connections");

// Settings, open at a place: its accounts unless another is named, as a link to AI's set-up names AI.
export function openSettings(section: SettingsSection = "connections") {
  settingsSection.set(section);
  settingsOpen.set(true);
}
