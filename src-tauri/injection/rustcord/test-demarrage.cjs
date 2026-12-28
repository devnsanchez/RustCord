// Test des données échangées après sélection. Aucun navigateur ni périphérique.
const test = require("node:test");
const assert = require("node:assert/strict");
const {runInNewContext} = require("node:vm");
const {readFileSync} = require("node:fs");
const {join} = require("node:path");
const script = readFileSync(join(__dirname,"dist/menus.js"), "utf8");
const from = script.indexOf("function initialPreferences");
const values = script.slice(script.indexOf("const resolutions ="),script.indexOf("function webShare()"));
const to = script.indexOf("function sourcePanel",from);
assert.ok(from >= 0 && to > from);

test("Une demande répétée reste silencieuse, seule une diffusion active est signalée", () => {
    const source = script.slice(script.indexOf("function captureFailure"),script.indexOf("function watchNativeShare"));
    const messages = [];
    const fail = runInNewContext(source + "\ncaptureFailure", {captureNotice:value => messages.push(value)});
    fail(new DOMException("Choix en attente", "AbortError"), true);
    fail(new DOMException("Annulation", "NotAllowedError"), true);
    assert.deepEqual(messages, []);
    fail(new DOMException("RustCord/options", "NotReadableError"), true);
    fail(new DOMException("RustCord/transport", "NotReadableError"), true);
    fail(new DOMException("RustCord/busy", "NotReadableError"), true);
    assert.match(messages[0], /panneau/);
    assert.match(messages[1], /connexion vidéo/);
    assert.match(messages[2], /déjà ton écran/);
});

test("La vidéo Windows se ferme si Discord abandonne le partage ou ne se connecte jamais", () => {
    const watch = script.slice(script.indexOf("function watchNativeShare"),script.indexOf("function monitorStart"));
    for (const connected of [false,true]) {
        let time = 0, active = connected, timer;
        const notices = [];
        const track = {readyState:"live", stop(){ this.readyState = "ended"; }};
        const fn = runInNewContext(watch + "\nwatchNativeShare", {
            setTimeout:cb => { timer = cb; }, Date:{now:() => time}, captureNotice:s => notices.push(s)
        });
        fn(track, {getCurrentUserActiveStream:() => active});
        assert.equal(track.readyState,"live");
        time = connected ? 1500 : 30000;
        active = false;
        timer();
        assert.equal(track.readyState,"ended");
        assert.equal(notices.length,connected ? 0 : 1);
    }
});

test("La coupure du son depuis RustCord est signalée une fois sans interrompre la vidéo", () => {
    const watch = script.slice(script.indexOf("function watchNativeShare"),script.indexOf("function monitorStart"));
    const notices = [], settings = [];
    let timer;
    const fn = runInNewContext(watch + "\nwatchNativeShare", {
        setTimeout:cb => { timer = cb; }, captureNotice:s => notices.push(s),
        common:() => ({FluxDispatcher:{dispatch:s => settings.push(s)}})
    });
    const track = {readyState:"live", stop(){assert.fail("Vidéo interrompue");}};
    const audio = {readyState:"live"};
    fn(track,{getCurrentUserActiveStream:() => true},audio);
    audio.readyState = "ended";
    timer();
    timer();
    assert.equal(notices.length,1);
    assert.equal(settings.length,1);
    assert.equal(settings[0].soundshareEnabled,false);
});
function fixture({audio = true, refused, unavailable, ended, caps = {}, readOnly = false, restrictOwnAudio = true} = {}) {
    const calls = [], notices = [], settings = [], changes = [], monitors = [];
    const common = () => ({FluxDispatcher:{dispatch: value => settings.push(value)}});
    const devices = {getSupportedConstraints: () => ({restrictOwnAudio})};
    const api = runInNewContext(values + "let lastQuality;" + script.slice(from,to) + "\nstartCapture", {
        common, DOMException, captureNotice: s => notices.push(s), monitorStart: t => monitors.push(t)
    });
    const video = {
        kind:"video", readyState: ended ? "ended" : "live",
        getSettings: () => ({width:3440,height:1440,displaySurface:"monitor"}),
        getCapabilities: () => caps,
        applyConstraints: async constraints => {
            changes.push(constraints);
            if (readOnly) throw new DOMException("Unsupported","OverconstrainedError");
        },
        stop() { this.readyState = "ended"; }
    };
    const sound = {kind:"audio",readyState:"live",stop() { this.readyState = "ended"; }};
    const stream = {
        getVideoTracks: () => unavailable ? [] : [video],
        getAudioTracks: () => audio ? [sound] : [],
        getTracks() { return [...this.getVideoTracks(), ...this.getAudioTracks()]; }
    };
    function choose(options) {
        assert.equal(this,devices);
        calls.push(options);
        return refused ? Promise.reject(refused) : Promise.resolve(stream);
    }
    return {
        video, sound, stream, calls, settings, notices, changes, monitors,
        run: (prefs={}, options={}, direct) => api(choose, devices,
            Object.freeze({audio:true,video:Object.freeze({width:{exact:1920},height:{min:1080}}),...options}),
            {sound:true,resolution:1080,fps:60,hint:"detail",...prefs}, direct)
    };
}
test("Son PC sur demande, sans sélecteur WebView2 et sans microphone", async () => {
    const f = fixture();
    const args = [];
    const pick = Object.assign(async options => {args.push(options); return f.stream;}, {supportsAudio:true});
    const task = f.run({pcSound:true, sound:false}, {}, pick);
    assert.equal(f.settings.length,0);
    assert.equal(await task, f.stream);
    assert.deepEqual({...args[0]}, {fps:60,resolution:1080,hint:"detail",sound:true});
    assert.equal(f.calls.length,0);
    assert.equal(f.settings[0].soundshareEnabled,true);
    assert.equal(f.monitors[0], f.video);
});
test("Aucun son PC sans accord, en cas d’exclusion ou sur une version sans prise en charge", async () => {
    for (const [prefs,options,available] of [[{}, {}, true],[{pcSound:true},{audio:false},true],
            [{pcSound:true},{systemAudio:"exclude"},true],[{pcSound:true},{},false]]) {
        const f = fixture({audio:false});
        const pick = Object.assign(async o => {assert.ok(!o.sound);return f.stream;}, {supportsAudio:available});
        assert.equal(await f.run(prefs,options,pick),f.stream);
        assert.equal(f.calls.length,0);
        assert.equal(f.settings[0].soundshareEnabled,false);
        assert.deepEqual(f.notices,[]);
    }
});
test("La qualité du panneau natif est transmise à Discord et son choix de couper le son est respecté",async () => {
    const f = fixture({audio:false});
    f.stream.rustcordQuality = {resolution:720,fps:30,sound:false};
    const pick = Object.assign(async () => f.stream, {supportsAudio:true,unified:true});
    assert.equal(await f.run({pcSound:true},{},pick),f.stream);
    assert.equal(f.settings[0].resolution,720);
    assert.equal(f.settings[0].frameRate,30);
    assert.equal(f.settings[0].soundshareEnabled,false);
    assert.equal(f.notices.length,0);
});
test("Si le PC refuse le son, garder la vidéo et prévenir une seule fois", async () => {
    const f = fixture({audio:false});
    const pick = Object.assign(async () => f.stream, {supportsAudio:true});
    assert.equal(await f.run({pcSound:true}, {}, pick), f.stream);
    assert.equal(f.video.readyState,"live");
    assert.equal(f.settings[0].soundshareEnabled,false);
    assert.equal(f.notices.length,1);
    assert.match(f.notices[0],/son du PC/);
});
test("Écran entier Windows, une seule sélection et vidéo seule même si le son était activé", async () => {
    const f = fixture({audio:false});
    let selections = 0;
    const task = f.run({fps:120,resolution:0}, {}, async prefs => {
        selections++;
        assert.deepEqual({...prefs},{fps:120,resolution:0,hint:"detail"});
        return f.stream;
    });
    assert.equal(f.settings.length,0);
    assert.equal(await task, f.stream);
    assert.equal(f.calls.length,0);
    assert.equal(selections,1);
    assert.equal(f.settings[0].soundshareEnabled,false);
    assert.equal(f.settings[0].frameRate,120);
    assert.equal(f.monitors[0],f.video);
});
test("Échec du sélecteur Windows sans seconde demande WebView2", async () => {
    for (const name of ["NotAllowedError","NotReadableError"]) {
        const f = fixture();
        await assert.rejects(f.run({}, {}, async () => { throw new DOMException("Test",name); }), {name});
        assert.equal(f.calls.length,0);
        assert.equal(f.settings.length,0);
    }
});
test("Exclusions et préférences du sélecteur standard", async () => {
    for (const extra of [{monitorTypeSurfaces:"exclude"}, {controller:{}}, {preferCurrentTab:true}]) {
        const f = fixture();
        await f.run({}, {...extra,video:{displaySurface:{exact:"monitor"}}}, () => assert.fail());
        assert.equal(f.calls.length,1);
        assert.equal(f.calls[0].video,true);
    }
    const f = fixture();
    await f.run({}, {monitorTypeSurfaces:"exclude",video:{displaySurface:"monitor"}});
    assert.equal(f.calls[0].video,true);
    assert.equal(f.calls[0].monitorTypeSurfaces,"exclude");
});
test("Sélection Windows unique, vidéo sans audio, même flux et proportions conservées",async () => {
    const f = fixture({audio:false});
    const task = f.run();
    assert.equal(f.calls.length,1);
    assert.equal(f.calls[0].video,true);
    assert.equal(f.settings.length,0);
    assert.equal(await task, f.stream);
    assert.equal(f.video.readyState,"live");
    assert.equal(f.video.contentHint,"detail");
    assert.equal(f.changes[0].width.ideal,2580);
    assert.equal(f.changes[0].height.ideal,1080);
    assert.equal(f.settings[0].frameRate,60);
    assert.equal(f.settings[0].soundshareEnabled,false);
    assert.equal(f.monitors[0],f.video);
    assert.match(f.notices[0],/sans piste audio/);
});
test("4K 120, Source et format supérieur à l'écran",async () => {
    for (const [resolution,h,rate,actual] of [[2160,2160,120,2160],[0,2160,60,0],[2160,1440,30,0]]) {
        const f = fixture({caps:{width:{max:Math.round(h*16/9)},height:{max:h},frameRate:{max:rate}}});
        assert.equal(await f.run({resolution,fps:120}),f.stream);
        assert.equal(f.changes[0].height.ideal,h);
        assert.equal(f.settings[0].resolution,actual);
        assert.equal(f.settings[0].frameRate,rate);
        assert.equal(f.settings[0].soundshareEnabled,true);
    }
});
test("Vidéo seule et refus des préférences facultatives",async () => {
    for (const [prefs,options] of [[{sound:false},{}],[{},{audio:false}],[{},{systemAudio:"exclude"}]]) {
        const f = fixture({readOnly:true,audio:false});
        assert.equal(await f.run(prefs,options), f.stream);
        assert.equal(f.calls[0].audio,false);
        assert.equal(f.calls[0].systemAudio,"exclude");
        assert.equal(f.video.readyState,"live");
    }
});
test("Annulation, refus ou échec audio, aucune relance ni changement de profil", async () => {
    for (const name of ["AbortError","NotAllowedError","NotReadableError"]) {
        const refused = new DOMException("simulé",name);
        const f = fixture({refused});
        await assert.rejects(f.run(), e => e === refused);
        assert.equal(f.calls.length,1);
        assert.equal(f.settings.length,0);
        assert.equal(f.monitors.length,0);
    }
});
test("Pas de piste audio orpheline si Windows ne fournit aucune vidéo exploitable",async () => {
    for (const options of [{unavailable:true},{ended:true}]) {
        const f = fixture(options);
        await assert.rejects(f.run(),{name:"NotReadableError"});
        assert.equal(f.sound.readyState,"ended");
        assert.equal(f.settings.length,0);
    }
});
test("Si la source se ferme pendant les réglages, libérer le son sans modifier le profil",async () => {
    const f = fixture();
    f.video.applyConstraints = async () => { await Promise.resolve(); f.video.stop(); };
    await assert.rejects(f.run(), {name:"NotReadableError"});
    assert.equal(f.sound.readyState, "ended");
    assert.equal(f.settings.length, 0);
    assert.equal(f.monitors.length, 0);
});
test("Les préférences audio et les exclusions de fenêtre sont conservées",async () => {
    const audio = Object.freeze({echoCancellation:false, suppressLocalAudioPlayback:true});
    for (const restrictOwnAudio of [true,false]) {
        for (const windowAudio of [undefined,"exclude","system"]) {
            const f = fixture({restrictOwnAudio});
            await f.run({}, {audio, windowAudio});
            assert.deepEqual({...f.calls[0].audio}, restrictOwnAudio ? {...audio,restrictOwnAudio:true} : audio);
            assert.equal(f.calls[0].windowAudio, windowAudio ?? (restrictOwnAudio ? "window" : undefined));
        }
    }
});
