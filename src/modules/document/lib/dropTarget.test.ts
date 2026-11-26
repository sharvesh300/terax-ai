import { describe, expect, it, vi } from "vitest";
import { registerDocumentDrop, withDocumentDrops } from "./dropTarget";

describe("withDocumentDrops", () => {
  it("routes drops over an editor to it and everything else to the terminal", () => {
    const inner = {
      updateTarget: vi.fn(() => true),
      dropPath: vi.fn(() => true),
      clearTarget: vi.fn(),
    };
    const editor = {
      accepts: (x: number) => x < 100,
      hover: vi.fn(),
      drop: vi.fn(),
    };
    const unregister = registerDocumentDrop(editor);
    const target = withDocumentDrops(inner);

    expect(target.updateTarget(10, 10)).toBe(true);
    expect(editor.hover).toHaveBeenLastCalledWith(true);
    expect(inner.clearTarget).toHaveBeenCalled();
    expect(target.dropPath(["/a.png"], 10, 10)).toBe(true);
    expect(editor.drop).toHaveBeenCalledWith(["/a.png"], 10, 10);
    expect(editor.hover).toHaveBeenLastCalledWith(false);

    target.updateTarget(500, 10);
    expect(inner.updateTarget).toHaveBeenCalledWith(500, 10);
    target.dropPath(["/b"], 500, 10);
    expect(inner.dropPath).toHaveBeenCalledWith(["/b"], 500, 10);
    unregister();
    target.dropPath(["/c"], 10, 10);
    expect(inner.dropPath).toHaveBeenCalledWith(["/c"], 10, 10);
  });
});
