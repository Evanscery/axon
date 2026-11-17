// End-to-end: the built UI in Chromium, against the devserver (the real host, without
// llama.cpp) and the stand-ins of tests/e2e/fake.mjs. Offline. `npm run e2e` after
// `npm run build` and `cargo build -p axon-devserver`.
import { defineConfig } from "@playwright/test";

const data = "target/e2e-data";

export default defineConfig({
  testDir: "tests/e2e",
  // One assistant behind all tests, set up by the first.
  workers: 1,
  fullyParallel: false,
  timeout: 60_000,
  expect: { timeout: 15_000 },
  reporter: process.env.CI ? [["list"], ["html", { open: "never", outputFolder: "target/e2e-report" }]] : "list",
  outputDir: "target/e2e-results",
  use: { baseURL: "http://127.0.0.1:8130", locale: "en-US", trace: "retain-on-failure" },
  webServer: [
    { command: "node tests/e2e/fake.mjs", url: "http://127.0.0.1:8131/health", reuseExistingServer: false },
    {
      command: `rm -rf ${data} && target/debug/axon-devserver --dir ${data} --port 8130 --ui dist --locale en`,
      url: "http://127.0.0.1:8130/",
      reuseExistingServer: false,
      timeout: 60_000,
    },
  ],
});
