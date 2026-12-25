import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "../../..");
const rootRequire = createRequire(path.join(repoRoot, "package.json"));

const viteEntryPath = path.join(path.dirname(rootRequire.resolve("vite/package.json")), "dist/node/index.js");
const reactPluginPath = rootRequire.resolve("@vitejs/plugin-react");

const { defineConfig } = await import(pathToFileURL(viteEntryPath).href);
const { default: react } = await import(pathToFileURL(reactPluginPath).href);

const backendUrl = process.env.PAN115_BACKEND_URL || "http://127.0.0.1:18780";
const uiPort = Number(process.env.PAN115_UI_PORT || 5175);

const proxy = Object.fromEntries(
  ["/admin", "/play", "/api", "/healthz", "/health", "/config", "/events", "/actions"].map((prefix) => [
    prefix,
    {
      target: backendUrl,
      changeOrigin: true,
    },
  ]),
);

export default defineConfig({
  root: here,
  logLevel: "info",
  resolve: {
    alias: {
      react: path.dirname(rootRequire.resolve("react/package.json")),
      "react-dom": path.dirname(rootRequire.resolve("react-dom/package.json")),
      "@crawler-media/plugin-ui-sdk": path.join(repoRoot, "packages/plugin-ui-sdk/src/index.ts"),
      "@crawler-media/plugin-ui-kit/style.css": path.join(repoRoot, "packages/plugin-ui-kit/src/style.css"),
      "@crawler-media/plugin-ui-kit": path.join(repoRoot, "packages/plugin-ui-kit/src/index.tsx"),
    },
  },
  plugins: [
    react(),
    {
      name: "pan115-standalone-root-rewrite",
      configureServer(server) {
        server.middlewares.use((req, _res, next) => {
          if (req.url === "/" || req.url === "/index.html") {
            req.url = "/standalone.html";
          }
          next();
        });
      },
    },
  ],
  server: {
    host: "127.0.0.1",
    port: uiPort,
    open: false,
    fs: {
      allow: [repoRoot],
    },
    proxy,
  },
});
