import { describe, expect, it } from "vite-plus/test";
import { decideExternalPreviewRequest, shouldRevealExternalPreview } from "../../src/services/external-preview";

const context = (overrides: Partial<Parameters<typeof decideExternalPreviewRequest>[1]> = {}) => ({
  tabExists: true,
  activeTabMatches: true,
  samePath: true,
  windowVisible: true,
  ...overrides,
});

describe("external preview request decisions", () => {
  it("opens when the source has no preview tab", () => {
    expect(
      decideExternalPreviewRequest(
        { source: "arke", action: "toggle", windowVisible: false },
        context({ tabExists: false, activeTabMatches: false, samePath: false }),
      ),
    ).toBe("open");
  });

  it("restores instead of closing when the window was hidden or minimized", () => {
    expect(decideExternalPreviewRequest({ source: "arke", action: "toggle", windowVisible: false }, context())).toBe(
      "restore",
    );
  });

  it("restores when the source tab is not active", () => {
    expect(
      decideExternalPreviewRequest(
        { source: "arke", action: "toggle", windowVisible: true },
        context({ activeTabMatches: false }),
      ),
    ).toBe("restore");
  });

  it("closes only the visible active preview with the same file", () => {
    expect(decideExternalPreviewRequest({ source: "arke", action: "toggle", windowVisible: true }, context())).toBe(
      "close",
    );
  });

  it("Arke 切换选中文件后再次按空格仍关闭当前预览", () => {
    expect(
      decideExternalPreviewRequest(
        { source: "arke", action: "toggle", windowVisible: true },
        context({ samePath: false }),
      ),
    ).toBe("close");
  });

  it("QuickLook 切换文件时仍更新当前预览", () => {
    expect(
      decideExternalPreviewRequest(
        { source: "quicklook", action: "toggle", windowVisible: true },
        context({ samePath: false }),
      ),
    ).toBe("update");
  });

  it("ignores switch requests from inactive, hidden, or closed sources", () => {
    expect(
      decideExternalPreviewRequest(
        { source: "arke", action: "switch", windowVisible: true },
        context({ activeTabMatches: false }),
      ),
    ).toBe("ignore");
    expect(decideExternalPreviewRequest({ source: "arke", action: "switch", windowVisible: false }, context())).toBe(
      "ignore",
    );
    expect(
      decideExternalPreviewRequest(
        { source: "arke", action: "switch", windowVisible: true },
        context({ tabExists: false, activeTabMatches: false }),
      ),
    ).toBe("ignore");
  });

  it("updates the visible active preview on switch", () => {
    expect(decideExternalPreviewRequest({ source: "arke", action: "switch", windowVisible: true }, context())).toBe(
      "update",
    );
  });
});

describe("external preview reveal decisions", () => {
  it("reveals each non-close Toggle once when the backend did not already reveal it", () => {
    for (const decision of ["open", "restore", "update"] as const) {
      expect(shouldRevealExternalPreview({ action: "toggle", windowRevealed: false }, decision)).toBe(true);
    }
  });

  it("does not reveal when the backend already revealed the window or on close/ignore", () => {
    expect(shouldRevealExternalPreview({ action: "toggle", windowRevealed: true }, "open")).toBe(false);
    expect(shouldRevealExternalPreview({ action: "toggle", windowRevealed: true }, "restore")).toBe(false);
    expect(shouldRevealExternalPreview({ action: "toggle", windowRevealed: false }, "close")).toBe(false);
    expect(shouldRevealExternalPreview({ action: "toggle", windowRevealed: false }, "ignore")).toBe(false);
  });

  it("never reveals or re-displays a Switch", () => {
    expect(shouldRevealExternalPreview({ action: "switch", windowRevealed: false }, "update")).toBe(false);
  });
});
