import type { ExternalPreviewRequest } from "../types/external-preview";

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
