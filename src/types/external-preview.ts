export type ExternalPreviewSource = "arke" | "quicklook";
export type ExternalPreviewAction = "toggle" | "switch";

export interface ExternalPreviewRequest {
  source: ExternalPreviewSource;
  action: ExternalPreviewAction;
  path: string;
  windowVisible: boolean;
  windowRevealed: boolean;
}

export type ExternalPipeState = "listening" | "occupied" | "failed" | "disabled";

export interface ExternalPipeStatus {
  pipeName: string;
  state: ExternalPipeState;
  message: string | null;
}

export interface ExternalPreviewStatus {
  arke: ExternalPipeStatus;
  quicklook: ExternalPipeStatus;
}
