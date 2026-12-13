import * as api from "./api";
import { fontStack } from "./fonts";
import { commandHistory } from "./history";
import { t } from "./i18n";
import { IS_WINDOWS } from "./platform";
import { useStore, type HostKeyPrompt, type Tab } from "./store";
import type { TerminalController } from "./terminal";
import {
  disposeController,
  getBaseController,
  getController,
  setController,
} from "./terminalRegistry";
import { getTmux, setTmux } from "./tmuxRegistry";
import { isFileSession, type SessionInfo, type SessionProfile } from "./types";

/**
 * Line written into a terminal when its session ends, however it ended. The
 * ended terminal takes Enter as Reconnect (see `TerminalController.filterKey`).
 * A function rather than a constant so the wording follows the current UI
 * language at write time.
 */
export const sessionClosedNotice = (): string =>
  `\r\n\x1b[33m${t("[session closed]")}\x1b[0m ${t(
    "Press Enter to reconnect.",
  )}\r\n`;

function newSessionId(): string {
  if (typeof crypto?.randomUUID === "function") return crypto.randomUUID();
  return `s-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
}

function pendingSessionInfo(id: string, profile: SessionProfile): SessionInfo {
  const name = profile.name || profile.host || profile.portName || "session";

  let protocol: string;
  let address: string;
  if (profile.kind === "ssh") {
    protocol = "ssh";
    address = `${profile.host || "localhost"}:${profile.port ?? 22}`;
  } else if (profile.kind === "telnet") {
    protocol = "telnet";
    address = `${profile.host || "localhost"}:${profile.port ?? 23}`;
  } else if (profile.kind === "sftp") {
    protocol = "sftp";
    address = `${profile.host || "localhost"}:${profile.port ?? 22}`;
  } else if (profile.kind === "ftp") {
    protocol = "ftp";
    address = `${profile.host || "localhost"}:${profile.port ?? 21}`;
  } else if (profile.kind === "serial") {
    protocol = "serial";
    address = `${profile.portName || "-"}@${profile.baudRate ?? 115_200}`;
  } else {
    protocol = "shell";
    address = profile.shell || "default shell";
  }

  return {
    id,
    profileId: profile.id || null,
    name,
    kind: profile.kind,
    protocol,
    address,
    color: profile.color ?? null,
    supportsRemoteFiles:
      profile.kind === "ssh"
        ? profile.autoSftp !== false
        : isFileSession(profile.kind),
  };
}

/** Tabs whose open_session call has not replied yet; see `connectSession`. */
const pendingConnects = new Set<string>();

/**
 * The history bucket a session's commands belong to, so suggestions can
 * prefer commands seen on the same host. Resolved per call because the tab's
 * info is refined once the backend connects.
 */
function historyHost(id: string): string {
  const tab = useStore.getState().tabs.find((item) => item.info.id === id);
  return tab ? `${tab.info.protocol}:${tab.info.address}` : "";
}

/**
 * Waits between attempts when a session refuses input because its command
 * queue is full; short enough not to be felt as typing latency.
 */
const WRITE_RETRY_DELAYS = [20, 60, 150];

/** Sessions already told that input could not be queued; see below. */
const writeBusyNotified = new Set<string>();

/**
 * Writes terminal input, retrying while the session's command queue is full.
 * The backend refuses a write instead of blocking the event loop when its
 * queue is full (see `dispatch` in session/mod.rs), so without a retry a
 * burst of typing or a paste would be dropped in silence. Once the queue
 * stays full the user is told, once per busy spell rather than per keystroke.
 */
async function writeSessionInput(
  id: string,
  data: string,
  route?: { ownerId: string; write(text: string): Promise<void> },
): Promise<void> {
  for (let attempt = 0; ; attempt += 1) {
    try {
      if (route) await route.write(data);
      else await api.writeSession(id, data);
      writeBusyNotified.delete(id);
      return;
    } catch {
      if (attempt >= WRITE_RETRY_DELAYS.length) {
        if (!writeBusyNotified.has(id)) {
          writeBusyNotified.add(id);
          getController(id)?.writeText(
            `\r\n\x1b[33m${t("[input not sent: session is busy]")}\x1b[0m\r\n`,
          );
        }
        return;
      }
      await new Promise((resolve) =>
        setTimeout(resolve, WRITE_RETRY_DELAYS[attempt]),
      );
    }
  }
}

/**
 * Returns the terminal for a session, creating it if needed. Wiring lives here
 * rather than in the React component so a terminal can exist before anything
 * renders.
 *
 * xterm and its addons are the largest thing the application loads and no
 * session needs them until one is opened, so they arrive with the first
 * terminal instead of with the window.
 */
export async function ensureController(
  id: string,
  route?: { ownerId: string; write(text: string): Promise<void> },
): Promise<TerminalController | null> {
  const existing = getBaseController(id);
  if (existing) return existing;

  const { TerminalController } = await import("./terminal");
  // A second caller may have finished while this one waited for the module.
  const raced = getBaseController(id);
  if (raced) return raced;
  // The tab can be closed while xterm is loading. Do not resurrect an
  // invisible controller after closeTab already disposed the old registry entry.
  if (!route && !useStore.getState().tabs.some((tab) => tab.info.id === id)) {
    return null;
  }

  const ownerId = route?.ownerId ?? id;
  const controller = new TerminalController(
    id,
    {
      onData: (data) => void writeSessionInput(id, data, route),
      onCommand: (command) =>
        commandHistory.record(command, historyHost(ownerId)),
      onCommandState: (state, kind) => {
        const store = useStore.getState();
        if (state === "running") store.markCommandStarted(ownerId, kind);
        else if (state === "complete")
          store.markCommandCompleted(ownerId, kind);
        else store.clearCommandActivity(ownerId);
      },
      suggest: (input) => commandHistory.suggest(input, historyHost(ownerId)),
      forgetSuggestion: (command) => commandHistory.remove(command),
      onReconnect: () => void reconnectSession(ownerId),
      onResize: (cols, rows) => {
        if (route) return;
        useStore.getState().setSize(id, cols, rows);
        void api.resizeSession(id, cols, rows).catch(() => undefined);
      },
    },
    useStore.getState().bufferFontSize,
    useStore.getState().terminalScrollback,
    useStore.getState().theme,
    fontStack(
      "mono",
      useStore.getState().bufferFontFamily,
      useStore.getState().symbolFontFamilies,
      useStore.getState().systemMonoFamily,
    ),
    useStore.getState().terminalBackgroundImageUrl &&
      !useStore.getState().compatibilityMode
      ? useStore.getState().terminalBackgroundOpacity
      : 100,
    useStore.getState().compatibilityMode,
  );
  controller.setSuggestions(useStore.getState().suggestionsEnabled);
  controller.setRightClickAction(useStore.getState().rightClickAction);
  controller.setPasteWarning(useStore.getState().pasteWarning);
  controller.setCopyOnSelect(useStore.getState().copyOnSelect);
  controller.setProgramClipboard(useStore.getState().programClipboard);
  // A program's first clipboard write of the session asks (OSC 52); a later
  // one replaces the text of a prompt still open.
  controller.onConfirmClipboardWrite((text) =>
    useStore.getState().setClipboardPrompt({ sessionId: id, text }),
  );
  // A paste that would submit several commands stops here and asks; App
  // renders the dialog and pastes it once the user agrees.
  controller.onConfirmPaste((text) =>
    useStore.getState().setPastePrompt({ sessionId: id, text }),
  );
  setController(id, controller);
  const profile = useStore
    .getState()
    .tabs.find((tab) => tab.info.id === id)?.profile;
  if (!route && (profile?.kind === "local" || profile?.kind === "ssh")) {
    const { TmuxSession } = await import("./tmux");
    if (getBaseController(id) === controller) {
      setTmux(id, new TmuxSession(id, controller));
    }
  }
  return controller;
}

/**
 * Opens a session. The id is minted here and the terminal is created *before*
 * the backend connects, so output emitted during login (an SSH banner, a
 * shell's first prompt) always has somewhere to land.
 *
 * `reuseSessionId` puts the new session on that session's SSH connection
 * instead of dialling one of its own; see `duplicateTab`.
 */
export async function openSession(
  profile: SessionProfile,
  reuseSessionId?: string,
): Promise<string | null> {
  const id = newSessionId();
  useStore
    .getState()
    .addTab(pendingSessionInfo(id, profile), profile, "connecting");
  if (!isFileSession(profile.kind)) {
    try {
      const controller = await ensureController(id);
      if (!controller) return null;
      if (!useStore.getState().tabs.some((tab) => tab.info.id === id)) {
        if (getBaseController(id) === controller) disposeController(id);
        return null;
      }
      // The shell can print its first prompt within milliseconds of opening.
      // xterm would parse it on the default 80x24 grid, and a fit afterwards
      // does not reflow the cursor's line, so a long prompt stayed wrapped at
      // 80 columns with the cursor short of its end. Nothing is connected
      // until the pane has sized the grid.
      await controller.whenSized();
      // The tab may have been closed while it waited for a pane size.
      if (!useStore.getState().tabs.some((tab) => tab.info.id === id))
        return null;
    } catch (error) {
      // A failed terminal/tmux chunk import must settle the optimistic tab
      // instead of rejecting through a `void openSession(...)` caller and
      // leaving it stuck in "connecting".
      if (useStore.getState().tabs.some((tab) => tab.info.id === id)) {
        failSession(id, String(error));
      } else {
        disposeController(id);
      }
      return null;
    }
  }
  return connectSession(id, profile, reuseSessionId);
}

export async function duplicateTab(id: string): Promise<string | null> {
  const store = useStore.getState();
  const tab = store.tabs.find((item) => item.info.id === id);
  if (!tab) return null;
  // The duplicate belongs beside its original, which need not be in the pane
  // the user last worked in; openSession opens into the active one.
  store.setActivePane(tab.paneId);
  // The backend holds a session's SSH transport once it is connected and
  // takes another channel for any session that asks (a gone connection is
  // simply dialled again); local shells, telnet, serial and FTP have no
  // transport to share either way.
  const sharesConnection =
    tab.state === "connected" &&
    (tab.info.kind === "ssh" || tab.info.kind === "sftp");
  return openSession(tab.profile, sharesConnection ? tab.info.id : undefined);
}

/**
 * Split Right / Split Down: opens another session of the tab's profile in
 * a new pane beside the tab's own — what a terminal's split means (iTerm2,
 * Windows Terminal, VS Code's terminal), since one session cannot show in
 * two places. The profile is the tab's own copy, secrets included, so a
 * saved password or passphrase is not asked for again.
 */
export async function splitSession(
  id: string,
  side: "right" | "down",
): Promise<string | null> {
  const tmux = getTmux(id);
  if (tmux?.snapshot()) {
    await tmux.split(side).catch(() => undefined);
    return id;
  }
  const store = useStore.getState();
  const tab = store.tabs.find((item) => item.info.id === id);
  if (!tab) return null;
  // The new pane becomes the active one, which is where openSession opens.
  store.splitPane(tab.paneId, side);
  return openSession(tab.profile);
}

/**
 * Disconnects a tab's session but keeps the tab, its terminal and its
 * scrollback, so `reconnectSession` can bring it back in place. The backend
 * does not echo a "closed" state for a close it was asked for (see
 * `emit_state` in session/mod.rs), so the tab is marked here.
 */
export async function disconnectSession(id: string): Promise<void> {
  const tab = useStore.getState().tabs.find((item) => item.info.id === id);
  // The backend reports "connected" as soon as the session task starts,
  // which can land before open_session's own reply. Closing in that window
  // would let the late reply mark the tab connected again over a session
  // that is already gone, so wait for the connect to settle first.
  if (!tab || tab.state !== "connected" || pendingConnects.has(id)) return;

  let failure: string | null = null;
  await api.closeSession(id).catch((e) => {
    failure = String(e);
  });

  const store = useStore.getState();
  const current = store.tabs.find((item) => item.info.id === id);
  // The tab may have been closed meanwhile, or the session may have ended on
  // its own while the close was in flight; either way there is nothing left
  // to mark.
  if (!current || current.state !== "connected") return;

  store.applyState(id, "closed", failure ?? "Disconnected");
  // The backend stays silent for a close it was asked for, so echo the same
  // notice into the terminal that a peer-initiated close gets (see App.tsx).
  getController(id)?.writeText(sessionClosedNotice());
}

/**
 * Reconnects a tab whose session ended — by `disconnectSession`, a failed
 * connection, or the peer going away — reusing its terminal so the earlier
 * output stays in the scrollback. Resolves like `openSession`.
 */
export function reconnectSession(id: string): Promise<string | null> {
  const tab = useStore.getState().tabs.find((item) => item.info.id === id);
  if (!tab || (tab.state !== "closed" && tab.state !== "error")) {
    return Promise.resolve(null);
  }
  return connectSession(id, tab.profile);
}

/**
 * The one-button behaviour of a tab's power toggle: a live session is
 * disconnected, an ended one is reconnected, and a session still connecting
 * is left alone.
 *
 * Keyboard focus goes back to the terminal: the Session panel's power button
 * would otherwise keep it (and drop it to the body once it disables itself
 * while connecting), so the reconnected shell needed another click before it
 * took keys (issue #67).
 */
export function toggleSessionConnection(id: string): void {
  const tab = useStore.getState().tabs.find((item) => item.info.id === id);
  if (!tab) return;
  getController(id)?.focus();
  if (tab.state === "connected") void disconnectSession(id);
  else if (tab.state !== "connecting") void reconnectSession(id);
}

/**
 * Connects the backend session behind an existing tab. Resolves to the tab id
 * once the tab has something to show — a live session, or a changed host key
 * waiting on the user — and to null when the connection failed or the tab
 * was closed meanwhile.
 */
async function connectSession(
  id: string,
  profile: SessionProfile,
  reuseSessionId?: string,
): Promise<string | null> {
  useStore.getState().applyState(id, "connecting");

  // The decoder for the profile's encoding must be in place before the
  // first byte of the banner arrives; a reconnect may carry a re-edited
  // profile, so it is set on every connect.
  getController(id)?.setEncoding(profile.encoding);
  getController(id)?.setBackspace(profile.backspace);

  // A local shell is created on the pane's size, not on the backend's
  // 80x24 default: a shell that lays its first prompt out for 80 columns
  // while the terminal is wider redraws it a row too high on the resize
  // that follows (clearing the line above).
  const opening = useStore.getState().tabs.find((item) => item.info.id === id);
  const cols = opening?.cols ?? 80;
  const rows = opening?.rows ?? 24;

  pendingConnects.add(id);
  try {
    const outcome = await api.openSession(
      profile,
      id,
      reuseSessionId,
      cols,
      rows,
    );

    // The user may close the optimistic tab while SSH is still negotiating.
    // In that case close the newly-created backend session immediately.
    const connectedStore = useStore.getState();
    const tab = connectedStore.tabs.find((item) => item.info.id === id);
    if (!tab) {
      if (outcome.status === "connected") {
        await api.closeSession(id).catch(() => undefined);
      }
      return null;
    }

    if (outcome.status === "hostKeyChanged") {
      // Nothing was opened. Park the tab on the refusal and let the user
      // decide in the host key dialog, which reconnects on accept.
      const { change } = outcome;
      failSession(id, change.message);
      connectedStore.setHostKeyPrompt({ sessionId: id, profile, change });
      return id;
    }

    const { info } = outcome;
    connectedStore.updateTabInfo(id, info);
    connectedStore.applyState(id, "connected");

    // The pane was fitted while the backend was still connecting, so its
    // first resize command could not be delivered. Re-send the current size.
    if (!isFileSession(info.kind)) {
      void api.resizeSession(id, tab.cols, tab.rows).catch(() => undefined);
    }
    return id;
  } catch (e) {
    const message = String(e);
    if (useStore.getState().tabs.some((tab) => tab.info.id === id)) {
      failSession(id, message);
    } else {
      disposeController(id);
    }
    return null;
  } finally {
    pendingConnects.delete(id);
  }
}

/** Marks a tab's connection as failed and echoes why into its terminal. */
function failSession(id: string, message: string): void {
  const store = useStore.getState();
  store.applyState(id, "error", message);
  // eslint-disable-next-line no-control-regex -- stripping control bytes is the point
  const terminalMessage = message.replace(/[\x00-\x1f\x7f]/g, " ");
  getController(id)?.writeText(
    `\r\n\x1b[31m${t("[connection failed: {message}]", {
      message: terminalMessage,
    })}\x1b[0m ${t("Press Enter to retry.")}\r\n`,
  );
}

/**
 * Accepts the key a host now presents — replacing every known_hosts entry for
 * it — and reconnects the tab that was refused. Rejects when known_hosts could
 * not be updated; a failure of the reconnect itself shows on the tab.
 */
export async function acceptHostKey(prompt: HostKeyPrompt): Promise<void> {
  await api.acceptHostKey(prompt.change);
  const store = useStore.getState();
  store.setHostKeyPrompt(null);
  if (!store.tabs.some((tab) => tab.info.id === prompt.sessionId)) return;
  getController(prompt.sessionId)?.writeText(
    `\r\n[accepted new host key ${prompt.change.fingerprint}; reconnecting]\r\n`,
  );
  void connectSession(prompt.sessionId, prompt.profile);
}

// --- Filer: reveal the shell's working directory ----------------------------

let localHostname: Promise<string> | null = null;

function firstLabel(host: string): string {
  return host.toLowerCase().split(".")[0];
}

/**
 * Whether an OSC 7 host names this machine. A remote shell the user ssh'd
 * into by hand from a local tab reports its own host, and that directory
 * must not be looked for in the local Filer.
 */
async function isThisHost(host: string): Promise<boolean> {
  if (host === "" || host === "localhost") return true;
  localHostname ??= api.localHostname().catch(() => "");
  const mine = await localHostname;
  return mine !== "" && firstLabel(host) === firstLabel(mine);
}

/** `/C:/Users/me` from a Windows shell's OSC 7 URL → `C:\Users\me`. */
function localPathFromUrlPath(path: string): string {
  if (!IS_WINDOWS) return path;
  const drive = /^\/([A-Za-z]:)(\/.*)?$/.exec(path);
  if (!drive) return path;
  return `${drive[1]}${(drive[2] ?? "/").replace(/\//g, "\\")}`;
}

/**
 * Where the tab's shell is right now. An SSH shell's own OSC report wins
 * (exact even inside sudo or a nested shell), then the server is asked
 * (`session_cwd`; Linux hosts). A local shell is asked through the OS
 * first — exact, and needing no shell setup — with its OSC report as the
 * fallback where the OS cannot be asked (Windows).
 */
async function shellCwd(tab: Tab): Promise<string> {
  const id = tab.info.id;
  const tmux = getTmux(id);
  if (tmux?.snapshot()) return tmux.cwd();
  const reported = getController(id)?.reportedCwd ?? null;
  if (tab.info.kind === "ssh") {
    if (reported) return reported.path;
    return api.sessionCwd(id);
  }
  try {
    return await api.sessionCwd(id);
  } catch (error) {
    if (reported && (await isThisHost(reported.host))) {
      return localPathFromUrlPath(reported.path);
    }
    throw error;
  }
}

/**
 * Points the Filer at the directory the session's shell is in — ⌘J /
 * Ctrl+Shift+J, the terminal's context menu and the Filer's locate button
 * all land here. One query per request; nothing follows the shell around.
 */
export async function revealCwdInFiler(id: string): Promise<void> {
  const tab = useStore.getState().tabs.find((item) => item.info.id === id);
  // Only a connected shell or SSH session has a working directory to ask for.
  if (!tab || tab.state !== "connected") return;
  if (tab.info.kind !== "local" && tab.info.kind !== "ssh") return;
  // An SSH session with auto-SFTP off has no remote pane to reveal it in;
  // the path would otherwise be looked for on this machine instead.
  if (tab.info.kind === "ssh" && !tab.info.supportsRemoteFiles) return;
  const path = await shellCwd(tab).catch(() => null);
  if (path !== null) useStore.getState().revealInFiler(id, path);
}
