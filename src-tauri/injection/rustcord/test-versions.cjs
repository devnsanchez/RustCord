// node build.mjs puis node --test test-versions.cjs. Aucun navigateur, réseau ou profil.
const test = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const { runInNewContext } = require("node:vm");

const source = readFileSync(join(__dirname, "dist/menus.js"), "utf8");
const from = source.indexOf("const build =");
const to = source.indexOf("function updates(heading)", from);
assert.ok(from >= 0 && to > from);

for (const [local, remote, state, message] of [
    ["700817", "700817", "checked", /à jour/],
    ["700817", "700818", "available", /700818 disponible/],
    ["700818", "700817", "checked", /version publiée 700817/],
    ["", "700818", "checked", /locale inconnue/],
    ["700817", "invalide", "error", /Impossible/],
    ["700817", null, "error", /Impossible/]
]) {
    test(`Vérification manuelle de Discord ${local} → ${remote}`, async () => {
        let requests = 0;
        const checkVersion = runInNewContext(source.slice(from, to) + "\ncheckDiscordVersion", {
            AbortSignal,
            window: { GLOBAL_ENV: { BUILD_NUMBER: local } },
            fetch: async (url, options) => {
                requests++;
                assert.equal(url, "https://discord.com/app");
                assert.equal(options.credentials, "omit");
                if (!remote) throw Error("offline");
                return { ok: true, text: async () => JSON.stringify({ BUILD_NUMBER: remote }) };
            }
        });
        const check = {disabled: false}, progress = {hidden: true};
        const status = {dataset: {}, setAttribute(k, v) { this[k] = v; }};
        assert.equal(requests, 0);
        const task = checkVersion(check, status, progress);
        assert.equal(status["aria-busy"], "true");
        assert.equal(progress.hidden, false);
        assert.equal(check.disabled, true);
        await checkVersion(check, status, progress);
        await task;
        assert.equal(requests, 1);
        assert.equal(status.dataset.state, state);
        assert.match(status.textContent, message);
        assert.equal(status["aria-busy"], "false");
        assert.equal(progress.hidden, true);
        assert.equal(check.disabled, false);
    });
}

test("La version native suffit sans charger la page dans la WebView", async () => {
    const calls = [];
    const window = {GLOBAL_ENV: { BUILD_NUMBER: 700817 }, __TAURI__: {core: {
        invoke(name) {calls.push(name); return Promise.resolve("700818");}
    }}};
    const check = runInNewContext(source.slice(from, to) + "\ncheckDiscordVersion", {window});
    const status = {dataset: {}, setAttribute() {}};
    await check({}, status, {});
    assert.deepEqual(calls, ["rustcord_discord_build"]);
    assert.equal(status.dataset.state, "available");
});

for (const mode of ["missing","voice","video","idle","cross-check","store-error"]) {
    test("Arrêt de mise à jour · " + mode, () => {
        const stores = {
            SelectedChannelStore: {getVoiceChannelId() {
                if (mode === "store-error") throw Error();
                return mode === "voice" ? "busy" : null;
            }},
            ApplicationStreamingStore: {getCurrentUserActiveStream() {
                return mode === "video" ? {} : null;
            }}
        };
        let request, calls = [];
        const window = {
            __TAURI__: {
                event: {listen(name, cb) {
                    assert.equal(name,"rustcord-check-idle");
                    request = cb;
                    return Promise.resolve();
                }},
                core: {invoke(name) { calls.push(name); return Promise.resolve(); }}
            },
            shelter: mode === "cross-check" ? {flux:{stores}} : undefined
        };
        runInNewContext(source.slice(from,to), {window, common:() => ["missing","cross-check"].includes(mode) ? null : stores});
        request();
        assert.deepEqual(calls, ["idle","cross-check"].includes(mode) ? ["rustcord_exit_for_update"] : []);
    });
}

test("Une seule action pour tout RustCord, sans lien vers le paquet séparé", () => {
    const panel = source.slice(to,source.indexOf("const ignored =",to));
    assert.match(panel,/create\("button", "Mettre à jour"\)/);
    assert.match(panel,/invoke\("rustcord_update"\)/);
    assert.match(panel,/https:\/\/github\.com\/devnsanchez\/RustCord\/releases\/latest/);
    assert.doesNotMatch(panel,/MenusFR|SpikeHD|rustpilot-update:/);
});
