import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../api", () => ({
  sftpHome: vi.fn(),
  sftpList: vi.fn(),
  localHome: vi.fn(),
  localList: vi.fn(),
}));
vi.mock("../nativeDialog", () => ({ ask: vi.fn() }));
vi.mock("../platform", () => ({ IS_MAC: false, IS_WINDOWS: false }));
vi.mock("../i18n", () => ({
  t: (key: string) => key,
  useT: () => (key: string) => key,
}));
vi.mock("../store", () => ({
  useStore: (selector: (state: { theme: string }) => unknown) =>
    selector({ theme: "dark" }),
}));
vi.mock("./FileIcon", () => ({ FileIcon: () => null }));

import * as api from "../api";
import type { Tab } from "../store";
import type { DirListing, FileEntry } from "../types";
import { FtpPane } from "./FtpPane";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason: Error) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

interface ListRequest extends Deferred<DirListing> {
  sessionId: string;
  target: string;
}

const entry = (name: string): FileEntry => ({
  name,
  path: `/${name}`,
  isDir: false,
  isSymlink: false,
  size: 1,
  modified: null,
  permissions: null,
  owner: null,
  group: null,
});

const tabFor = (id: string): Tab => ({
  info: {
    id,
    profileId: id,
    name: id,
    kind: "sftp",
    protocol: "sftp",
    address: `${id}:22`,
    color: null,
    supportsRemoteFiles: true,
  },
  profile: { id, name: id, kind: "sftp" },
  number: 1,
  ordinal: 0,
  state: "connected",
  commandActivity: "idle",
  activityKind: "command",
  cols: 80,
  rows: 24,
  paneId: "pane",
});

describe("FtpPane remote listing generations", () => {
  let container: HTMLDivElement;
  let root: Root;
  let requests: ListRequest[];

  const remoteBrowser = () =>
    container.querySelectorAll<HTMLElement>(".ftp-file-browser")[0]!;
  const remotePathInput = () =>
    remoteBrowser().querySelector<HTMLInputElement>(".ftp-browser-path input")!;

  const render = async (id: string) => {
    await act(async () => {
      root.render(createElement(FtpPane, { tab: tabFor(id), active: true }));
    });
  };

  const openPath = async (path: string) => {
    const input = remotePathInput();
    await act(async () => {
      // Bypass React's patched value setter so the input event is observed.
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      )!.set!.call(input, path);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      input.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
      );
    });
  };

  const settle = async (
    request: ListRequest,
    outcome: "resolve" | "reject",
    value: DirListing | Error,
  ) => {
    await act(async () => {
      if (outcome === "resolve") request.resolve(value as DirListing);
      else request.reject(value as Error);
      await request.promise.catch(() => undefined);
    });
  };

  beforeEach(() => {
    vi.clearAllMocks();
    requests = [];
    vi.mocked(api.sftpHome).mockResolvedValue("/home");
    vi.mocked(api.localHome).mockResolvedValue("/local");
    vi.mocked(api.localList).mockResolvedValue({
      path: "/local",
      entries: [],
    });
    vi.mocked(api.sftpList).mockImplementation((sessionId, target) => {
      const pending = deferred<DirListing>();
      requests.push({ ...pending, sessionId, target });
      return pending.promise;
    });
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
  });

  it("ignores a stale success for path, draft, entries and selection", async () => {
    await render("A");
    const initial = requests[0]!;
    await openPath("/second");
    const second = requests[1]!;

    await settle(second, "resolve", {
      path: "/second",
      entries: [entry("new.txt")],
    });
    const row = remoteBrowser().querySelector<HTMLElement>(".ftp-file-row")!;
    await act(async () => {
      row.dispatchEvent(new MouseEvent("click", { bubbles: true, button: 0 }));
    });
    expect(row.getAttribute("aria-selected")).toBe("true");

    await settle(initial, "resolve", {
      path: "/old",
      entries: [entry("old.txt")],
    });

    expect(remotePathInput().value).toBe("/second");
    expect(
      [...remoteBrowser().querySelectorAll(".ftp-file-name")].map(
        (name) => name.textContent,
      ),
    ).toContain("new.txt");
    expect(remoteBrowser().textContent).not.toContain("old.txt");
    expect(
      remoteBrowser()
        .querySelector(".ftp-file-row")
        ?.getAttribute("aria-selected"),
    ).toBe("true");
    expect(
      remoteBrowser().querySelector(".ftp-browser-message.is-error"),
    ).toBeNull();
  });

  it("ignores stale errors and does not clear the newest request's loading state", async () => {
    await render("A");
    const initial = requests[0]!;
    await openPath("/second");
    const second = requests[1]!;

    await settle(initial, "reject", new Error("old failure"));

    expect(
      remoteBrowser().querySelector(".ftp-browser-message.is-error"),
    ).toBeNull();
    expect(remoteBrowser().textContent).toContain("Loading…");

    await settle(second, "reject", new Error("new failure"));

    expect(
      remoteBrowser().querySelector(".ftp-browser-message.is-error")
        ?.textContent,
    ).toContain("new failure");
    expect(remoteBrowser().textContent).not.toContain("Loading…");
  });

  it("does not start the delayed initial home list after a newer path request", async () => {
    const home = deferred<string>();
    vi.mocked(api.sftpHome).mockReturnValueOnce(home.promise);
    await render("A");

    await openPath("/wanted");
    expect(requests.map((request) => request.target)).toEqual(["/wanted"]);

    await settle(requests[0]!, "resolve", {
      path: "/wanted",
      entries: [],
    });
    await act(async () => {
      home.resolve("/home");
      await home.promise;
    });

    expect(api.sftpList).toHaveBeenCalledTimes(1);
    expect(api.sftpList).toHaveBeenCalledWith("A", "/wanted");
    expect(remotePathInput().value).toBe("/wanted");
  });

  it("invalidates an old session's response after the pane changes session id", async () => {
    await render("A");
    const old = requests[0]!;

    await render("B");
    const current = requests.find((request) => request.sessionId === "B")!;
    await settle(current, "resolve", {
      path: "/B",
      entries: [entry("b.txt")],
    });
    await settle(old, "reject", new Error("A is late"));

    expect(remotePathInput().value).toBe("/B");
    expect(remoteBrowser().textContent).toContain("b.txt");
    expect(remoteBrowser().textContent).not.toContain("a.txt");
    expect(
      remoteBrowser().querySelector(".ftp-browser-message.is-error"),
    ).toBeNull();
  });
});
