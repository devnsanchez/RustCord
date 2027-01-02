// RustCord · Interface française et réglages du partage.
(() => {
    "use strict";
    if (!["https://discord.com","https://ptb.discord.com","https://canary.discord.com"].includes(location.origin) || window.top !== window) return;
    const key = Symbol.for("dorion.menus-fr");
    if (window[key]) return;
    window[key] = true;

    // Ce bloc n'est exécuté qu'à l'ouverture des panneaux Vencord.
    // Une recherche compare uniquement les libellés de même longueur.
    let lookup;
    function vc(value) {
        lookup ??= /*VENCORD_FR*/{};
        if (!Object.hasOwn(lookup, value.length)) return;
        const group = lookup[value.length];
        // Format de build.mjs : taille de la traduction + 32, clé, traduction.
        for (let start = 0; start < group.length;) {
            const label = start + 1 + value.length;
            const end = label + group.charCodeAt(start) - 32;
            if (group.startsWith(value, start + 1)) return group.slice(label, end);
            start = end;
        }
    }
    const nav = {
        .../*NAV_FR*/{},
        "Vencord Settings": "Paramètres de Vencord", "Dorion Settings": "Paramètres de RustCord",
        "Paramètres de Dorion": "Paramètres de RustCord", "Dorion": "RustCord",
        "Plugins": "Extensions", "Themes": "Thèmes", "Backup & Restore": "Sauvegarde et restauration",
        "Profiles": "Profils", "Rich Presence": "Présence enrichie", "Settings": "Paramètres",
        "Updater": "Mises à jour", "Vencord Updater": "Mises à jour de Vencord"
    };
    const extra = {
        "Enable": "Activer", "Enable Vencord": "Activer Vencord", "Enable Equicord": "Activer Equicord",
        "Enable Shelter": "Activer Shelter", "Shelter is required for Dorion to function properly.": "Shelter est indispensable au fonctionnement de RustCord.",
        "Client mods not available. Please update.": "Mets RustCord à jour pour accéder aux mods.",
        "No plugins found.": "Aucune extension trouvée.", "Preload": "Préchargement",
        "Preload Plugin": "Précharger l’extension", "Reload": "Recharger"
    };

    // Dorion enregistre les titres avant d'afficher ses panneaux. Installer la langue
    // dès la publication du catalogue, sans remplacer ses autres langues ou liens.
    function french(catalog) {
        if (!catalog?.en) return;
        const fr = /*DORION_FR*/{};
        const result = { ...catalog.en };
        for (const section of Object.keys(fr)) {
            const values = fr[section];
            result[section] = typeof values === "string" ? values : { ...catalog.en[section], ...values };
        }
        catalog.fr = result;
        window.__DORION_LANG = "fr";
    }
    const langKey = "__DORION_TRANSLATIONS";
    if (!(langKey in window)) {
        Object.defineProperty(window, langKey, {
            configurable: true,
            set(value) {
                Object.defineProperty(window, langKey, { value, writable: true, enumerable: true, configurable: true });
                french(value);
            }
        });
    } else french(window[langKey]);

    const vcScope = ".vc-screen-picker-modal,.vc-settings-tab,.vc-settings-modal-content,.vc-plugin-modal-info,.vc-plugins-settings,.vc-plugins-ui-elements";
    const exclude = 'textarea,code,pre,script,style,[contenteditable=true],[role=textbox],.vc-addon-name,.vc-addon-title,.vc-addon-author,.vc-plugin-modal-header h3,[data-menus-fr]';
    function translate(text, dict, picker) {
        const value = text.trim();
        if (!value) return text;
        let next = dict === vc ? vc(value) : Object.hasOwn(dict, value) ? dict[value] : null;
        if (picker && /^\d+\s*fps$/i.test(value)) next = parseInt(value, 10) + " i/s";
        if (!next || next === value) return text;
        return value === text ? next : text.replace(value, () => next);
    }
    function translateAttribute(node, attr, dict, picker) {
        const value = node.getAttribute(attr);
        if (!value) return;
        const translated = translate(value, dict, picker);
        if (translated !== value) node.setAttribute(attr, translated);
    }
    const translatedAttrs = ["placeholder", "aria-label", "title"];
    function localize(root, dict, picker = false) {
        if ((root.nodeType === 1 ? root : root.parentElement)?.closest(exclude)) return;
        if (root.nodeType === 3) {
            const translated = translate(root.data, dict, picker);
            if (translated !== root.data) root.data = translated;
            return;
        }
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, {
            acceptNode(node) {
                return node.nodeType === 1 && node.matches(exclude) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
            }
        });
        let node = root;
        do {
            if (node.nodeType === 3) {
                const translated = translate(node.data, dict, picker);
                if (translated !== node.data) node.data = translated;
            } else if (node.nodeType === 1) {
                for (const attr of translatedAttrs) translateAttribute(node, attr, dict, picker);
            }
        } while ((node = walker.nextNode()));
    }
    // Un rendu React peut ajouter un parent puis ses enfants dans le même lot.
    // Le premier parcours du parent couvre alors tout le sous-arbre déjà monté.
    function coveredByParent(node, added) {
        if (added.size < 2) return false;
        for (let p = node.parentElement; p; p = p.parentElement) if (added.has(p)) return true;
        return false;
    }
    const panels = new Map();
    function watchPanel(panel, dict, picker = false) {
        if (panels.has(panel)) return;
        localize(panel, dict, picker);
        const observer = new MutationObserver(changes => {
            if (!panel.isConnected || panel.closest(ignored)) return;
            let parents;
            for (const change of changes) {
                if (change.type === "attributes") {
                    if (panel.contains(change.target) && !change.target.closest(exclude))
                        translateAttribute(change.target, change.attributeName, dict, picker);
                } else if (change.type === "childList") {
                    for (const item of change.addedNodes) if (panel.contains(item)) (parents ??= new Set()).add(item);
                } else if (panel.contains(change.target)) (parents ??= new Set()).add(change.target);
            }
            if (parents) for (const item of parents) if (!coveredByParent(item, parents)) localize(item, dict, picker);
        });
        observer.observe(panel, { childList: true, subtree: true, characterData: true,
            attributes: true, attributeFilter: translatedAttrs });
        panels.set(panel, observer);
    }
    // Ne jamais traduire le texte d'un message, le nom d'un contact ou le contenu saisi.
    const settingsItem = "[data-settings-sidebar-item]";
    function navigation(item, panel, handled) {
        let parent = item.closest('[role="dialog"],[class*="standardSidebarView_"],[class*="settingsModal_"]') || item.closest('nav,[role=navigation]') || item.parentElement?.parentElement;
        if (panel) {
            while (parent && !parent.contains(panel)) parent = parent.parentElement;
        }
        // Les entrées ont parfois chacune leur propre conteneur. C'est la
        // zone réellement parcourue qui doit être unique dans ce lot.
        if (!parent || parent === document.body || handled?.has(parent) || !parent.querySelector(settingsItem)) return;
        handled?.add(parent);
        const labels = settingsItem + ',h1,h2,h3,[role=heading]' + (panel ? ',li,[role=listitem]' : '');
        for (const el of parent.querySelectorAll(labels)) {
            if (!panel?.contains(el) && Object.hasOwn(nav, el.textContent.trim())) localize(el, nav);
        }
    }

    // Quand le document est masqué, aucun minuteur pour ses commandes.
    // La reprise attend la fin d'une éventuelle lecture WebRTC en cours.
    const refreshes = new Map();
    function visibilityChanged() {
        for (const task of refreshes.values()) task.schedule(0);
    }
    function whileVisible(element, period, refresh, delay = period) {
        refreshes.get(element)?.stop();
        let timer, busy = false;
        const task = { schedule, stop };
        function schedule(wait) {
            clearTimeout(timer);
            if (!busy && document.visibilityState === "visible") timer = setTimeout(tick, wait);
        }
        function stop() {
            if (refreshes.get(element) !== task) return;
            clearTimeout(timer);
            refreshes.delete(element);
            if (!refreshes.size) document.removeEventListener("visibilitychange", visibilityChanged);
        }
        async function tick() {
            if (refreshes.get(element) !== task || !element.isConnected) return stop();
            if (document.visibilityState !== "visible") return;
            busy = true;
            try {
                if (await refresh() === false) stop();
            } finally {
                busy = false;
                if (refreshes.get(element) === task) schedule(period);
            }
        }
        if (!refreshes.size) document.addEventListener("visibilitychange", visibilityChanged);
        refreshes.set(element, task);
        schedule(delay);
    }
    const common = () => window.Vencord?.Webpack?.Common;
    // Lecture à la demande uniquement. Les mesures proviennent de la connexion
    // du partage local, jamais de la caméra dans le salon ni d'un flux reçu.
    async function outbound(previous) {
        const engine = common()?.MediaEngineStore?.getMediaEngine?.();
        const peers = new Set();
        engine?.eachConnection?.(conn => {
            if (conn.streamUserId && conn.streamUserId === conn.userId && conn.pc?.getStats) peers.add(conn.pc);
        }, "stream");
        if (!peers.size) return "Mesure indisponible";
        let best;
        for (const pc of peers) {
            const stats = await pc.getStats();
            let last = previous.get(pc);
            if (!last) previous.set(pc, last = new Map());
            // Une renégociation peut remplacer les identifiants RTP en cours de partage.
            else for (const id of last.keys()) if (!stats.has(id)) last.delete(id);
            for (const stat of stats.values()) {
                if (stat.type !== "outbound-rtp" || (stat.kind ?? stat.mediaType) !== "video" ||
                    stat.active === false || !stat.frameWidth || !stat.frameHeight) continue;
                const count = stat.framesSent ?? stat.framesEncoded;
                const old = last.get(stat.id);
                last.set(stat.id, { count, time: stat.timestamp, bytes: stat.bytesSent });
                if (!old || !(stat.timestamp > old.time)) continue;
                if (Number.isFinite(count) ? count <= old.count : !(stat.bytesSent > old.bytes)) continue;
                if (!best || stat.frameWidth * stat.frameHeight > best.w * best.h) {
                    const fps = stat.framesPerSecond ?? (count - old.count) * 1000 / (stat.timestamp - old.time);
                    best = {w: stat.frameWidth, h: stat.frameHeight, fps, reason: stat.qualityLimitationReason};
                }
            }
        }
        if (!best) return "En attente d’images…";
        // S'il y a plusieurs couches vidéo, indiquer la plus grande en émission.
        const {w, h, fps, reason} = best;
        let value = w + " × " + h;
        if (Number.isFinite(fps) && fps > 0) value += " · " + (fps < 1 ? "< 1" : Math.round(fps)) + " i/s";
        if (reason === "cpu") value += " · CPU limité";
        if (reason === "bandwidth") value += " · Débit limité";
        return value;
    }
    const create = (tag, text, css) => {
        const el = document.createElement(tag);
        if (text) el.textContent = text;
        if (css) el.style.cssText = css;
        return el;
    };
    // Même palette que la fenêtre, y compris si le client utilise un autre thème.
    function menuStyles() {
        const style = create("style");
        style.dataset.menusFr = "style";
        style.textContent = `
[data-menus-fr] {
    --mf-panel: var(--dorion-panel, #191d23);
    --mf-text: var(--dorion-ink, #f2f5f8);
    --mf-muted: var(--dorion-muted, #aab5c2);
    --mf-line: var(--dorion-line, #303740);
    --mf-accent: var(--dorion-accent, #92c8f6);
    --mf-focus: var(--dorion-outline, #c8e5ff);
    --mf-danger: #ff9d9f;
    --mf-on: var(--dorion-on, #101b25);
    --mf-raised: var(--dorion-raised, #242a32);
    --mf-choice: color-mix(in srgb, var(--mf-accent) 12%, var(--mf-panel));
    --mf-hover: color-mix(in srgb, var(--mf-text) 9%, var(--mf-panel));
    font: 400 14px/20px "Segoe UI Variable Text", "Segoe UI", sans-serif;
    font-variant-numeric: tabular-nums;
    color: var(--mf-text);
    box-sizing: border-box;
    overflow-wrap: anywhere;
}
.theme-light [data-menus-fr], [data-menus-fr].theme-light {
    --mf-panel: var(--dorion-panel, #fff);
    --mf-text: var(--dorion-ink, #18222c);
    --mf-muted: var(--dorion-muted, #505f6f);
    --mf-line: var(--dorion-line, #d3dae0);
    --mf-accent: var(--dorion-accent, #185a8d);
    --mf-focus: var(--dorion-outline, #114574);
    --mf-danger: #a11d34;
    --mf-on: var(--dorion-on, #fff);
    --mf-raised: var(--dorion-raised, #e6ebf0);
}
dialog[data-menus-fr=qualite] {
    --mf-panel:var(--modal-background,#313338); --mf-text:var(--header-primary,#f2f3f5);
    --mf-muted:var(--header-secondary,#b5bac1); --mf-line:var(--background-modifier-accent,#ffffff14);
    --mf-accent:var(--brand-500,#5865f2); --mf-on:white; --mf-focus:var(--focus-primary,#00a8fc);
    --mf-raised:var(--background-tertiary,#1e1f22); --mf-footer:var(--modal-footer-background,#2b2d31);
    --mf-hover:var(--background-modifier-hover,#ffffff12);
    position:fixed; inset:0; margin:auto; width:min(440px,94vw); max-width:94vw;
    max-height:90dvh; overflow:auto; padding:16px 16px 0; border:0; border-radius:8px;
    color:var(--mf-text); background:var(--mf-panel); box-shadow:var(--elevation-high,0 8px 24px #0004);
    font:400 16px/20px var(--font-primary,"Segoe UI",sans-serif);
}
.theme-light dialog[data-menus-fr=qualite],dialog[data-menus-fr=qualite].theme-light {
    --mf-panel:var(--modal-background,#fff); --mf-text:var(--header-primary,#060607);
    --mf-muted:var(--header-secondary,#4e5058); --mf-line:var(--background-modifier-accent,#0001);
    --mf-raised:var(--background-tertiary,#e3e5e8); --mf-footer:var(--modal-footer-background,#f2f3f5);
    --mf-hover:var(--background-modifier-hover,#0001); --mf-accent:var(--brand-500,#5865f2); --mf-on:white;
}
dialog[data-menus-fr=qualite]::backdrop {background:#000a}
[data-menus-fr=qualite] header {
    display:flex; align-items:center; justify-content:space-between; margin:0 0 18px;
    font:700 20px/24px var(--font-display,var(--font-primary,"Segoe UI",sans-serif));
}
[data-menus-fr=qualite] header button {
    font:400 28px/24px var(--font-primary,"Segoe UI",sans-serif); min-height:24px;
    width:28px; padding:0; color:var(--mf-muted); background:none;
}
[data-menus-fr=qualite] footer {
    display:flex; justify-content:flex-end; align-items:center; gap:8px; flex-wrap:wrap;
    background:var(--mf-footer); margin:20px -16px 0; padding:16px;
}
[data-menus-fr=qualite] footer button {border-radius:3px; min-height:38px; min-width:96px; padding:2px 16px}
[data-menus-fr=qualite] footer button:not([data-apply]) {background:transparent}
[data-menus-fr=qualite] footer button:not([data-apply]):hover {text-decoration:underline}
[data-menus-fr=qualite] [data-heading] {
    font:700 12px/16px var(--font-primary,"Segoe UI",sans-serif);
    text-transform:uppercase; letter-spacing:.02em; color:var(--mf-muted);
}
[data-menus-fr=qualite] [role=group] {
    display:grid; grid-auto-flow:column; grid-auto-columns:minmax(0,1fr);
    margin:8px 0 16px; background:var(--mf-raised); border-radius:4px;
}
[data-rustcord-hidden] {display:none !important}
[data-menus-fr=qualite] input[type=checkbox] {width:17px;height:17px;accent-color:var(--mf-accent)}
[data-menus-fr=qualite] [data-note] {font-size:13px;line-height:18px;color:var(--mf-muted);margin:8px 0}
[data-menus-fr=capture-status] {
    position:fixed; bottom:24px; left:50%; transform:translateX(-50%); z-index:10001;
    background:var(--mf-panel); padding:12px 16px; border:1px solid var(--mf-line);
    border-radius:10px; max-width:min(460px,90vw); box-shadow:0 6px 24px #0005;
}
.vc-screen-picker-modal .vc-screen-picker-flex {flex-wrap:wrap}
.vc-screen-picker-modal .vc-screen-picker-quality-section {min-width:0}
[data-menus-fr=qualite] [role=status]:empty {display:none}
[data-menus-fr=qualite] [role=status] {margin-top:12px}
[data-menus-fr=qualite] button, button[data-menus-fr], [data-menus-fr=versions] :is(button,a) {
    display:inline-flex; align-items:center; justify-content:center;
    padding:7px 12px; min-height:36px; border:1px solid transparent;
    border-radius:6px; color:var(--mf-text); background:var(--mf-raised);
    font:500 14px/20px "Segoe UI Variable Text","Segoe UI",sans-serif;
    font-variant-numeric:tabular-nums; text-align:center; cursor:pointer;
    box-sizing:border-box; transition:background-color .12s;
}
[data-menus-fr=qualite] [role=group] button {
    position:relative; padding:4px 2px; min-width:0; min-height:34px;
    border:0; border-radius:3px; font:600 14px/18px var(--font-primary,"Segoe UI",sans-serif);
    color:var(--mf-muted); background:transparent; font-variant-numeric:tabular-nums;
}
[data-menus-fr=qualite] [role=group] button:hover {background:var(--mf-hover);color:var(--mf-text)}
[data-menus-fr=qualite] [role=group] button:focus-visible {z-index:1}
[data-menus-fr=qualite] [role=group] button:disabled {opacity:.72;cursor:wait}
[data-menus-fr=qualite] [data-apply]:disabled {cursor:wait;opacity:.72}
[data-menus-fr=qualite] label {cursor:pointer}
[data-menus-fr=qualite] button:hover, button[data-menus-fr]:hover, [data-menus-fr=versions] :is(button,a):hover {
    background:var(--mf-hover); transition:none;
}
[data-menus-fr=qualite] [role=group] button[aria-pressed=true] {
    background:var(--brand-560,#4752c4); color:white;
}
[data-menus-fr=qualite] button[data-apply], [data-menus-fr=versions] [data-primary] {
    background:var(--mf-accent); color:var(--mf-on); text-decoration:none; font-weight:600;
}
[data-menus-fr=qualite] button[data-apply]:hover {background:var(--brand-560,#4752c4)}
[data-menus-fr=versions] [data-primary]:hover {
    background:color-mix(in srgb,var(--mf-accent) 95%,var(--mf-on));
}
[data-menus-fr] :is(button,a):focus-visible, button[data-menus-fr]:focus-visible {
    outline:2px solid var(--mf-focus); outline-offset:2px;
}
[data-menus-fr] button:disabled {opacity:.55;cursor:not-allowed}
button[data-menus-fr=regler] {
    width:calc(100% - 12px); margin:4px 6px; justify-content:flex-start;
    color:var(--mf-accent); background:var(--mf-choice);
}
[data-menus-fr=video] {
    margin:4px 8px; padding:8px 4px; border-top:1px solid var(--mf-line);
    font-size:12px; line-height:16px; color:var(--mf-muted); white-space:normal;
}
[data-menus-fr=versions] {
    padding:16px; margin:12px 0 20px; border:1px solid var(--mf-line);
    border-radius:10px; background:var(--mf-panel);
}
[data-menus-fr=versions] strong {font-size:16px;line-height:22px;font-weight:600}
[data-menus-fr=versions] a[target] {background:transparent;color:var(--mf-accent)}
[data-menus-fr=versions] [role=status] {margin:4px 0; min-height:20px}
[data-menus-fr=versions] [data-state=error] {color:var(--mf-danger)}
[data-menus-fr=versions] [data-state=available] {color:var(--mf-accent);font-weight:600}
[data-menus-fr=versions] progress {
    display:block; width:100%; height:5px; margin:0 0 12px; accent-color:var(--mf-accent);
}
[data-menus-fr=versions] progress[hidden] {display:none}
[data-menus-fr=versions] [role=status]:not([aria-busy=true]) {margin-bottom:21px}
@media(max-width:405px) {
    [data-menus-fr=qualite] [data-group=resolution] {grid-auto-flow:row;grid-template-columns:repeat(3,minmax(0,1fr))}
}
@media(prefers-reduced-motion:reduce) {
    [data-menus-fr] :is(button,a),button[data-menus-fr] {transition:none}
    [data-menus-fr=versions] progress {visibility:hidden}
}
@media(forced-colors:active) {
    [data-menus-fr=qualite] button[aria-pressed=true] {border:2px solid Highlight;text-decoration:underline}
}
`;
        (document.head || document.documentElement).append(style);
    }
    // Valeurs locales WebScreenShare. Zéro conserve la taille de la source.
    const resolutions = [480, 720, 1080, 1440, 2160, 0];
    const nativeTracks = new WeakSet();
    let liveCapture;
    const framerates = [15, 30, 60, 120];
    function webShare() {
        const plugins = window.Vencord?.Plugins;
        const plugin = plugins?.plugins?.WebScreenShare;
        if (plugin?.started !== false && plugin?.applyGoLiveQuality && plugins.isPluginEnabled?.("WebScreenShare"))
            return plugin;
    }
    function available(track) {
        // A generator reports the current output size, even if the original
        // image is much larger. Never use that ceiling for a native capture.
        if (liveCapture?.track === track) {
            const {height} = liveCapture.video.get();
            return {sizes:resolutions.filter(n => n <= height), rates:framerates};
        }
        const caps = track.getCapabilities?.() ?? {};
        const within = (value, range) => value >= (range?.min ?? 0) && value <= (range?.max ?? Infinity);
        const height = caps.height ?? {max:track.getSettings?.()?.height};
        return {
            sizes: resolutions.filter(n => n === 0 || within(n, height)),
            rates: framerates.filter(n => within(n, caps.frameRate))
        };
    }
    function currentShare() {
        const c = common(), plugin = webShare();
        if (liveCapture?.track.readyState === "live") {
            const {track, video} = liveCapture;
            const local = {track, video, id:track.id};
            // The producer is available even before Discord attaches its
            // encoder. Only delegate to the extension for this exact track.
            try {
                const store = c?.MediaEngineStore;
                const engine = store?.getMediaEngine?.();
                const source = store?.getGoLiveSource?.() ?? engine?.getGoLiveSource?.();
                const self = c?.UserStore?.getCurrentUser?.()?.id;
                const peers = [];
                engine?.eachConnection?.(conn => {
                    if (conn.streamUserId && conn.userId === conn.streamUserId) peers.push(conn);
                }, "stream");
                const conn = peers[0];
                if (self && peers.length === 1 && conn.userId === self && !source?.cameraDescription &&
                    (!conn.context || conn.context === "stream") &&
                    conn.input?.getVideoStream?.()?.getVideoTracks?.()[0] === track) {
                    const description = source?.desktopDescription ?? source?.desktopSource ?? track.id;
                    return {...local, engine, source, conn, plugin, description};
                }
            } catch {}
            return local;
        }
        if (!plugin)
            throw Error("Active WebScreenShare dans Paramètres de Vencord → Extensions.");
        const self = c?.UserStore?.getCurrentUser?.()?.id;
        const store = c?.MediaEngineStore;
        const engine = store?.getMediaEngine?.();
        if (!self || !engine?.eachConnection || !c.ApplicationStreamingStore?.getCurrentUserActiveStream?.())
            throw Error("Aucun partage local actif. Démarre ton partage puis rouvre ce panneau.");
        const streams = [];
        engine.eachConnection(conn => {
            if (conn.streamUserId && conn.userId === conn.streamUserId) streams.push(conn);
        }, "stream");
        const conn = streams[0];
        if (streams.length !== 1 || conn.userId !== self || (conn.context && conn.context !== "stream"))
            throw Error("Flux local en attente. Réessaie quand le partage est connecté.");
        const source = store.getGoLiveSource?.() ?? engine.getGoLiveSource?.();
        const track = conn.input?.getVideoStream?.()?.getVideoTracks?.()[0];
        const settings = track?.getSettings?.();
        const desktop = source?.desktopDescription ?? source?.desktopSource;
        if (!track || track.readyState !== "live" || track.kind !== "video" || settings?.facingMode ||
            (!desktop && !settings?.displaySurface && !nativeTracks.has(track)) || source?.cameraDescription)
            throw Error("Aucune capture d’écran active. La caméra ne sera pas modifiée.");
        const description = desktop ?? settings?.displaySurface ?? track.id;
        const id = typeof description === "string" ? description : description.id ?? description.sourceId ?? track.id;
        return { engine, conn, source, track, id, plugin, description };
    }
    function sameShare(expected) {
        const now = currentShare();
        if (now.track !== expected.track || now.id !== expected.id || now.video !== expected.video ||
            (!expected.video && now.conn !== expected.conn))
            throw Error("La source a changé. Ferme et rouvre ce panneau.");
        return now;
    }
    function errorText(error) {
        return error instanceof TypeError ? "Les commandes vidéo sont indisponibles pour cette version." : error.message;
    }
    async function setVideo(initial, resolution, frameRate) {
        const {engine, source, plugin, description, track: current} = sameShare(initial);
        const { sizes, rates } = available(current);
        if (!sizes.includes(resolution) || !rates.includes(frameRate)) throw Error("Valeur non prise en charge.");
        if (initial.video) {
            const {video} = initial;
            // The native writer acknowledges only after writing a frame
            // in the new mode. Keep the same video and audio tracks.
            await video.set(resolution, frameRate);
            sameShare(initial);
            const {height, width} = video.get();
            const scale = resolution ? Math.min(1, resolution / height) : 1;
            const w = Math.max(1, Math.round(width * scale)), h = Math.max(1, Math.round(height * scale));
            try {
                await current.applyConstraints?.({width:{ideal:w}, height:{ideal:h}, frameRate:{ideal:frameRate, max:frameRate}});
            } catch {
                try { await current.applyConstraints?.({}); } catch {}
            }
            // WebView2 publishes new generator settings asynchronously. A
            // plugin reading them too early would restore the former ceiling.
            for (let i = 0; i < 12; i++) {
                const settings = current.getSettings?.();
                if (!settings?.height || Math.abs(settings.height - h) <= 1) break;
                await new Promise(done => setTimeout(done, 20));
            }
            const live = sameShare(initial);
            if (live.conn) {
                try {
                    common()?.FluxDispatcher?.dispatch({type:"STREAM_UPDATE_SETTINGS", preset:3, resolution, frameRate});
                } catch {}
                try {
                    const now = sameShare(initial);
                    if (now.conn === live.conn && now.plugin) {
                        const quality = {...now.source?.quality, resolution, frameRate};
                        await now.plugin.applyGoLiveQuality(now.engine, {...now.source, desktopDescription:now.description, quality});
                    }
                } catch {}
            }
            sameShare(initial);
            return "Cible de capture · " + w + " × " + h + " à " + frameRate + " i/s";
        }
        const quality = { ...source?.quality, resolution, frameRate };
        await plugin.applyGoLiveQuality(engine, { ...source, desktopDescription: description, quality });
        const { conn, track } = sameShare(initial);
        const encode = conn.videoQualityManager?.goliveMaxQuality?.encode;
        const cap = track.getConstraints?.().frameRate;
        const max = typeof cap === "number" ? cap : cap?.max;
        const height = track.getCapabilities?.().height?.max || track.getSettings?.().height;
        const requested = resolution && height ? Math.min(resolution, height) : resolution || height;
        if (!encode?.width || !encode.height || encode.framerate !== frameRate ||
            (requested && Math.abs(encode.height - requested) > 1) || (max && max !== frameRate))
            throw Error("Changement non confirmé. Vérifie la vidéo envoyée ci-dessous.");
        return "Cible de l’encodeur : " + encode.width + " × " + encode.height + " à " + frameRate + " i/s.";
    }
    function qualityControls(dialog, sizes, rates, prefs, changed) {
        const choices = [];
        function paint() {
            for (const [b,k,v] of choices) {
                const pressed = String(prefs[k] === v);
                if (b.getAttribute("aria-pressed") !== pressed) b.setAttribute("aria-pressed", pressed);
            }
        }
        function options(name, label, values, show) {
            const group = create("div");
            group.dataset.group = name;
            group.setAttribute("role", "group");
            group.setAttribute("aria-label", label);
            for (const n of values) {
                const b = create("button", show(n));
                b.type = "button";
                b.dataset[name] = n;
                b.setAttribute("aria-label", name === "fps" ? n + " images par seconde" :
                    n ? n + "p" : "Source, résolution d’origine");
                b.onclick = () => { prefs[name] = n; paint(); changed(); };
                choices.push([b, name, n]);
                group.append(b);
            }
            const heading = create("div",label);
            heading.dataset.heading = "";
            dialog.append(heading, group);
        }
        options("resolution","Résolution",sizes,n => n ? n+"p" : "Source");
        options("fps","Images par seconde",rates,n => String(n));
        paint();
        return disabled => { for (const [b] of choices) b.disabled = disabled; };
    }
    let lastQuality, noticeTimer;
    function captureNotice(message) {
        clearTimeout(noticeTimer);
        document.querySelector("[data-menus-fr=capture-status]")?.remove();
        if (!message || !document.body) return;
        const notice = create("div", message, "position:fixed;left:50%;bottom:32px;transform:translateX(-50%);z-index:10001;padding:14px 18px;border:1px solid var(--mf-line);border-radius:10px;background:var(--mf-panel);width:min(440px,90vw);box-shadow:0 6px 24px #0005");
        notice.setAttribute("role", "status");
        notice.dataset.menusFr = "capture-status";
        document.body.append(notice);
        noticeTimer = setTimeout(() => notice.remove(), 10000);
    }
    function captureFailure(error, direct = false) {
        if (/permission denied by system/i.test(error?.message))
            return captureNotice("Windows a refusé le partage dans les autorisations système.");
        if (error?.name === "NotAllowedError" || error?.name === "AbortError") return;
        if (direct) {
            const reason = error?.message?.match(/^RustCord\/([a-z]+)$/)?.[1];
            const detail = {
                options:"RustCord n’a pas pu ouvrir le panneau de partage Windows.",
                sources:"Aucune source disponible. Vérifie que l’écran est connecté ou que la fenêtre est visible.",
                selection:"RustCord n’a pas pu ouvrir cette source. Rouvre le partage et sélectionne-la à nouveau.",
                unsupported:"Le composant de capture Windows est indisponible sur ce PC.",
                picker:"Le sélecteur Windows n’a pas pu démarrer.",
                device:"Windows n’a pas pu lancer la capture graphique.",
                indicator:"Impossible d’afficher le témoin de partage. La diffusion a été arrêtée.",
                denied:"Windows a refusé la capture dans les autorisations système.",
                closed:"Cette source a changé ou a été fermée. Sélectionne-la à nouveau.",
                timeout:"Windows n’a pas envoyé la première image à temps.",
                size:"La taille de la source est incompatible ou a changé.",
                memory:"Mémoire insuffisante pour cette source.",
                read:"La lecture de la première image Windows a échoué.",
                generator:"La piste vidéo n’a pas pu être créée.",
                buffer:"Le transfert d’images vers RustCord a échoué.",
                transport:"La connexion vidéo interne a été interrompue.",
                dimensions:"Les dimensions de l’image reçue sont invalides.",
                pixels:"Le format de l’image reçue est incompatible.",
                writer:"La piste vidéo a refusé la première image.",
                busy:"Tu partages déjà ton écran. Arrête la diffusion avant d’en démarrer une autre."
            };
            return captureNotice(detail[reason] || "Le démarrage du partage a échoué.");
        }
        if (/audio source|audio device/i.test(error?.message))
            return captureNotice("Windows n’a pas pu démarrer le son. Réessaie sans « Partager le son ».");
        if (/video source/i.test(error?.message))
            return captureNotice(/timeout/i.test(error.message) ? "La première image a trop tardé." : "Windows n’a pas pu démarrer la vidéo.");
        const reasons = {
            NotReadableError:"Windows n’a pas pu lire cette source. Essaie une autre fenêtre ou coupe le son du partage.",
            InvalidStateError:"La demande de partage a expiré. Rouvre le sélecteur.",
            NotFoundError:"Windows n’a trouvé aucune source à partager.",
            OverconstrainedError:"Cette source refuse le format vidéo.",
            TypeError:"Les options de capture ont été refusées."
        };
        captureNotice(reasons[error?.name] || "Le démarrage du partage a échoué.");
    }
    // Une piste générée reste active si Discord abandonne la connexion sans
    // appeler stop(). Ne surveiller que cette piste et le partage local.
    function watchNativeShare(track, store, pcAudio) {
        if (typeof store?.getCurrentUserActiveStream !== "function") return;
        const deadline = Date.now() + 30000;
        let connected = false;
        function check() {
            if (track.readyState !== "live") return;
            let active;
            try { active = store.getCurrentUserActiveStream(); } catch {}
            if (active) connected = true;
            else if (connected || Date.now() >= deadline) {
                track.stop();
                if (!connected) captureNotice("Discord n’a pas connecté le partage. La vidéo a été arrêtée.");
                return;
            }
            // MediaStreamTrack.stop() et removeTrack() peuvent tous les deux
            // rester silencieux. Réutiliser la vérification du flux local.
            if (pcAudio?.readyState === "ended") {
                pcAudio = null;
                captureNotice("Son du PC coupé. La vidéo continue.");
                try { common()?.FluxDispatcher?.dispatch({type:"STREAM_UPDATE_SETTINGS", soundshareEnabled:false}); } catch {}
            }
            setTimeout(check, 1500);
        }
        check();
    }
    function monitorStart(track, withAudio, pcAudio) {
        if (nativeTracks.has(track)) watchNativeShare(track, common()?.ApplicationStreamingStore, pcAudio);
        // Diagnostic de démarrage uniquement. Aucun identifiant, contenu ou
        // nom de fenêtre. La piste et le gestionnaire onended restent à Discord.
        const ended = () => captureNotice("Windows a interrompu la source vidéo. Choisis une autre fenêtre ou un écran entier.");
        track.addEventListener?.("ended", ended, {once:true});
        setTimeout(() => {
            track.removeEventListener?.("ended", ended);
            if (track.readyState === "ended" && !document.querySelector("[data-menus-fr=capture-status]")) {
                captureNotice("Le partage a été fermé après la sélection." + (withAudio ? " Réessaie sans « Partager le son »." : ""));
            }
        }, 5000);
    }
    function initialPreferences(options) {
        let settings, hint;
        try {
            const webpack = window.Vencord.Webpack;
            const store = common().ApplicationStreamingSettingsStore ?? webpack.findStore?.("ApplicationStreamingSettingsStore");
            settings = store?.getState?.();
            hint = webShare()?.settings?.store?.contentHint;
        } catch {}
        return {
            resolution:lastQuality?.resolution ?? (resolutions.includes(settings?.resolution) ? settings.resolution : undefined),
            fps:lastQuality?.fps ?? (framerates.includes(settings?.fps) ? settings.fps : 30),
            sound:!!options.audio && options.systemAudio !== "exclude" && settings?.soundshareEnabled !== false,
            hint:lastQuality?.hint ?? (hint === "detail" || hint === "motion" ? hint : "")
        };
    }
    async function prepareStream(stream, prefs) {
        const track = stream.getVideoTracks()[0];
        function requireVideo() {
            if (track && track.readyState !== "ended") return;
            for (const t of stream.getTracks()) t.stop();
            throw new DOMException("La source vidéo est fermée.", "NotReadableError");
        }
        requireVideo();
        let resolution = prefs.resolution, frameRate = prefs.fps;
        try {
            const original = stream.rustcordVideo?.get();
            const info = original ?? track.getSettings?.() ?? {};
            const caps = original ? {} : track.getCapabilities?.() ?? {};
            const w = caps.width?.max || info.width, h = caps.height?.max || info.height;
            if (h > 0 && resolution > h) resolution = 0;
            const max = caps.frameRate?.max;
            if (max > 0 && frameRate > max)
                frameRate = framerates.filter(rate => rate <= max).at(-1) ?? Math.max(1, Math.floor(max));
            // Appliquer les préférences après sélection, en conservant le ratio
            // de la source. Une contrainte refusée laisse passer la vidéo.
            if (!original && w > 0 && h > 0 && track.applyConstraints) {
                const scale = resolution ? Math.min(resolution / h, 1) : 1;
                await track.applyConstraints({
                    width:{ideal:Math.max(1, Math.round(w * scale))},
                    height:{ideal:Math.max(1, Math.round(h * scale))},
                    frameRate:{ideal:frameRate}
                });
            }
        } catch {}
        // La source peut se fermer pendant l'application des contraintes.
        requireVideo();
        if (prefs.hint) { try { track.contentHint = prefs.hint; } catch {} }
        return {track, resolution, frameRate};
    }
    function canPickWindows(options, pick) {
        return typeof pick === "function" && options.video !== false && options.monitorTypeSurfaces !== "exclude" &&
            !options.preferCurrentTab && !options.controller;
    }
    function canPickPcSound(options, pick) {
        return canPickWindows(options, pick) && pick.supportsAudio === true &&
            options.audio !== false && options.systemAudio !== "exclude";
    }
    async function startCapture(nativePicker, devices, options, prefs, pickWindows) {
        // Ne pas réutiliser les contraintes de la caméra ni imposer un format
        // avant de connaître l'écran choisi. Conserver les exclusions de source.
        const request = { ...options, video:true, audio:false, systemAudio:"exclude" };
        const direct = canPickWindows(options, pickWindows);
        // Le choix PC est propre à cette demande. Ne jamais le déduire d’un
        // réglage audio antérieur de Discord ou du sélecteur WebView2.
        const sound = direct ? prefs.pcSound === true && canPickPcSound(options, pickWindows)
            : !!(prefs.sound && options.audio && options.systemAudio !== "exclude");
        const surface = options.video?.displaySurface;
        if (["browser","window","monitor"].includes(surface) && !(surface === "monitor" && options.monitorTypeSurfaces === "exclude"))
            request.video = {displaySurface:surface};
        if (sound && !direct) {
            request.audio = options.audio;
            if (devices.getSupportedConstraints?.()?.restrictOwnAudio === true) {
                request.audio = { ...(typeof options.audio === "object" ? options.audio : {}), restrictOwnAudio:true };
                request.windowAudio ??= "window";
            }
            request.systemAudio = "include";
        } else delete request.windowAudio;
        // Premier await sur le panneau de partage. Le geste utilisateur n'est pas
        // perdu et une annulation n'entraîne jamais de deuxième demande.
        const stream = direct ? await pickWindows({resolution:prefs.resolution,fps:prefs.fps,hint:prefs.hint,...(sound ? {sound:true} : {})})
            : await Reflect.apply(nativePicker, devices, [request]);
        const chosen = direct && stream.rustcordQuality;
        const quality = chosen && resolutions.includes(chosen.resolution) && framerates.includes(chosen.fps)
            ? {...prefs, resolution:chosen.resolution, fps:chosen.fps} : prefs;
        const {track, resolution, frameRate} = await prepareStream(stream, quality);
        if (direct) {
            nativeTracks.add(track);
            const video = stream.rustcordVideo;
            if (video) {
                liveCapture = {track, video};
                video.onSettings = () => { if (liveCapture?.video === video) videoPanel(); };
                video.onStop = () => { if (liveCapture?.video === video) liveCapture = undefined; };
            }
        }
        const audio = sound && stream.getAudioTracks().find(t => t.readyState === "live");
        const withAudio = !!audio;
        try {
            common()?.FluxDispatcher?.dispatch({
                type:"STREAM_UPDATE_SETTINGS", preset:3, resolution, frameRate, soundshareEnabled:withAudio
            });
        } catch {}
        lastQuality = {resolution:quality.resolution, fps:quality.fps, hint:quality.hint};
        if (sound && chosen?.sound !== false && !withAudio) captureNotice(direct
            ? "Le son du PC est indisponible. La vidéo continue." : "La vidéo continue sans piste audio.");
        monitorStart(track, withAudio, direct ? audio : undefined);
        return stream;
    }
    function sourcePanel(nativePicker, devices, options) {
        if (document.querySelector("dialog[open][data-menus-fr=qualite]"))
            return Promise.reject(new DOMException("Sélecteur déjà ouvert", "AbortError"));
        captureNotice("");
        const prefs = initialPreferences(options);
        const pick = window.Dorion?.nativeScreen;
        const direct = canPickWindows(options, pick);
        // Native capture chooses the hint after the final frame rate is
        // known. Preserve any explicit WebScreenShare preference.
        prefs.resolution ??= direct ? 1080 : 0;
        prefs.pcSound = canPickPcSound(options, pick);
        // The WebView picker offers audio only if requested. Keep a saved
        // opt-out unchecked. The native picker has its own per-share choice.
        const offerSound = direct ? prefs.pcSound : !!options.audio && options.systemAudio !== "exclude";
        const begin = () => startCapture(nativePicker, devices, options, prefs, direct ? pick : undefined)
            .catch(error => { captureFailure(error, direct); throw error; });
        // Le panneau privé de RustCord réunit la source, la qualité et le son.
        // Le document Discord ne reçoit ni les noms ni les identifiants des fenêtres.
        if (direct && pick.unified === true) return begin();

        // Compatibilité des anciens clients et des requêtes qui excluent les écrans.
        return new Promise((resolve, reject) => {
            const dialog = create("dialog");
            dialog.dataset.menusFr = "qualite";
            dialog.setAttribute("aria-label", "Partager ton écran");
            dialog.append(create("header", "Partage d’écran"));
            const lock = qualityControls(dialog, resolutions, framerates, prefs, () => {});
            if (offerSound) {
                const label = create("label", "", "display:flex;align-items:center;gap:8px;margin:12px 0");
                const sound = create("input");
                sound.type = "checkbox";
                sound.checked = direct ? prefs.pcSound : prefs.sound;
                sound.onchange = () => { prefs[direct ? "pcSound" : "sound"] = sound.checked; };
                label.append(sound, "Partager le son du PC");
                dialog.append(label);
            }
            const footer = create("footer");
            const cancel = create("button", "Annuler");
            const start = create("button", "Choisir la source");
            start.dataset.apply = "";
            let pending = false;
            cancel.onclick = () => dialog.close();
            dialog.onclose = () => {
                dialog.remove();
                if (!pending) reject(new DOMException("Partage annulé", "NotAllowedError"));
            };
            start.onclick = event => {
                if (!event.isTrusted || pending) return;
                pending = true;
                lock(true);
                start.disabled = cancel.disabled = true;
                begin().then(resolve, reject);
                dialog.close();
            };
            footer.append(cancel, start);
            dialog.append(footer);
            dialog.addEventListener("keydown", event => event.stopPropagation());
            document.body.append(dialog);
            dialog.showModal();
        });
    }
    function installPicker() {
        if (!window.__TAURI__ || !navigator.platform.startsWith("Win")) return true;
        const devices = navigator.mediaDevices, plugin = webShare();
        const nativePicker = window.MediaDevices?.prototype?.getDisplayMedia;
        if (!devices?.getDisplayMedia || !nativePicker || !plugin?.started) return false;
        const original = devices.getDisplayMedia;
        devices.getDisplayMedia = function (...args) {
            const options = args[0] ?? {};
            if (webShare() !== plugin || options.video === false || typeof options !== "object")
                return Reflect.apply(original, this, args);
            return sourcePanel(nativePicker, devices, options);
        };
        return true;
    }
    function videoPanel() {
        if (document.querySelector("dialog[open][data-menus-fr=qualite]")) return;
        const dialog = create("dialog");
        dialog.dataset.menusFr = "qualite";
        dialog.setAttribute("aria-label", "Régler la vidéo du partage");
        const close = create("button", "Fermer");
        close.onclick = () => dialog.close();
        const title = create("header", "Qualité du stream");
        const dismiss = create("button","×");
        dismiss.setAttribute("aria-label","Fermer");
        dismiss.onclick = close.onclick;
        title.append(dismiss);
        const footer = create("footer");
        footer.append(close);
        const info = create("div");
        info.setAttribute("role", "status");
        dialog.append(title);
        let start;
        try { start = currentShare(); } catch (e) { info.textContent = errorText(e); }
        const previous = new WeakMap();
        const sample = create("div", "Mesure en cours…", "margin-top:4px;font-size:16px;line-height:22px;font-weight:600;font-variant-numeric:tabular-nums");
        if (start) {
            const capture = start.video?.get();
            const encode = start.conn?.videoQualityManager?.goliveMaxQuality?.encode;
            const source = start.source?.quality;
            const { sizes, rates } = available(start.track);
            const select = (options, ...values) => values.find(n => options.includes(n)) ?? options[0];
            const prefs = {
                resolution: select(sizes, capture?.resolution, encode?.height, source?.resolution, 0),
                fps: select(rates, capture?.fps, encode?.framerate, source?.frameRate, 30)
            };
            const nativeHeight = start.track.getCapabilities?.()?.height?.max ?? start.track.getSettings()?.height;
            if (!capture && source?.resolution === 0 && encode?.height === nativeHeight) prefs.resolution = 0;
            const apply = create("button", "Appliquer");
            apply.dataset.apply = "";
            let lock = () => {};
            if (sizes.length && rates.length) {
                lock = qualityControls(dialog, sizes, rates, prefs, () => { info.textContent = ""; });
                footer.append(apply);
            } else info.textContent = "Cette source ne permet pas de régler la qualité.";
            apply.onclick = async event => {
                if (!event.isTrusted || apply.disabled) return;
                apply.disabled = true;
                lock(true);
                info.textContent = "Application sur le partage en cours…";
                try {
                    info.textContent = await setVideo(start, prefs.resolution, prefs.fps);
                    lastQuality = { ...lastQuality, ...prefs };
                }
                catch (e) { info.textContent = errorText(e); }
                finally {
                    try { sameShare(start); lock(false); apply.disabled = false; } catch {}
                }
            };
            const stats = create("div", "", "padding-top:16px;border-top:1px solid var(--mf-line)");
            stats.append(create("div","Vidéo envoyée","font-size:12px;line-height:16px;color:var(--mf-muted)"), sample);
            dialog.append(stats);
            whileVisible(dialog, 1000, async () => {
                try {
                    sameShare(start);
                    const next = await outbound(previous);
                    if (sample.textContent !== next) sample.textContent = next;
                } catch (e) {
                    sample.textContent = "Mesure indisponible";
                    try { sameShare(start); } catch (err) {
                        info.textContent = errorText(err);
                        apply.disabled = true;
                        lock(true);
                        return false;
                    }
                }
            }, 30);
        }
        dialog.append(info, footer);
        dialog.onclose = () => {
            refreshes.get(dialog)?.stop();
            dialog.remove();
        };
        dialog.addEventListener("keydown", event => event.stopPropagation());
        document.body.append(dialog);
        dialog.showModal();
    }
    // Let Discord render the live submenu itself when its components are
    // available. Keep the dialog for older clients and the keyboard shortcut.
    function liveQualityItem(React, Menu, original) {
        const key = "dorion-regler-video";
        const open = () => setTimeout(videoPanel, 50);
        const props = {key, id:key, label:"Qualité du stream", icon:original?.icon};
        if (Menu.MenuRadioItem && Menu.MenuGroup) {
            try {
                const start = currentShare();
                const {sizes,rates} = available(start.track);
                const state = start.video?.get();
                if (state && sizes.includes(state.resolution) && rates.includes(state.fps)) {
                    async function update(resolution, fps) {
                        try {
                            await setVideo(start, resolution, fps);
                            lastQuality = {...lastQuality,resolution,fps};
                        } catch (e) { captureNotice(errorText(e)); }
                    }
                    const group = (name,values,label) => React.createElement(Menu.MenuGroup, {key:name},
                        ...values.map(value => React.createElement(Menu.MenuRadioItem, {
                            key:name+value, id:key+"-"+name+"-"+value, group:key+"-"+name,
                            label:label(value), checked:state[name] === value,
                            action:() => {
                                const live = start.video.get();
                                return update(name === "resolution" ? value : live.resolution, name === "fps" ? value : live.fps);
                            }
                        })));
                    return React.createElement(Menu.MenuItem, props,
                        React.createElement(Menu.MenuGroup, {key:"settings"},
                            React.createElement(Menu.MenuItem, {key:"more", id:key+"-more", label:"Régler la vidéo", action:open})),
                        group("resolution",sizes.slice().reverse(),n => n ? n+"p" : "Source"),
                        group("fps",rates.slice().reverse(),n => n+" FPS"));
                }
            } catch { /* the share may have just ended */ }
        }
        return React.createElement(Menu.MenuItem, {...props,label:"Régler la vidéo",action:open});
    }
    // Remplacer uniquement le sous-menu de qualité du partage local.
    // Les actions indépendantes (son, source, arrêt) restent celles de Discord.
    function canAdjust() {
        try {
            const { sizes, rates } = available(currentShare().track);
            return !!(sizes.length && rates.length);
        } catch { return false; }
    }
    function menuIntegration() {
        const context = window.Vencord?.Api?.ContextMenu;
        if (!context?.addGlobalContextMenuPatch || !common()?.Menu?.MenuItem || !common()?.React) return false;
        function audioItems(nodes) {
            if (!nodes) return [];
            if (Array.isArray(nodes)) return nodes.flatMap(audioItems);
            if (nodes.props?.id === "stream-settings-audio-enable") return [nodes];
            return audioItems(nodes.props?.children);
        }
        function hasOtherAction(nodes) {
            if (Array.isArray(nodes)) return nodes.some(hasOtherAction);
            if (typeof nodes === "function") return true;
            const props = nodes?.props;
            if (!props || props.id === "stream-settings-audio-enable") return false;
            if ((props.action || props.onClick || props.onChange) &&
                !/(?:^|-)(?:resolution|quality|fps|framerate|frame-rate|premium)(?:-|$)/.test(props.id || "")) return true;
            return hasOtherAction(props.children);
        }
        const insert = children => {
            if (!Array.isArray(children) || Object.isFrozen(children)) return false;
            if (children.some(el => el?.props?.id === "dorion-regler-video")) return true;
            const i = children.findIndex(el => el?.props?.id === "stream-settings");
            if (i !== -1 && canAdjust() && !hasOtherAction(children[i].props.children)) {
                const {React, Menu} = common();
                const audio = audioItems(children[i].props.children);
                children.splice(i, 1, liveQualityItem(React, Menu, children[i].props), ...audio);
                return true;
            }
            return children.some(el => insert(Array.isArray(el) ? el : el?.props?.children));
        };
        context.addGlobalContextMenuPatch((_name, children) => { insert(children); });
        return true;
    }
    function addLocalButton(target, quality) {
        const button = create("button", "Régler la vidéo");
        button.dataset.menusFr = "regler";
        button.type = "button";
        button.setAttribute("role","menuitem");
        button.onpointerdown = button.onmousedown = e => e.stopPropagation();
        button.onclick = event => {
            event.stopPropagation();
            try { common()?.ContextMenuApi?.closeContextMenu?.(); } catch {}
            setTimeout(videoPanel, 50);
        };
        if (quality) quality.before(button);
        else target.prepend(button);
        return button;
    }
    function setupVideo() {
        let tries = 0, menuReady = false, pickerReady = false;
        whileVisible(document.documentElement, 500, () => {
            try {
                menuReady ||= menuIntegration();
                pickerReady ||= installPicker();
                if (menuReady && pickerReady) return false;
            } catch {} // Le chargeur Vencord peut encore attendre Discord.
            return ++tries < 120;
        }, 0);
        window.addEventListener("keydown", event => {
            if ((event.code !== "F8" && event.key !== "F8") || !event.ctrlKey || !event.shiftKey || event.altKey || event.repeat) return;
            if (document.querySelector('.vc-screen-picker-modal, [role=dialog], dialog[open]') || !canAdjust()) return;
            event.preventDefault();
            event.stopPropagation();
            videoPanel();
        }, true);
    }
    const pickerSelector = ".vc-screen-picker-modal";
    const upsell = '[class*="upsell" i],[class*="nitro" i],[class*="premiumRequired" i],[aria-label*="nitro" i],[title*="nitro" i],[data-premium-required="true"]';
    function paid(el) {
        return el.matches(upsell) || !!el.querySelector(upsell) || /\bNitro\b/i.test(el.textContent);
    }
    // Secours pour les versions qui rendent un sélecteur Discord directement.
    // Ne jamais filtrer une liste de sources, de fenêtres ou de participants.
    const nativeDialogs = '[role="dialog"]:not([data-menus-fr])';
    const nativeQuality = /^(?:Qualité (?:du (?:stream|partage)|de (?:la )?diffusion)|Stream Quality|Résolution|Resolution|Images par seconde|Frame Rate)$/i;
    const nativeOption = /^(?:\d{3,4}p(?:\s*\d+\s*(?:fps|i\/s))?|\d{1,3}\s*(?:fps|i\/s)|Source|[248]K|[1-9]\d{1,3})$/i;
    function filterNativeItem(item) {
        const label = item.textContent.trim();
        const invalid = nativeOption.test(label) && item.matches(':disabled,[aria-disabled=true]');
        item.toggleAttribute("data-rustcord-hidden", invalid || paid(item));
    }
    function filterNativeDialog(panel) {
        if (panel.closest(pickerSelector) || panel.querySelector(pickerSelector)) return;
        const headings = [...panel.querySelectorAll('h1,h2,h3,h4,h5,[role=heading],legend,[class*="sectionTitle_"],[class*="qualityTitle_"]')];
        const title = [panel.getAttribute("aria-label") || "", ...headings.map(h => h.textContent.trim())];
        if (!title.some(s => /^(?:Share Your Screen|Screen Share|Go Live|Partager (?:ton|votre|l[’']) ?écran|Partage d[’']écran|Diffuser en direct|Stream Quality|Qualité du (?:stream|partage))$/i.test(s))) return;
        for (const heading of headings.filter(h => nativeQuality.test(h.textContent.trim()))) {
            const group = heading.closest('section,fieldset,[role=group],[class*="qualitySettings_"]') ?? heading.parentElement;
            for (const item of group.querySelectorAll('label,[role=radio],[role=option],button,' + upsell)) {
                if (item.closest('[class*="sourceList_"],[class*="sourceTile_"],[role=tablist]')) continue;
                if (nativeOption.test(item.textContent.trim()) || paid(item)) filterNativeItem(item);
            }
        }
    }
    const meters = new Map();
    function showMeter(menu) {
        if (!menu.isConnected) return;
        const items = [...menu.querySelectorAll('[role^="menuitem"]:not([data-menus-fr])')].filter(el => el.closest('[role=menu]') === menu);
        const quality = items.find(el => /(^|-)stream-settings$/.test(el.id) ||
            /^(Qualité du (?:partage|stream)|Stream Quality)$/i.test(el.textContent.trim()));
        const integrated = items.find(el => el.id.endsWith("dorion-regler-video") ||
            (!el.id.endsWith("dorion-regler-video-more") && el.textContent.trim() === "Régler la vidéo"));
        const rates = items.some(el => /^\d+\s*(fps|i\/s)$/i.test(el.textContent.trim()));
        const sizes = items.some(el => /^\d{3,4}p$/i.test(el.textContent.trim()));
        const streamingMenu = items.some(el => /^(Arrêter de streamer|Stop Streaming)$/i.test(el.textContent.trim())) &&
            items.some(el => /^(Changer de stream|Change Windows|Change Stream)$/i.test(el.textContent.trim()));
        const submenu = /(?:^|-)stream-settings(?:-|$)/.test(menu.id) || (rates && sizes);
        if (!quality && !integrated && !streamingMenu && !submenu) return;
        for (const item of items) {
            if (item === quality || item === integrated) continue;
            if (submenu || paid(item)) filterNativeItem(item);
        }
        if (!items.length || submenu && !quality && !integrated) return;
        const local = !integrated && canAdjust();
        // Un sous-menu non remplacé peut aussi contenir des commandes audio.
        const hasSubmenu = quality?.matches('[aria-haspopup]:not([aria-haspopup="false"]),[aria-expanded]') ||
            quality?.querySelector('[role=menu]');
        if (quality !== integrated) quality?.toggleAttribute("data-rustcord-hidden", !hasSubmenu && !!(integrated || local || paid(quality)));
        const previousMeter = meters.get(menu);
        if (previousMeter) {
            if (previousMeter.local === local && previousMeter.anchor.isConnected) return;
            previousMeter.stop();
        }
        if (!integrated && !local && !common()?.ApplicationStreamingStore?.getCurrentUserActiveStream?.()) return;
        const anchor = integrated || quality || items[0];
        const host = anchor.closest('[class*="scroller_"]');
        const row = create("div");
        row.dataset.menusFr = "video";
        row.setAttribute("role", "note");
        row.title = "Flux mesuré à la sortie du PC. La qualité reçue peut varier selon le spectateur.";
        const value = create("div", "Mesure…", "color:var(--mf-text);font-weight:600;white-space:normal;margin-top:4px");
        row.append(create("span", "Vidéo envoyée"), value);
        const target = host && menu.contains(host) ? host : menu;
        const localButton = local ? addLocalButton(target, quality) : null;
        target.append(row);
        const previous = new WeakMap();
        const stop = () => {
            refreshes.get(row)?.stop();
            meters.delete(menu);
            localButton?.remove();
            row.remove();
        };
        meters.set(menu, {row, stop, anchor, local});
        whileVisible(row, 1000, async () => {
            if (menu.getClientRects().length) {
                let next;
                try { next = await outbound(previous); } catch { next = "Mesure indisponible"; }
                if (!row.isConnected) return;
                if (value.textContent !== next) value.textContent = next;
            }
        }, 0);
    }

    const build = () => String(window.GLOBAL_ENV?.BUILD_NUMBER ?? "");
    const validBuild = value => /^\d{4,12}$/.test(value);
    function canReload() {
        try {
            const stores = window.shelter?.flux?.stores;
            const modules = common();
            const c = {
                SelectedChannelStore: modules?.SelectedChannelStore ?? stores?.SelectedChannelStore,
                ApplicationStreamingStore: modules?.ApplicationStreamingStore ?? stores?.ApplicationStreamingStore
            };
            if (typeof c?.SelectedChannelStore?.getVoiceChannelId !== "function" ||
                typeof c?.ApplicationStreamingStore?.getCurrentUserActiveStream !== "function") return false;
            return !c.SelectedChannelStore.getVoiceChannelId() && !c.ApplicationStreamingStore.getCurrentUserActiveStream();
        } catch { return false; }
    }

    async function checkDiscordVersion(check, status, progress) {
        if (check.disabled) return;
        check.disabled = true;
        status.setAttribute("aria-busy", "true");
        status.dataset.state = "checking";
        status.textContent = "Vérification sur discord.com…";
        progress.hidden = false;
        try {
            let remote;
            try { remote = await window.__TAURI__?.core?.invoke("rustcord_discord_build"); }
            catch { /* Ancien client ou module autonome. */ }
            if (!validBuild(remote)) {
                const res = await fetch("https://discord.com/app", {
                    cache: "no-store", credentials: "omit", referrerPolicy: "no-referrer",
                    signal: AbortSignal.timeout(9000), redirect: "error"
                });
                if (!res.ok) throw Error();
                remote = (await res.text()).match(/"BUILD_NUMBER"\s*:\s*"?(\d+)/)?.[1];
            }
            if (!validBuild(remote)) throw Error();
            const local = build();
            status.dataset.state = validBuild(local) && +remote > +local ? "available" : "checked";
            status.textContent = !validBuild(local) ? "Version officielle " + remote + ". Version locale inconnue."
                : remote === local ? "Discord Web est à jour · version " + local
                : +remote > +local ? "Version " + remote + " disponible. Recharge Discord pour remplacer la version " + local + "."
                : "Version chargée " + local + " · version publiée " + remote + ".";
        } catch {
            status.dataset.state = "error";
            status.textContent = "Impossible de vérifier la version de Discord. Réessaie plus tard.";
        } finally {
            progress.hidden = true;
            status.setAttribute("aria-busy", "false");
            check.disabled = false;
        }
    }

    window.__TAURI__?.event?.listen("rustcord-check-idle", () => {
        if (canReload()) window.__TAURI__.core.invoke("rustcord_exit_for_update").catch(() => {});
    }).catch(() => {});

    function updates(heading) {
        const panel = heading.closest("shltr-rroot");
        if (!panel || panel.querySelector("[data-menus-fr=versions]")) return;
        if (!/^(Mises à jour|Nouveautés|Changelog)/.test(heading.textContent.trim())) return;
        // Les actions distantes de remplacement du client ne sont pas celles de RustCord.
        const oldAction = heading.querySelector("button");
        if (oldAction) oldAction.style.setProperty("display", "none", "important");
        heading.style.flexWrap = "wrap";
        heading.style.gap = "8px";
        const box = create("section");
        box.dataset.menusFr = "versions";
        const title = create("strong", "Discord Web · canal stable", "font-size:16px");
        const status = create("p", validBuild(build()) ? "Version chargée " + build() : "Version locale inconnue");
        status.setAttribute("role", "status");
        const progress = create("progress");
        progress.hidden = true;
        progress.setAttribute("aria-label", "Vérification de Discord Web");
        const controls = create("div", "", "display:flex;flex-wrap:wrap;gap:8px");
        const check = create("button", "Vérifier Discord");
        const reload = create("button", "Recharger Discord");
        check.type = reload.type = "button";
        const note = create("p", "", "margin:8px 0 0;color:var(--mf-muted)");
        const update = create("button", "Mettre à jour");
        update.type = "button";
        update.dataset.primary = "";
        const feedback = create("p", "Les menus en français et le partage vidéo sont inclus. RustCord redémarre avec la version de Discord Web disponible après l’installation.", "margin:5px 0 12px");
        feedback.setAttribute("role", "status");
        update.onclick = async event => {
            if (!event.isTrusted || update.disabled) return;
            update.disabled = true;
            feedback.textContent = "Ouverture de l’assistant de mise à jour…";
            try {
                const opened = await window.__TAURI__.core.invoke("rustcord_update");
                feedback.textContent = opened
                    ? "Vérifie la version dans l’assistant. Termine tes appels et partages avant le redémarrage."
                    : "Assistant indisponible. Télécharge l’installateur officiel de RustCord sur GitHub.";
            } catch {
                feedback.textContent = "Vérification indisponible. Télécharge la dernière version de RustCord sur GitHub.";
            } finally { update.disabled = false; }
        };
        const repo = create("a", "Voir sur GitHub");
        repo.href = "https://github.com/devnsanchez/RustCord/releases/latest";
        repo.target = "_blank";
        repo.rel = "noopener noreferrer";
        const actions = create("div", "", "display:flex;flex-wrap:wrap;gap:8px;align-items:center;margin-bottom:16px");
        actions.append(update, repo);
        const name = create("strong", "RustCord", "font-size:16px");
        window.__TAURI__?.app?.getVersion?.().then(v => { name.textContent = "RustCord · " + v; }).catch(() => {});
        controls.append(check, reload);
        box.append(name, feedback, actions, title, status, progress, controls, note);
        heading.after(box);
        function refreshButton() {
            const ok = canReload();
            reload.disabled = !ok;
            reload.style.opacity = ok ? "1" : "0.55";
            note.textContent = ok
                ? "Le rechargement ouvre la version officielle de Discord Web sans redémarrer RustCord."
                : "Rechargement suspendu pendant un appel, un partage ou l’initialisation de Discord.";
        }
        refreshButton();
        whileVisible(box, 1500, () => {
            if (reload.disabled === canReload()) refreshButton();
        });
        reload.onclick = event => {
            if (!event.isTrusted || !canReload()) return refreshButton();
            if (window.confirm("Recharger Discord Web maintenant ?") && canReload()) location.reload();
        };
        check.onclick = () => checkDiscordVersion(check, status, progress);
    }

    const ignored = '[data-menus-fr],[id^="chat-messages-"],[data-list-id="chat-messages"],[contenteditable=true]';
    const menus = '[role="menu"]';
    const containers = [ignored, menus, nativeDialogs].join(",");
    const sections = "shltr-rroot h2,shltr-rroot h3";
    const watched = [vcScope, settingsItem, menus, sections, nativeDialogs, '[role="listbox"]'].join(",");
    function inspect(added) {
        let pendingMenus, pendingDialogs, sidebars;
        function visit(el) {
            if (el.closest(ignored)) return;
            if (el.matches(vcScope)) {
                watchPanel(el, vc, el.matches(".vc-screen-picker-modal"));
                if (el.matches(".vc-settings-tab")) {
                    const sidebar = document.querySelector(settingsItem);
                    if (sidebar) navigation(sidebar, el);
                }
            }
            else if (el.matches(menus)) (pendingMenus ??= new Set()).add(el);
            else if (el.matches(nativeDialogs)) (pendingDialogs ??= new Set()).add(el);
            else if (el.matches(settingsItem)) navigation(el, null, sidebars ??= new Set());
            else if (el.matches(sections)) {
                if (/^(Mods du client et extensions|Client Mods & Plugins)$/.test(el.textContent.trim())) {
                    watchPanel(el.closest("shltr-rroot"), extra);
                }
                updates(el);
            } else if (el.matches('[role="listbox"]') && document.querySelector(".vc-settings-tab")) {
                watchPanel(el, vc);
            }
        }
        // Des lignes voisines partagent les mêmes ancêtres. Le cache reste
        // local à ce lot et suit le parent réel après les déplacements React.
        let parent, skip, menu, dialog;
        for (const root of added) {
            if (root.matches("h1,h2,h3,[role=heading]") && !root.closest(ignored) && Object.hasOwn(nav, root.textContent.trim())
                    && root.closest('[role=dialog]')?.querySelector(settingsItem)) localize(root, nav);
            if (root.parentElement !== parent) {
                parent = root.parentElement;
                skip = coveredByParent(root, added);
                const container = skip ? null : parent?.closest(containers);
                skip ||= !!container?.closest(ignored);
                if (!skip) {
                    menu = container?.closest(menus);
                    dialog = container?.closest(nativeDialogs);
                }
            }
            if (skip || root.matches(ignored)) continue;
            if (menu) (pendingMenus ??= new Set()).add(menu);
            if (dialog && !root.closest(pickerSelector)) (pendingDialogs ??= new Set()).add(dialog);
            if (root.matches(watched)) visit(root);
            if (root.firstElementChild) for (const el of root.querySelectorAll(watched)) visit(el);
        }
        pendingMenus?.forEach(showMeter);
        pendingDialogs?.forEach(dialog => {
            if (!dialog.querySelector(settingsItem)) filterNativeDialog(dialog);
        });
    }
    function releaseDetached() {
        for (const [panel, observer] of panels) {
            if (panel.isConnected && !panel.closest(ignored)) continue;
            observer.disconnect();
            panels.delete(panel);
        }
        if (!panels.size) lookup = undefined;
        for (const [menu, { row, stop, anchor }] of meters) {
            if (!menu.isConnected || !row.isConnected) stop();
            else if (!menu.contains(anchor)) {
                stop();
                showMeter(menu);
            }
        }
        for (const [el, task] of refreshes) if (!el.isConnected) task.stop();
    }
    function initialize() {
        menuStyles();
        setupVideo();
        const observer = new MutationObserver(records => {
            const tracking = panels.size || meters.size || refreshes.size;
            let added, removed, target, skip;
            for (const change of records) {
                if (tracking) removed ||= change.removedNodes.length > 0;
                if (!change.addedNodes.length) continue;
                // Ne pas matérialiser dans un Set les lignes de conversation et
                // le contenu saisi. Le parent est testé dans l'arbre final.
                if (change.target !== target) {
                    target = change.target;
                    skip = target.closest(ignored);
                }
                if (skip) continue;
                for (const el of change.addedNodes) {
                    if (el.nodeType === 1 && el.isConnected) (added ??= new Set()).add(el);
                }
            }
            if (removed) releaseDetached();
            if (added) inspect(added);
        });
        observer.observe(document.documentElement, {subtree: true, childList: true});
        inspect(new Set([document.documentElement]));
    }
    if (document.documentElement) initialize();
    else document.addEventListener("DOMContentLoaded", initialize, { once: true });
})();
