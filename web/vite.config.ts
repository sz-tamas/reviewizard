import { fileURLToPath } from "node:url";
import { defineConfig, loadEnv } from "vite";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import babel from "@rolldown/plugin-babel";
import tailwindcss from "@tailwindcss/vite";

// React Compiler via Babel (plugin-react has had no `babel` option since v6); target "18" needs react-compiler-runtime.
// Not the native `react({ compiler: true })`: DiffView's memo comparator is tuned against this compiler's bailouts.
const reactCompiler = babel({
  presets: [reactCompilerPreset({ target: "18" })],
});

// The frontend is served separately; dev proxies API requests to Rust.
export default defineConfig(({ command, mode }) => {
  const env = loadEnv(mode, process.cwd(), "REVIEWIZARD_");
  const frontendPort = Number(env.REVIEWIZARD_FRONTEND_PORT);
  const backendPort = Number(env.REVIEWIZARD_BACKEND_PORT);
  if (command === "serve") {
    for (const [name, port] of [
      ["REVIEWIZARD_FRONTEND_PORT", frontendPort],
      ["REVIEWIZARD_BACKEND_PORT", backendPort],
    ] as const) {
      if (!Number.isInteger(port) || port < 1 || port > 65535) {
        throw new Error(`Set ${name} in mise.toml to a port between 1 and 65535.`);
      }
    }
  }

  return {
    plugins: [tailwindcss(), react(), reactCompiler],
    resolve: {
      alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
    },
    build: {
      outDir: "dist",
      emptyOutDir: true,
    },
    server: {
      port: frontendPort,
      strictPort: true,
      proxy: {
        "/api": env.REVIEWIZARD_API_URL || `http://127.0.0.1:${backendPort}`,
      },
    },
    preview: {
      port: frontendPort,
      strictPort: true,
    },
  };
});
