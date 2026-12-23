import { desktopInvoke as invoke } from "./desktop-api";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { recordDiagnostic } from "./diagnostics";
import type { ExternalPreviewRequest } from "../types/external-preview";

interface DesktopLifecycleHandlers {
  onPaths: (paths: string[]) => void | Promise<void>;
  onSpaceOpenPath?: (path: string | null) => void | Promise<void>;
  onExternalPreviews?: (requests: ExternalPreviewRequest[]) => void | Promise<void>;
  onWindowCloseRequested: () => void | Promise<void>;
  onDragStateChange: (active: boolean) => void;
  onOpenFile?: () => void | Promise<void>;
  onOpenAbout: () => void | Promise<void>;
  onCloseTab?: () => void | Promise<void>;
  onNextTab?: () => void;
  onPreviousTab?: () => void;
}

export async function initializeDesktopLifecycle(handlers: DesktopLifecycleHandlers) {
  const unlisteners: UnlistenFn[] = [];

  const consumePendingPaths = async () => {
    const paths = await invoke<string[]>("take_pending_paths");
    if (paths.length) await handlers.onPaths(paths);
  };

  const consumePendingSpaceOpen = async () => {
    const request = await invoke<{ path: string | null } | null>("take_pending_space_open");
    if (request && handlers.onSpaceOpenPath) await handlers.onSpaceOpenPath(request.path);
  };

  const consumePendingExternalPreviews = async () => {
    const requests = await invoke<ExternalPreviewRequest[]>("take_pending_external_previews");
    if (requests.length) await handlers.onExternalPreviews?.(requests);
  };
  let externalPreviewQueue = Promise.resolve();
  const consumeExternalPreviews = () => {
    externalPreviewQueue = externalPreviewQueue.then(consumePendingExternalPreviews).catch(() => {
      recordDiagnostic("lifecycle", "pending-request-failed");
    });
    return externalPreviewQueue;
  };

  const consumePendingAbout = async () => {
    const requested = await invoke<boolean>("take_pending_about");
    if (requested) await handlers.onOpenAbout();
  };

  const consumeEvent = (consume: () => Promise<void>) => () => {
    void consume().catch(() => recordDiagnostic("lifecycle", "pending-request-failed"));
  };

  try {
    unlisteners.push(await listen("about-requested", consumeEvent(consumePendingAbout)));
    unlisteners.push(await listen("open-requested", consumeEvent(consumePendingPaths)));
    unlisteners.push(await listen("space-open-path-changed", consumeEvent(consumePendingSpaceOpen)));
    unlisteners.push(await listen("external-preview-requested", () => void consumeExternalPreviews()));
    unlisteners.push(await listen("space-open-close-requested", handlers.onWindowCloseRequested));
    if (handlers.onOpenFile) unlisteners.push(await listen("menu-open-file", handlers.onOpenFile));
    if (handlers.onCloseTab) unlisteners.push(await listen("menu-close-tab", handlers.onCloseTab));
    if (handlers.onNextTab) unlisteners.push(await listen("menu-next-tab", handlers.onNextTab));
    if (handlers.onPreviousTab) unlisteners.push(await listen("menu-previous-tab", handlers.onPreviousTab));
    unlisteners.push(
      await getCurrentWebview().onDragDropEvent(async (event) => {
        if (event.payload.type === "over") {
          handlers.onDragStateChange(true);
        } else if (event.payload.type === "drop") {
          handlers.onDragStateChange(false);
          await handlers.onPaths(event.payload.paths);
        } else {
          handlers.onDragStateChange(false);
        }
      }),
    );
    unlisteners.push(
      await getCurrentWindow().onCloseRequested(async (event) => {
        event.preventDefault();
        await handlers.onWindowCloseRequested();
      }),
    );

    await consumePendingPaths();
    await consumePendingSpaceOpen();
    await consumeExternalPreviews();
    await consumePendingAbout();
  } catch (cause) {
    for (const unlisten of unlisteners) unlisten();
    throw cause;
  }

  return () => {
    for (const unlisten of unlisteners) unlisten();
  };
}
