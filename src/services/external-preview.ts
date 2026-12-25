import type { ExternalPreviewRequest, ExternalPreviewSource } from "../types/external-preview";

export type ExternalPreviewDecision = "open" | "restore" | "close" | "update" | "ignore";

export interface ExternalPreviewDecisionContext {
  tabExists: boolean;
  activeTabMatches: boolean;
  samePath: boolean;
  windowVisible: boolean;
}

export function decideExternalPreviewRequest(
  request: Pick<ExternalPreviewRequest, "source" | "action" | "windowVisible">,
  context: ExternalPreviewDecisionContext,
): ExternalPreviewDecision {
  if (request.action === "toggle") {
    if (!context.tabExists) return "open";
    if (!request.windowVisible || !context.activeTabMatches) return "restore";
    return request.source === "arke" || context.samePath ? "close" : "update";
  }
  if (!request.windowVisible || !context.tabExists || !context.activeTabMatches) return "ignore";
  return "update";
}

export function shouldRevealExternalPreview(
  request: Pick<ExternalPreviewRequest, "action" | "windowRevealed">,
  decision: ExternalPreviewDecision,
): boolean {
  return (
    request.action === "toggle" &&
    !request.windowRevealed &&
    (decision === "open" || decision === "restore" || decision === "update")
  );
}

export function externalPreviewForcesReadOnly(source: ExternalPreviewSource): boolean {
  return source !== "arke";
}

export interface ReusablePreviewTab {
  externalPreviewSource?: ExternalPreviewSource;
  logMode?: boolean;
  state: {
    file: { source: string; path: string } | null;
  };
}

export function isReusableLocalPreviewTab(tab: ReusablePreviewTab, path: string): boolean {
  return (
    !tab.externalPreviewSource && !tab.logMode && tab.state.file?.source === "local" && tab.state.file.path === path
  );
}

export function isOwnedArkePreviewForPath(tab: ReusablePreviewTab, path: string): boolean {
  return tab.externalPreviewSource === "arke" && tab.state.file?.source === "local" && tab.state.file.path === path;
}

export function shouldInterceptArkePreviewSpace(input: {
  editableTarget: boolean;
  monacoTarget: boolean;
  readOnly: boolean;
}): boolean {
  if (!input.editableTarget) return true;
  return input.monacoTarget && input.readOnly;
}

export function externalPreviewNeedsDirtyGuard(
  decision: ExternalPreviewDecision,
  dirty: boolean,
  pathChanged: boolean,
): boolean {
  if (!dirty) return false;
  if (decision === "close") return true;
  return (decision === "restore" || decision === "update") && pathChanged;
}

export async function confirmExternalPreviewChange(
  decision: ExternalPreviewDecision,
  dirty: boolean,
  pathChanged: boolean,
  confirmDirty: () => Promise<boolean>,
): Promise<boolean> {
  if (!externalPreviewNeedsDirtyGuard(decision, dirty, pathChanged)) return true;
  return confirmDirty();
}

export function shouldFallbackExternalPreviewSave(input: {
  saveAs: boolean;
  allowFallback: boolean;
  source: ExternalPreviewSource | null;
}): boolean {
  return !input.saveAs && input.allowFallback && input.source === "arke";
}
