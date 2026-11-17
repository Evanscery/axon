// The app as a person uses it, from the first start. The tests run in order against one
// assistant: the wizard sets it up, the others use what it set.
import { expect, test, type Page } from "@playwright/test";

test.describe.configure({ mode: "serial" });

const FAKE = "http://127.0.0.1:8131";

const tab = (page: Page, name: string) => page.locator("nav button", { hasText: name }).click();
const section = (page: Page, heading: string | RegExp) =>
  page.locator("section.group", { has: page.locator("h2", { hasText: heading }) });

/** Nothing went wrong that the app would show. */
async function calm(page: Page) {
  await expect(page.locator(".problem, [role=alert]")).toHaveCount(0);
}

test("the wizard sets up the user's own model server", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Choose the model Axon thinks with" })).toBeVisible();
  const start = page.getByRole("button", { name: "Start" });
  await page.locator(".choices label", { hasText: "My own server" }).click();
  await expect(start).toBeDisabled();
  await page.getByLabel("Server address").fill(`${FAKE}/v1`);
  await page.getByLabel("Model name").fill("fake-model");
  await start.click();
  // Set up: the app opens on its briefs, empty for now.
  await expect(page.getByText(/Nothing to report yet/)).toBeVisible();
  await calm(page);
});

test("a conversation is answered through the model, in pieces", async ({ page }) => {
  await page.goto("/");
  await tab(page, "Chat");
  await expect(page.getByRole("heading", { name: "What can I do for you?" })).toBeVisible();
  await page.getByLabel("Message Axon").fill("hello there");
  await page.getByRole("button", { name: "Send" }).click();
  await expect(page.locator(".user").last()).toHaveText("hello there");
  await expect(page.locator(".assistant").last()).toContainText("Echo: hello there");
  await calm(page);
});

test("an MCP server's tools are connected and used in a conversation", async ({ page }) => {
  await page.goto("/");
  await tab(page, "Settings");
  const tools = section(page, "Connected tools");
  await expect(tools.getByText("No service connected yet.")).toBeVisible();
  await tools.getByRole("button", { name: "Connect a service" }).click();
  await tools.getByLabel("Server address").fill(`${FAKE}/mcp`);
  await expect(tools.getByLabel("Name")).toHaveAttribute("placeholder", "tools");
  await tools.getByLabel("Name").fill("notes");
  await tools.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(tools.getByText("Connected, 1 tool")).toBeVisible();

  await tab(page, "Chat");
  await page.getByLabel("Message Axon").fill("Please use the notes tool.");
  await page.getByRole("button", { name: "Send" }).click();
  const answer = page.locator(".assistant").last();
  await expect(answer).toContainText("The notes tool said: notes heard: from the chat");
  await expect(answer.locator(".steps")).toContainText("mcp.notes.echo");

  // Opened again, the conversation reads as it was written.
  await page.reload();
  await tab(page, "Chat");
  await expect(page.locator(".user").first()).toHaveText("hello there");
  await expect(page.locator(".user").last()).toHaveText("Please use the notes tool.");
  await calm(page);
});

test("a service that asks for a sign-in connects once the user agreed in the browser", async ({ page }) => {
  await page.goto("/");
  await tab(page, "Settings");
  const tools = section(page, "Connected tools");
  await tools.getByRole("button", { name: "Connect a service" }).click();
  await tools.getByLabel("Server address").fill(`${FAKE}/locked/mcp`);
  await tools.getByLabel("Name").fill("cloud");
  await tools.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(tools.getByText("The service asks you to sign in")).toBeVisible();

  // The service's page opens beside the app, agrees, and hands back to the app.
  const opened = page.waitForEvent("popup");
  await tools.getByRole("button", { name: "Sign in" }).click();
  const browser = await opened;
  await expect(browser.getByRole("heading", { name: /Signed in/ })).toBeVisible();
  await browser.close();
  await expect(tools.getByText("Connected, 1 tool")).toHaveCount(2);
  await calm(page);
});

test("the language changes everywhere at once", async ({ page }) => {
  await page.goto("/");
  await tab(page, "Settings");
  await section(page, "Language").getByRole("button", { name: "日本語" }).click();
  await expect(page.getByRole("heading", { name: "設定", exact: true })).toBeVisible();
  await expect(page.locator("nav")).toContainText("チャット");
  await expect(section(page, "接続したツール").getByText("接続済み、ツール 1 個").first()).toBeVisible();
  await section(page, "言語").getByRole("button", { name: "English" }).click();
  await expect(page.getByRole("heading", { name: "Settings", exact: true })).toBeVisible();
});

test("advanced settings show every part, and a change is kept as the user's", async ({ page }) => {
  await page.goto("/");
  await tab(page, "Settings");
  await page.getByText("Advanced settings").click();
  const mcp = page.locator("details", { has: page.locator("summary .id", { hasText: /^mcp$/ }) });
  await expect(mcp.locator("summary")).toContainText("Running");
  await mcp.locator("summary").click();
  const seconds = mcp.locator("label.field", { hasText: "Tool time limit (seconds)" });
  await seconds.locator("input").fill("30");
  await seconds.locator("input").press("Tab");
  await expect(seconds.getByText("set by you")).toBeVisible();

  await page.reload();
  await tab(page, "Settings");
  const again = page.locator("details", { has: page.locator("summary .id", { hasText: /^mcp$/ }) });
  await again.locator("summary").click();
  const field = again.locator("label.field", { hasText: "Tool time limit (seconds)" });
  await expect(field.locator("input")).toHaveValue("30");
  await expect(field).toContainText("Seconds a tool may take before its call is given up.");

  // Named and explained in the user's language too.
  await section(page, "Language").getByRole("button", { name: "日本語" }).click();
  await expect(again.locator("summary")).toContainText("接続したツール");
  const translated = again.locator("label.field", { hasText: "ツールの制限時間（秒）" });
  await expect(translated).toContainText("ツールの呼び出しをこの秒数であきらめます。");
  await section(page, "言語").getByRole("button", { name: "English" }).click();
  await calm(page);
});

test("the other pages open without trouble", async ({ page }) => {
  await page.goto("/");
  await tab(page, "Tasks");
  await expect(page.getByRole("heading", { name: "Tasks" })).toBeVisible();
  await tab(page, "Settings");
  await expect(section(page, "What Axon changed about how it works")).toBeVisible();
  await calm(page);
});
