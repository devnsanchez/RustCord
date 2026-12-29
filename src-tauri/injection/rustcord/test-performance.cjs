// node build.mjs puis node --test test-performance.cjs. HTML local sans entrée ni réseau.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");

test("Coût des lots de mutations et isolation des menus et messages", {
    skip: !process.env.TEST_CHROMIUM && "Définir TEST_CHROMIUM pour utiliser Chromium sans interface"
}, async () => {
    const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
    const browser = await chromium.launch({ executablePath: process.env.TEST_CHROMIUM, headless: true });
    try {
        const page = await browser.newPage({ serviceWorkers: "block" });
        const errors = [];
        page.on("pageerror", e => errors.push(e.message));
        await page.route("**/*", route => route.request().url() === "https://discord.com/test"
            ? route.fulfill({ contentType:"text/html", body:"<!doctype html><main></main>" })
            : route.abort());
        await page.goto("https://discord.com/test");
        await page.addScriptTag({ content: readFileSync(join(__dirname, "dist/menus.js"), "utf8") });
        const cases = await page.evaluate(async () => {
            const main = document.querySelector("main");
            const list = document.createElement("section");
            const chat = document.createElement("section");
            chat.dataset.listId = "chat-messages";
            main.replaceChildren(list, chat);
            await Promise.resolve();

            // Compter les parcours plutôt que d'imposer un délai dépendant du PC.
            const closest = Element.prototype.closest;
            const queryAll = Element.prototype.querySelectorAll;
            let ancestors = 0, sidebars = 0;
            Element.prototype.closest = function (selector) {
                ancestors++;
                return closest.call(this, selector);
            };
            Element.prototype.querySelectorAll = function (selector) {
                if (selector.startsWith("[data-settings-sidebar-item]")) sidebars++;
                return queryAll.call(this, selector);
            };
            try {
                const rows = Array.from({length:100}, () => document.createElement("div"));
                list.append(...rows);
                await Promise.resolve();
                const visible = ancestors;
                ancestors = 0;
                chat.append(...rows);
                await Promise.resolve();
                const ignored = ancestors;

                const dialog = document.createElement("div");
                dialog.setAttribute("role", "dialog");
                dialog.innerHTML = "<nav>" + "<div><a data-settings-sidebar-item>Plugins</a></div>".repeat(60) + "</nav>";
                main.append(dialog);
                await Promise.resolve();
                const scans = sidebars;
                const translated = [...dialog.querySelectorAll("a")].filter(el => el.textContent === "Extensions").length;

                // Un seul lot, avec déplacement dans les deux sens et menu sous une zone ignorée.
                const panel = document.createElement("div");
                panel.className = "vc-settings-tab";
                panel.textContent = "Stream";
                const hidden = panel.cloneNode(true);
                const menu = document.createElement("div");
                menu.setAttribute("role", "menu");
                chat.append(menu);
                await Promise.resolve();
                menu.append(panel);
                list.append(hidden, panel);
                menu.append(hidden);
                await Promise.resolve();
                return {visible, ignored, scans, translated, labels:[panel.textContent, hidden.textContent]};
            } finally {
                Element.prototype.closest = closest;
                Element.prototype.querySelectorAll = queryAll;
            }
        });
        assert.ok(cases.visible <= 3 && cases.ignored <= 3, "Les lignes voisines partagent le même contexte");
        assert.equal(cases.scans, 1, "Un parcours de la barre latérale même avec 60 conteneurs");
        assert.equal(cases.translated, 60);
        assert.deepEqual(cases.labels, ["Partager", "Stream"]);
        assert.deepEqual(errors, []);
    } finally { await browser.close(); }
});
