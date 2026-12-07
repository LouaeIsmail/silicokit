#!/usr/bin/env node
/**
 * Chromium (Google Chrome headless @2x) visual preview and layout harness for SilicoKit.
 * Compiles tests/e2e/screenshot_entry.tsx using the workspace's Vite + React plugin, renders real
 * React 19 + @silicokit/ui + workbench.css in Chrome at 1280x800@2x and 980x720@2x across light &
 * dark themes, audits DOM horizontal overflow, and saves preview PNGs to the ignored .artifacts/e2e-screenshots/ directory.
 */
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build as viteBuild } from "vite";
import react from "@vitejs/plugin-react";

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(__dirname, "../..");
const OUT_DIR = resolve(REPO_ROOT, ".artifacts/e2e-screenshots");
const BUILD_DIR = "/tmp/silicokit-e2e-preview";
const CHROME_PROFILE = "/tmp/silicokit-chrome-e2e";
const CHROME_BIN = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

const SCENES = [
  { file: "01-welcome-light-1280x800@2x.png", scene: "welcome", theme: "light", w: 1280, h: 800, dpr: 2 },
  { file: "02-welcome-dark-1280x800@2x.png", scene: "welcome", theme: "dark", w: 1280, h: 800, dpr: 2 },
  { file: "03-models-install-sheet-light-1280x800@2x.png", scene: "models-sheet", theme: "light", w: 1280, h: 800, dpr: 2 },
  { file: "04-models-install-sheet-dark-1280x800@2x.png", scene: "models-sheet", theme: "dark", w: 1280, h: 800, dpr: 2 },
  { file: "05-experiment-light-1280x800@2x.png", scene: "experiment", theme: "light", w: 1280, h: 800, dpr: 2 },
  { file: "06-experiment-narrow-980x720@2x.png", scene: "experiment", theme: "light", w: 980, h: 720, dpr: 2 },
  { file: "07-results-tokens-light-1280x800@2x.png", scene: "results-tokens", theme: "light", w: 1280, h: 800, dpr: 2 },
  { file: "08-results-table-dark-1280x800@2x.png", scene: "results-table", theme: "dark", w: 1280, h: 800, dpr: 2 },
  { file: "09-assertions-dag-light-1280x800@2x.png", scene: "assertions-dag", theme: "light", w: 1280, h: 800, dpr: 2 },
  { file: "10-assistant-settings-dark-1280x800@2x.png", scene: "assistant-settings", theme: "dark", w: 1280, h: 800, dpr: 2 },
  { file: "11-narrow-welcome-dark-980x720@2x.png", scene: "welcome", theme: "dark", w: 980, h: 720, dpr: 2 },
];

mkdirSync(OUT_DIR, { recursive: true });
rmSync(BUILD_DIR, { recursive: true, force: true });
mkdirSync(BUILD_DIR, { recursive: true });
mkdirSync(CHROME_PROFILE, { recursive: true });

// 1. Bundle real SilicoKit screens + @silicokit/ui + tokens.css + workbench.css via Vite (IIFE for file://)
await viteBuild({
  configFile: false,
  root: REPO_ROOT,
  logLevel: "error",
  plugins: [react()],
  resolve: {
    alias: {
      "@silicokit/ui/tokens.css": resolve(REPO_ROOT, "packages/ui/src/tokens.css"),
      "@silicokit/ui": resolve(REPO_ROOT, "packages/ui/src/index.tsx"),
      "@silicokit/contracts": resolve(REPO_ROOT, "packages/contracts/src/index.ts"),
    },
  },
  define: {
    "process.env.NODE_ENV": JSON.stringify("production"),
  },
  build: {
    outDir: BUILD_DIR,
    emptyOutDir: true,
    cssCodeSplit: false,
    lib: {
      entry: resolve(__dirname, "screenshot_entry.tsx"),
      name: "SilicoKitVisualReview",
      formats: ["iife"],
      fileName: () => "bundle.js",
    },
  },
});

const builtFiles = readdirSync(BUILD_DIR);
const cssFile = builtFiles.find((f) => f.endsWith(".css"));
const cssText = cssFile ? readFileSync(resolve(BUILD_DIR, cssFile), "utf8") : "";
const jsText = readFileSync(resolve(BUILD_DIR, "bundle.js"), "utf8");

writeFileSync(
  resolve(BUILD_DIR, "index.html"),
  `<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>SilicoKit Visual Review</title>
    <style>${cssText}</style>
  </head>
  <body>
    <div id="root"></div>
    <script>${jsText}</script>
  </body>
</html>`,
  "utf8",
);

const results = [];
for (const item of SCENES) {
  const outPath = resolve(OUT_DIR, item.file);
  const url = `file://${resolve(BUILD_DIR, "index.html")}?scene=${item.scene}&theme=${item.theme}`;
  execFileSync(
    CHROME_BIN,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      `--user-data-dir=${CHROME_PROFILE}`,
      `--window-size=${item.w},${item.h}`,
      `--force-device-scale-factor=${item.dpr}`,
      "--virtual-time-budget=2000",
      `--screenshot=${outPath}`,
      url,
    ],
    { stdio: "pipe" },
  );
  const dom = execFileSync(
    CHROME_BIN,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      `--user-data-dir=${CHROME_PROFILE}`,
      `--window-size=${item.w},${item.h}`,
      "--virtual-time-budget=1500",
      "--dump-dom",
      url,
    ],
    { encoding: "utf8", stdio: ["pipe", "pipe", "pipe"], maxBuffer: 16 * 1024 * 1024 },
  );
  const swMatch = dom.match(/data-scroll-width="(\d+)"/);
  const iwMatch = dom.match(/data-inner-width="(\d+)"/);
  const scrollWidth = swMatch ? Number(swMatch[1]) : null;
  const innerWidth = iwMatch ? Number(iwMatch[1]) : null;
  const overflow = scrollWidth != null && innerWidth != null ? scrollWidth > innerWidth : false;
  results.push({ ...item, scrollWidth, innerWidth, overflow });
  console.log(`Captured ${item.file} (${item.w}x${item.h}@${item.dpr}x, overflow=${overflow}, sw=${scrollWidth}, iw=${innerWidth})`);
}

const brainDir = process.env.SILICOKIT_BRAIN_DIR;
if (brainDir) {
  for (const name of [
    "01-welcome-light-1280x800@2x.png",
    "02-welcome-dark-1280x800@2x.png",
    "04-models-install-sheet-dark-1280x800@2x.png",
    "07-results-tokens-light-1280x800@2x.png",
  ]) {
    copyFileSync(resolve(OUT_DIR, name), resolve(brainDir, name));
  }
}

writeFileSync(resolve(OUT_DIR, "capture-manifest.json"), JSON.stringify(results, null, 2));
console.log("All", results.length, "screenshots captured cleanly.");
