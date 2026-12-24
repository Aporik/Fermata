import solid from "@solidjs/vite-plugin";
import { defineConfig, type Plugin } from "vite-plus";

const generated = ["src/desktop/bindings.ts"];

// Vite erases type-only imports before resolving modules, so only runtime imports reach this hook.
function rejectDesktopModules(): Plugin {
  let desktop: string;
  return {
    name: "fermata:reject-desktop-modules",
    enforce: "pre",
    configResolved(config) {
      desktop = `${config.root}/src/desktop/`;
    },
    async resolveId(source, importer, options) {
      const resolved = await this.resolve(source, importer, { ...options, skipSelf: true });
      if (source.startsWith("@tauri-apps/") || resolved?.id.startsWith(desktop)) {
        this.error(`The UI preview cannot load desktop module "${source}" from ${importer}`);
      }
      return resolved;
    },
  };
}

// index.html loads src/<mode>/main.tsx, so a build without a mode fails instead of picking a source.
// Vite awaits the page's assets before its scripts, so while it reads the preloaded font, a script
// that does not resolve would be an unhandled rejection. This fails the build before that.
function requireEntry(mode: string): Plugin {
  return {
    name: "fermata:require-entry",
    apply: "build",
    async buildStart() {
      const entry = `/src/${mode}/main.tsx`;
      if (!(await this.resolve(entry))) this.error(`The mode "${mode}" has no ${entry}`);
    },
  };
}

export default defineConfig(({ mode }) => ({
  build: { outDir: `dist/${mode}` },
  fmt: { ignorePatterns: generated },
  lint: { ignorePatterns: generated, options: { typeAware: true, typeCheck: true } },
  optimizeDeps: { exclude: ["@ui-sdk/core"] },
  plugins: [requireEntry(mode), solid(), mode === "preview" && rejectDesktopModules()],
}));
