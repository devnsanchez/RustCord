// node src-tauri/injection/rustcord/build.mjs
// node --expose-gc --test scripts/test-menus-ram.cjs
// No DOM host, user events, WebView, external service, profile or local application.
const test = require("node:test");
const assert = require("node:assert/strict");
const { existsSync, readFileSync } = require("node:fs");
const { join } = require("node:path");
const { createContext, Script } = require("node:vm");
const root = join(__dirname, "..");
const plugin = "src-tauri/injection/rustcord";
const dist = join(plugin, "dist/menus.js");
const source = readFileSync(join(root, dist), "utf8");
const reference = join(root, "dist/memoire-7.1.11/reference", dist);
const before = existsSync(reference) && readFileSync(reference, "utf8");
const dictionary = name => JSON.parse(readFileSync(join(root, plugin, name + ".fr.json"), "utf8"));

function element(parentElement) {
    return {
        parentElement, nodeType: 1, isConnected: true, id: "", textContent: "", dataset: {}, style: {},
        closest() { return null; }, matches() { return false; }, querySelector() { return null; },
        contains(node) {
            for (; node; node = node.parentElement) if (node === this) return true;
            return false;
        },
        getAttribute() { return null; }, setAttribute() {}, append() {},
        remove() { this.isConnected = false; }
    };
}

function environment() {
    const observers = new Map(), timers = new Map(), listeners = new Map();
    const window = { addEventListener() {}, __DORION_TRANSLATIONS: { en: { common: { untouched: true } } } };
    window.top = window;
    const document = {
        documentElement: element(), head: element(), body: element(), visibilityState: "visible",
        createElement: () => element(), querySelector: () => null,
        createTreeWalker: () => ({ nextNode: () => null }),
        addEventListener(key, fn) { listeners.set(key, fn); },
        removeEventListener(key, fn) { if (listeners.get(key) === fn) listeners.delete(key); }
    };
    let serial = 0;
    const context = createContext({
        window, document, location: { origin: "https://discord.com" },
        NodeFilter: { SHOW_TEXT: 4, SHOW_ELEMENT: 1 },
        MutationObserver: class {
            constructor(callback) { this.callback = callback; }
            observe(node) { this.node = node; observers.set(node, this.callback); }
            disconnect() { observers.delete(this.node); }
        },
        setTimeout(fn) { timers.set(++serial, fn); return serial; },
        clearTimeout(id) { timers.delete(id); }
    });
    return { context, window, document, observers, timers, listeners };
}

function fixture() {
    const env = environment();
    const hook = "if (document.documentElement) initialize();";
    assert.ok(source.includes(hook));
    new Script(source.replace(hook, "window.api = { vc, nav, translate, watchPanel, " +
        "meters, showMeter, refreshes, whileVisible, outbound, captureNotice, loaded: () => !!lookup };\n" + hook))
        .runInContext(env.context);
    env.api = env.window.api;
    return env;
}

test("Catalogue complet, navigation immédiate et index Vencord différé", () => {
    const { api, window } = fixture();
    const fr = dictionary("dorion"), vc = dictionary("vencord");
    const catalog = window.__DORION_TRANSLATIONS;
    assert.equal(window.__DORION_LANG, "fr");
    assert.deepEqual(JSON.parse(JSON.stringify(catalog.fr)), { ...fr, common: { untouched: true, ...fr.common } });
    assert.deepEqual(catalog.en, { common: { untouched: true } });
    assert.equal(api.nav.Cloud, vc.Cloud);
    assert.equal(api.nav["Vencord Cloud"], vc["Vencord Cloud"]);
    assert.equal(api.nav["Performance & Extras"], fr.dorion_performance.title);
    assert.equal(api.nav.Changelog, fr.dorion_changelog.title);
    assert.equal(api.loaded(), false);
    for (const [key, label] of Object.entries(vc)) assert.equal(api.vc(key), label, key);
    assert.equal(api.loaded(), true);
    for (const unknown of ["__proto__", "constructor", "", "Str", "Stream.", "x".repeat(900)]) {
        assert.equal(api.translate(unknown, api.vc), unknown);
    }
    assert.equal(api.translate("  Stream\t", api.vc), "  Partager\t");
    assert.equal(api.translate("144 fps", api.vc, true), "144 i/s");
});

test("Les panneaux fermés libèrent leur observateur, une réouverture relit les traductions", () => {
    const { api, document, observers } = fixture();
    const notify = observers.get(document.documentElement);
    const panel = element(document.documentElement);
    const text = { nodeType: 3, data: "Stream", isConnected: true, parentElement: panel };
    for (let n = 0; n < 100; n++) {
        panel.isConnected = true;
        api.watchPanel(panel, api.vc);
        api.watchPanel(panel, api.vc);
        assert.equal(observers.size, 2);
        text.data = "Stream";
        const moved = { ...text, parentElement: document.body };
        observers.get(panel)([{ type: "characterData", target: text }, { type: "characterData", target: moved }]);
        assert.equal(text.data, "Partager");
        assert.equal(moved.data, "Stream");
        panel.remove();
        notify([{ target: document.documentElement, addedNodes: [], removedNodes: [panel] }]);
        assert.equal(observers.size, 1);
        assert.equal(api.loaded(), false);
    }
});

test("La fermeture d’un compteur annule le minuteur et le dernier écouteur, même pendant une lecture", async () => {
    const { api, document, timers, listeners } = fixture();
    api.refreshes.get(document.documentElement).stop();
    const menu = element(), anchor = element(menu);
    anchor.id = "dorion-regler-video";
    anchor.closest = selector => selector === "[role=menu]" ? menu : null;
    menu.querySelectorAll = () => [anchor];
    for (let n = 0; n < 100; n++) {
        api.showMeter(menu);
        assert.equal(timers.size, 1);
        assert.equal(listeners.size, 1);
        api.meters.get(menu).stop();
        assert.equal(timers.size + listeners.size + api.refreshes.size + api.meters.size, 0);
    }
    let done;
    const pending = new Promise(resolve => { done = resolve; });
    api.whileVisible(anchor, 1000, () => pending);
    document.visibilityState = "hidden";
    listeners.get("visibilitychange")();
    assert.equal(timers.size, 0);
    document.visibilityState = "visible";
    listeners.get("visibilitychange")();
    const tick = [...timers.values()][0]();
    api.refreshes.get(anchor).stop();
    api.whileVisible(anchor, 1000, () => true);
    done(false);
    await tick;
    assert.equal(timers.size, 1, "une ancienne promesse ne doit pas annuler son successeur");
    api.refreshes.get(anchor).stop();
    assert.equal(listeners.size, 0);
    for (let n = 0; n < 100; n++) api.captureNotice("essai");
    assert.equal(timers.size, 1);
    api.captureNotice("");
    assert.equal(timers.size, 0);
});

test("Les compteurs RTP oublient les couches retirées et gardent la plus grande en émission", async () => {
    const { api, window } = fixture();
    const previous = new WeakMap(), stats = new Map();
    const pc = { getStats: async () => stats };
    const engine = { eachConnection(fn) { fn({ pc, userId: 1, streamUserId: 1 }); } };
    window.Vencord = { Webpack: { Common: { MediaEngineStore: { getMediaEngine: () => engine } } } };
    for (let i = 0; i < 100; i++) {
        stats.clear();
        for (const [id, width] of [["high", 1920], ["low", 960], ["temporary-" + i, 3840]]) {
            stats.set(id, { id, kind: "video", type: "outbound-rtp", timestamp: i * 1000,
                framesSent: i * 60, frameWidth: width, frameHeight: width * 9 / 16 });
        }
        const label = await api.outbound(previous);
        assert.equal(label, i ? "1920 × 1080 · 60 i/s" : "En attente d’images…");
        assert.equal(previous.get(pc).size, 3);
    }
});

function chatBatch(script, count) {
    const { context, observers, document } = environment();
    let inserts = 0;
    context.Set = class extends Set {
        add(value) { inserts++; return super.add(value); }
    };
    new Script(script).runInContext(context);
    const chat = element();
    chat.closest = selector => selector.includes("chat-messages") ? chat : null;
    const addedNodes = Array.from({ length: count }, () => element(chat));
    const notify = observers.get(document.documentElement);
    inserts = 0;
    notify([{ target: chat, addedNodes, removedNodes: [] }]);
    return inserts;
}

test("Un lot de 10 000 lignes ignorées n’alimente aucun Set", () => {
    if (before) assert.equal(chatBatch(before, 10000), 10000);
    assert.equal(chatBatch(source, 10000), 0);
});

// Each trial preallocates isolated JS realms. Count only the extra heap retained
// after injecting the same compiled script and collecting garbage. This excludes
// shared code, source, real DOM and any WebView2 memory outside the JS heap.
function retained(script) {
    const envs = Array.from({ length: 32 }, environment);
    global.gc();
    const start = process.memoryUsage().heapUsed;
    for (const env of envs) script.runInContext(env.context);
    global.gc();
    const bytes = process.memoryUsage().heapUsed - start;
    assert.ok(envs.every(env => env.observers.size === 1));
    return Math.round(bytes / envs.length);
}

test("Comparatif du tas JS au repos, 32 contextes préalloués par série", {
    skip: !before || !global.gc ? "Référence locale et node --expose-gc nécessaires" : false
}, t => {
    const old = new Script(before), current = new Script(source);
    retained(old);
    retained(current);
    const a = [], b = [];
    for (let i = 0; i < 5; i++) {
        a.push(retained(old));
        b.push(retained(current));
    }
    const median = values => values.sort((x, y) => x - y)[2];
    t.diagnostic("Tas retenu médian (octets/contexte), avant " + median(a) + ", après " + median(b));
});
