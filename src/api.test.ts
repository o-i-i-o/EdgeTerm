import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
  Channel: class {},
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(),
}));

import { setStartupCompatibilityMode } from "./api";

const deferred = <T>() => {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
};

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  invokeMock.mockReset();
});

describe("startup compatibility persistence", () => {
  it("serializes writes so an older pending value cannot land last", async () => {
    const first = deferred<void>();
    invokeMock
      .mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce(undefined);

    const older = setStartupCompatibilityMode(true);
    const newer = setStartupCompatibilityMode(false);
    await flush();

    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenLastCalledWith(
      "set_startup_compatibility_mode",
      { enabled: true },
    );

    first.resolve();
    await older;
    await newer;

    expect(invokeMock).toHaveBeenCalledTimes(2);
    expect(invokeMock).toHaveBeenLastCalledWith(
      "set_startup_compatibility_mode",
      { enabled: false },
    );
  });

  it("keeps saving the next value after a write fails", async () => {
    invokeMock
      .mockRejectedValueOnce(new Error("read-only config"))
      .mockResolvedValueOnce(undefined);

    const failed = setStartupCompatibilityMode(true);
    await expect(failed).rejects.toThrow("read-only config");
    await expect(setStartupCompatibilityMode(false)).resolves.toBeUndefined();

    expect(invokeMock).toHaveBeenCalledTimes(2);
    expect(invokeMock).toHaveBeenLastCalledWith(
      "set_startup_compatibility_mode",
      { enabled: false },
    );
  });
});
