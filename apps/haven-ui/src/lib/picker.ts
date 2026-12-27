import { isTauriRuntime } from "./ipc";

/**
 * Open a native OS folder selection dialog via `tauri-plugin-dialog`.
 * Returns `null` when cancelled or outside Tauri runtime (browser preview).
 */
export async function pickDirectory(title?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  try {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({
      directory: true,
      multiple: false,
      title,
    });
    return typeof selected === "string" ? selected : null;
  } catch {
    return null;
  }
}

/**
 * Open a native OS file selection dialog via `tauri-plugin-dialog`.
 * Returns `null` when cancelled or outside Tauri runtime (browser preview).
 */
export async function pickFile(title?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  try {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({
      directory: false,
      multiple: false,
      title,
    });
    return typeof selected === "string" ? selected : null;
  } catch {
    return null;
  }
}
