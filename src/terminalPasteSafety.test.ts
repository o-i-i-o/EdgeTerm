import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./platform", () => ({
  IS_MAC: false,
  IS_WINDOWS: false,
}));

import { TerminalController } from "./terminal";

const controllers: TerminalController[] = [];

function createController() {
  const controller = new TerminalController(
    "paste-safety-test",
    {
      onData() {},
      onResize() {},
      onCommand() {},
      onCommandState() {},
      suggest: () => [],
      forgetSuggestion() {},
      onReconnect() {},
    },
    13,
    100,
  );
  controllers.push(controller);
  vi.spyOn(controller, "writePaste").mockImplementation(() => {});
  return controller;
}

afterEach(() => {
  for (const controller of controllers.splice(0)) controller.dispose();
});

describe("terminal paste safety", () => {
  it("confirms terminal control sequences even when ordinary warnings are off", () => {
    const controller = createController();
    controller.setPasteWarning(false);
    const confirm = vi.fn();
    controller.onConfirmPaste(confirm);
    const text = "ok\x1b[201~rm -rf /";

    controller.paste(text);

    expect(confirm).toHaveBeenCalledWith(text);
    expect(controller.writePaste).not.toHaveBeenCalled();
  });

  it("strips controls when no confirmer is wired instead of pasting them silently", () => {
    const controller = createController();
    controller.setPasteWarning(false);

    controller.paste("ok\x00!\x1b[201~");

    expect(controller.writePaste).toHaveBeenCalledWith("ok![201~");
    const pasted = vi.mocked(controller.writePaste).mock.calls[0][0];
    expect(
      [...pasted].every((char) => {
        const code = char.codePointAt(0) ?? 0;
        return code >= 0x20 && code !== 0x7f && !(code >= 0x80 && code <= 0x9f);
      }),
    ).toBe(true);
  });

  it("leaves an ordinary single-line paste unchanged", () => {
    const controller = createController();
    controller.setPasteWarning(false);

    controller.paste("systemctl status edge-term");

    expect(controller.writePaste).toHaveBeenCalledWith(
      "systemctl status edge-term",
    );
  });
});
