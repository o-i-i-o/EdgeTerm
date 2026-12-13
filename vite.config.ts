import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;
// @ts-expect-error process is a nodejs global
const targetIsMac: boolean = process.platform === "darwin";
// @ts-expect-error process is a nodejs global
const targetIsWindows: boolean = process.platform === "win32";

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [react()],

  // Keyboard shortcuts follow platform-specific flows (⌘ on macOS, Alt
  // elsewhere; see src/shortcuts.ts) and the window chrome differs per
  // platform (see src/components/MenuBar.tsx). Tauri builds the frontend on
  // the target OS, so the platform is fixed at build time and the other
  // platforms' branches are eliminated from the bundle.
  define: {
    __EDGETERM_MAC__: JSON.stringify(targetIsMac),
    __EDGETERM_WINDOWS__: JSON.stringify(targetIsWindows),
  },

  build: {
    // The file-icon chunk contains the complete Material SVG set and is
    // loaded only when a Filer needs it. Main/application chunks stay below
    // the default 500 kB warning; this threshold covers that lazy asset pack.
    chunkSizeWarningLimit: 1200,
    rollupOptions: {
      output: {
        // Keep the rarely changing terminal/icon engines out of the main
        // application chunk. Both are already loaded on demand where possible;
        // this also makes the remaining bundle sizes explicit.
        manualChunks(id) {
          if (!id.includes("node_modules")) return undefined;
          if (id.includes("@xterm/")) return "terminal-vendor";
          if (id.includes("material-icon-theme")) return "file-icons";
          if (id.includes("zmodem.js")) return "zmodem";
          if (id.includes("react") || id.includes("zustand")) {
            return "react-vendor";
          }
          return undefined;
        },
      },
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
