import { describe, expect, it } from "vite-plus/test";
import {
  confirmExternalPreviewChange,
  decideExternalPreviewRequest,
  externalPreviewForcesReadOnly,
  externalPreviewNeedsDirtyGuard,
  isOwnedArkePreviewForPath,
  isReusableLocalPreviewTab,
  shouldFallbackExternalPreviewSave,
  shouldInterceptArkePreviewSpace,
  shouldRevealExternalPreview,
} from "../../src/services/external-preview";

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

describe("external preview edit policy", () => {
  it("Arke 来源不强制只读，QuickLook 来源保持只读", () => {
    expect(externalPreviewForcesReadOnly("arke")).toBe(false);
    expect(externalPreviewForcesReadOnly("quicklook")).toBe(true);
  });

  it("Arke 可编辑 Monaco 编辑器保留空格输入，只读编辑器与普通输入框按既有规则处理", () => {
    expect(shouldInterceptArkePreviewSpace({ editableTarget: true, monacoTarget: true, readOnly: false })).toBe(false);
    expect(shouldInterceptArkePreviewSpace({ editableTarget: true, monacoTarget: true, readOnly: true })).toBe(true);
    expect(shouldInterceptArkePreviewSpace({ editableTarget: true, monacoTarget: false, readOnly: false })).toBe(false);
    expect(shouldInterceptArkePreviewSpace({ editableTarget: true, monacoTarget: false, readOnly: true })).toBe(false);
    expect(shouldInterceptArkePreviewSpace({ editableTarget: false, monacoTarget: false, readOnly: false })).toBe(true);
  });

  it("仅在未保存修改会因关闭或更换路径丢失时要求保存确认", () => {
    expect(externalPreviewNeedsDirtyGuard("close", true, false)).toBe(true);
    expect(externalPreviewNeedsDirtyGuard("close", false, false)).toBe(false);
    expect(externalPreviewNeedsDirtyGuard("restore", true, true)).toBe(true);
    expect(externalPreviewNeedsDirtyGuard("update", true, true)).toBe(true);
    expect(externalPreviewNeedsDirtyGuard("restore", true, false)).toBe(false);
    expect(externalPreviewNeedsDirtyGuard("update", true, false)).toBe(false);
    expect(externalPreviewNeedsDirtyGuard("open", true, true)).toBe(false);
    expect(externalPreviewNeedsDirtyGuard("ignore", true, true)).toBe(false);
  });

  it("同路径优先识别可复用的普通可编辑标签，并识别需转为普通标签的 Arke 预览", () => {
    const path = "C:\\work\\a.txt";
    const localTab = { state: { file: { source: "local", path } } };
    expect(isReusableLocalPreviewTab(localTab, path)).toBe(true);
    expect(isReusableLocalPreviewTab({ ...localTab, logMode: true }, path)).toBe(false);
    expect(isReusableLocalPreviewTab({ ...localTab, externalPreviewSource: "arke" }, path)).toBe(false);
    expect(isReusableLocalPreviewTab({ state: { file: { source: "local", path: "C:\\work\\b.txt" } } }, path)).toBe(
      false,
    );
    expect(isOwnedArkePreviewForPath({ ...localTab, externalPreviewSource: "arke" }, path)).toBe(true);
    expect(isOwnedArkePreviewForPath({ ...localTab, externalPreviewSource: "quicklook" }, path)).toBe(false);
    expect(isOwnedArkePreviewForPath(localTab, path)).toBe(false);
  });

  it("关闭保存确认弹窗或保存失败时中止外部预览切换和关闭，且无需确认时不打扰用户", async () => {
    let asked = 0;
    const abort = async () => {
      asked++;
      return false;
    };
    const accept = async () => {
      asked++;
      return true;
    };
    await expect(confirmExternalPreviewChange("close", true, false, abort)).resolves.toBe(false);
    await expect(confirmExternalPreviewChange("update", true, true, abort)).resolves.toBe(false);
    expect(asked).toBe(2);
    await expect(confirmExternalPreviewChange("close", true, false, accept)).resolves.toBe(true);
    await expect(confirmExternalPreviewChange("restore", true, false, abort)).resolves.toBe(true);
    expect(asked).toBe(3);
  });

  it("仅 Arke 外部预览的首次写入失败会回退到系统另存为，另存失败不再循环", () => {
    expect(shouldFallbackExternalPreviewSave({ saveAs: false, allowFallback: true, source: "arke" })).toBe(true);
    expect(shouldFallbackExternalPreviewSave({ saveAs: false, allowFallback: true, source: "quicklook" })).toBe(false);
    expect(shouldFallbackExternalPreviewSave({ saveAs: false, allowFallback: true, source: null })).toBe(false);
    expect(shouldFallbackExternalPreviewSave({ saveAs: true, allowFallback: true, source: "arke" })).toBe(false);
    expect(shouldFallbackExternalPreviewSave({ saveAs: false, allowFallback: false, source: "arke" })).toBe(false);
  });
});
