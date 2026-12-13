import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  getSchedule,
  startSchedule,
  stopSchedule,
  type ScheduleSpec,
} from "./senderSchedule";
import { sendUnits, type SendOutcome } from "./senderSend";
import { useStore } from "./store";

vi.mock("./senderSend", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./senderSend")>()),
  sendUnits: vi.fn(),
}));
vi.mock("./store", () => ({
  useStore: { getState: vi.fn() },
}));

const spec: ScheduleSpec = {
  text: "uptime",
  ending: "lf",
  target: "current",
  sessionId: "A",
  every: 1,
  times: 0,
};

const outcome: SendOutcome = { sent: ["A"], skipped: [] };

const flush = async () => {
  // startSchedule's first tick reaches its first await after a few synchronous
  // steps; flushing microtasks is enough with a mocked sendUnits.
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

describe("sender schedule batching", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(useStore.getState).mockReturnValue({
      tabs: [
        {
          info: {
            id: "A",
            profileId: "A",
            name: "A",
            kind: "ssh",
            protocol: "ssh",
            address: "",
            color: null,
            supportsRemoteFiles: false,
          },
          state: "connected",
        },
      ],
    } as ReturnType<typeof useStore.getState>);
  });

  afterEach(() => {
    stopSchedule();
    vi.clearAllTimers();
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("does not schedule the next tick until the whole current batch settles", async () => {
    let finishFirst!: (value: SendOutcome) => void;
    const first = new Promise<SendOutcome>((resolve) => {
      finishFirst = resolve;
    });
    vi.mocked(sendUnits).mockReturnValueOnce(first);

    expect(startSchedule(spec)).toBeNull();
    await flush();
    expect(sendUnits).toHaveBeenCalledTimes(1);
    expect(getSchedule()?.nextAt).toBeNull();

    await vi.advanceTimersByTimeAsync(10_000);
    expect(sendUnits).toHaveBeenCalledTimes(1);

    finishFirst(outcome);
    await first;
    await flush();
    expect(getSchedule()?.sent).toBe(1);
    expect(getSchedule()?.nextAt).not.toBeNull();

    await vi.advanceTimersByTimeAsync(999);
    expect(sendUnits).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    await flush();
    expect(sendUnits).toHaveBeenCalledTimes(2);
  });

  it("does not rearm after stop even if the in-flight batch later settles", async () => {
    let finish!: (value: SendOutcome) => void;
    const pending = new Promise<SendOutcome>((resolve) => {
      finish = resolve;
    });
    vi.mocked(sendUnits).mockReturnValueOnce(pending);

    startSchedule(spec);
    await flush();
    expect(sendUnits).toHaveBeenCalledTimes(1);

    stopSchedule();
    finish(outcome);
    await pending;
    await flush();
    await vi.advanceTimersByTimeAsync(10_000);

    expect(sendUnits).toHaveBeenCalledTimes(1);
    expect(getSchedule()).toBeNull();
  });
});
