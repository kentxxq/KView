import type { ExternalPreviewRequest } from "../types/external-preview";

export type ExternalPreviewDecision = "open" | "restore" | "close" | "update" | "ignore";

export interface ExternalPreviewDecisionContext {
  tabExists: boolean;
  activeTabMatches: boolean;
  samePath: boolean;
  windowVisible: boolean;
}

export function decideExternalPreviewRequest(
  request: Pick<ExternalPreviewRequest, "action" | "windowVisible">,
  context: ExternalPreviewDecisionContext,
): ExternalPreviewDecision {
  if (request.action === "toggle") {
    if (!context.tabExists) return "open";
    if (!request.windowVisible || !context.activeTabMatches) return "restore";
    return context.samePath ? "close" : "update";
  }
  if (!request.windowVisible || !context.tabExists || !context.activeTabMatches) return "ignore";
  return "update";
}
