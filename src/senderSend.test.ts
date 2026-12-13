import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import * as api from "./api";
import { newStopSignal, sendUnits, type SendOutcome } from "./senderSend";

vi.mock("./api", () => ({ writeSession: vi.fn() }));
vi.mock("./terminalRegistry", () => ({
  getController: vi.fn(() => undefined),
}));
vi.mock("./tmuxRegistry", () => ({ getTmux: vi.fn(() => undefined) }));

const flush = async () => {
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
};

describe("sendUnits session completion", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("keeps a slow session busy and waits for it before rejecting the batch", async () => {
    let releaseSlow!: () => void;
    const slowWrite = new Promise<void>((resolve) => {
      releaseSlow = resolve;
    });
    vi.mocked(api.writeSession).mockImplementation(async (id) => {
      if (id === "fast") throw new Error("fast write failed");
      await slowWrite;
    });

    const stop = newStopSignal();
    let settled = "pending";
    const first = sendUnits(["fast", "slow"], ["command\n"], "lf", stop).then(
      (outcome) => {
        settled = "fulfilled";
        return outcome;
      },
      (error: unknown) => {
        settled = "rejected";
        throw error;
      },
    );
    // Attach the rejection expectation before advancing timers so the batch's
    // eventual rejection is never reported as unhandled.
    const rejection = expect(first).rejects.toThrow("fast write failed");

    await vi.waitFor(() => expect(api.writeSession).toHaveBeenCalledTimes(2));
    await flush();
    expect(settled).toBe("pending");

    // The failed session's own flag is already released, but the slow session
    // must still be skipped by another send while its write is in flight.
    vi.mocked(api.writeSession).mockResolvedValue(undefined);
    await expect(sendUnits(["fast"], ["again\n"], "lf", stop)).resolves.toEqual(
      { sent: ["fast"], skipped: [] },
    );
    await expect(sendUnits(["slow"], ["again\n"], "lf", stop)).resolves.toEqual(
      { sent: [], skipped: ["slow"] },
    );
    expect(settled).toBe("pending");

    releaseSlow();
    await rejection;
    expect(settled).toBe("rejected");

    // Once every session has settled, all flags are gone.
    vi.mocked(api.writeSession).mockResolvedValue(undefined);
    await expect(
      sendUnits(["fast", "slow"], ["last\n"], "lf", stop),
    ).resolves.toMatchObject({ sent: ["fast", "slow"], skipped: [] });
  });

  it("stops unwritten lines at the next line boundary", async () => {
    const stop = newStopSignal();
    const writes: string[] = [];
    vi.mocked(api.writeSession).mockImplementation(async (_id, unit) => {
      writes.push(unit);
      stop.stop();
    });

    const outcome: SendOutcome = await sendUnits(
      ["A"],
      ["first\n", "second\n"],
      "lf",
      stop,
    );

    expect(writes).toEqual(["first\n"]);
    expect(outcome.sent).toEqual(["A"]);
  });
});
