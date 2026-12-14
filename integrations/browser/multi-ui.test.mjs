// Real Chromium UI + real independent CLI agents. Local synthetic tunnel only.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chromium } from "playwright";
import { spawn, execFileSync } from "node:child_process";
import { createInterface } from "node:readline";
import { mkdtempSync, rmSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createHash } from "node:crypto";

test(
  "guided UI: invitation, two signed agents, manual mission, files/results, revoke and stop",
  { timeout: 120000 },
  async () => {
    const python = process.env.PX_TEST_PYTHON || "python";
    const repo = resolve(import.meta.dirname, "../..");
    const fixture = spawn(
      python,
      [join(repo, "spec/tools/serve-multi-ui-fixture.py")],
      { cwd: repo, stdio: ["ignore", "pipe", "inherit"] },
    );
    const work = mkdtempSync(join(tmpdir(), "px-ui-agents-"));
    let browser;
    try {
      const lines = createInterface({ input: fixture.stdout });
      const info = await new Promise((resolve, reject) => {
        const timer = setTimeout(
          () => reject(Error("Fixture startup timed out")),
          20000,
        );
        lines.once("line", (line) => {
          clearTimeout(timer);
          try {
            resolve(JSON.parse(line));
          } catch (e) {
            reject(e);
          }
        });
        fixture.once("exit", (code) => {
          clearTimeout(timer);
          reject(Error("Fixture exited " + code));
        });
      });
      browser = await chromium.launch({ headless: true });
      const page = await browser.newPage();
      const errors = [];
      page.on("pageerror", (e) => errors.push(String(e)));
      await page.goto(info.url);
      await page.locator("#folder").fill(info.folder);
      await page.locator("#consent").check();
      await page.locator("#start").click();
      await page.locator("#session").waitFor({ state: "visible" });
      let address;
      const client = join(work, "proxtrace_agent.py");
      const keys = [join(work, "one.key"), join(work, "two.key")];
      function cli(index, action, payload) {
        const args = [
          client,
          "multi",
          action,
          "--address",
          address,
          "--key",
          keys[index],
        ];
        if (payload) args.push("--json", JSON.stringify(payload));
        const output = execFileSync(python, args, {
          encoding: "utf8",
          timeout: 15000,
        });
        return JSON.parse(
          output.slice(output.indexOf("status: 200") + "status: 200".length),
        )["result"];
      }
      for (let i = 0; i < 2; i++) {
        await page.locator("#add").click();
        await page.locator("#copy-dialog").waitFor({ state: "visible" });
        const invitation = await page.locator("#copy-text").inputValue();
        address = invitation.match(/URL : (\S+)/)[1];
        const ticket = invitation.match(/--invitation(?:=| )(\S+)/)[1];
        const download = await fetch(address + "/pxm1/client.py");
        assert.equal(download.status, 200);
        const bytes = Buffer.from(await download.arrayBuffer());
        assert.equal(
          createHash("sha256").update(bytes).digest("hex"),
          invitation.match(/hexdigest\(\)=='([0-9a-f]{64})'/)[1],
        );
        writeFileSync(client, bytes); // execute the downloaded client, not a repository-only copy
        execFileSync(python, [client, "keygen", "--key", keys[i]], {
          stdio: "ignore",
        });
        execFileSync(
          python,
          [
            client,
            "multi",
            "join",
            "--address",
            address,
            "--key",
            keys[i],
            "--name",
            "Agent " + (i + 1),
            "--invitation=" + ticket,
            "--wait-seconds",
            "0",
          ],
          { timeout: 10000 },
        );
        await page.locator("#copy-close").click();
        const pending = page
          .locator("#pending .card")
          .filter({ hasText: "Agent " + (i + 1) });
        await pending
          .getByRole("button", { name: "Autoriser cet agent", exact: true })
          .click();
        cli(i, "status");
        assert.equal(cli(i, "hello").grant.includes("write"), true);
      }
      await page
        .locator("#objective")
        .fill("Préparer deux textes indépendants puis lire leurs résultats.");
      const rows = page.locator("#drafts .card");
      await rows
        .nth(0)
        .getByLabel("Travail de la tâche 1", { exact: true })
        .fill("Préparer le texte");
      await rows
        .nth(1)
        .getByLabel("Travail de la tâche 2", { exact: true })
        .fill("Proposer le design");
      await rows
        .nth(0)
        .getByLabel("Fichier à créer pour la tâche 1", { exact: true })
        .fill("texte.md");
      await rows
        .nth(1)
        .getByLabel("Fichier à créer pour la tâche 2", { exact: true })
        .fill("design.md");
      await page.locator("#launch").click();
      await page.locator("#missions h3").first().waitFor();
      const tasks = [cli(0, "turn").task, cli(1, "turn").task];
      const oldAttempt = tasks[0].attempt;
      cli(0, "yield", {
        task: tasks[0].id,
        attempt: oldAttempt,
        seq: 1,
        summary: "Brouillon sauvegardé",
        next_step: "Créer le livrable du tour suivant",
      });
      await page.locator("#attention .attention-row").first().waitFor();
      await page
        .locator("#attention .attention-row")
        .first()
        .getByRole("button", { name: /Briefing/ })
        .click();
      await page.locator("#copy-dialog").waitFor({ state: "visible" });
      await page.waitForFunction(() =>
        document.getElementById("copy-text").value.includes("Brouillon"),
      );
      assert.match(await page.locator("#copy-text").inputValue(), /multi turn/);
      assert.match(await page.locator("#copy-text").inputValue(), /Brouillon/);
      await page.locator("#copy-close").click();
      tasks[0] = cli(0, "turn").task;
      assert.notEqual(tasks[0].attempt, oldAttempt);
      assert.equal(tasks[0].checkpoint.content.summary, "Brouillon sauvegardé");
      assert.notEqual(tasks[0].id, tasks[1].id);
      for (let i = 0; i < 2; i++) {
        const name = JSON.parse(tasks[i].resources)[0].slice(5);
        cli(i, "create", {
          task: tasks[i].id,
          attempt: tasks[i].attempt,
          path: name,
          text: "Travail réel " + i,
          operation: "op" + i,
        });
        cli(i, "result", {
          task: tasks[i].id,
          attempt: tasks[i].attempt,
          result: "Résultat réel " + i,
        });
        assert.equal(
          readFileSync(join(info.folder, name), "utf8"),
          "Travail réel " + i,
        );
      }
      // The UI polls; do not infer receipt merely from a click or HTTP dispatch.
      await page.getByText("Résultat réel 0", { exact: true }).waitFor();
      await page.getByText("Résultat réel 1", { exact: true }).waitFor();
      await page
        .locator("#missions")
        .getByRole("button", { name: "Lire le récapitulatif" })
        .click();
      await page.locator("#copy-dialog").waitFor({ state: "visible" });
      await page.waitForFunction(() =>
        document.getElementById("copy-text").value.includes("SHA-256"),
      );
      assert.match(await page.locator("#copy-text").inputValue(), /SHA-256/);
      await page.locator("#copy-close").click();
      page.on("dialog", (d) => d.accept());
      await page.locator("#website-template").click();
      const templateRows = page.locator("#drafts .card");
      assert.equal(await templateRows.count(), 4);
      const builder = await templateRows
        .nth(2)
        .getByLabel("Agent pour la tâche 3", { exact: true })
        .inputValue();
      const reviewer = await templateRows
        .nth(3)
        .getByLabel("Agent pour la tâche 4", { exact: true })
        .inputValue();
      assert.notEqual(builder, reviewer);
      assert.equal(
        await templateRows
          .nth(2)
          .locator("select[multiple] option:checked")
          .count(),
        2,
      );
      assert.equal(
        await templateRows
          .nth(3)
          .locator("select[multiple] option:checked")
          .count(),
        3,
      );
      assert.equal(await page.locator("#missions h3").count(), 1); // a template is not an executed mission
      await page
        .locator("#agents .card")
        .first()
        .getByRole("button", { name: "Révoquer", exact: true })
        .click();
      await page
        .locator("#agents")
        .getByText("Révoqué", { exact: true })
        .waitFor();
      await page.locator("#stop").click();
      await page.getByText(/Arrêt d’urgence activé/).waitFor();
      assert.deepEqual(errors, []);
      await page.locator("#quit").click();
    } finally {
      if (browser) await browser.close();
      fixture.kill();
      rmSync(work, { recursive: true, force: true });
    }
  },
);
