// Kamera, Mikrofon und Bildschirm fuer App-Fenster (room.media, wie arcade-v1). Dieses Fenster oeffnet die Geraete -
// die Seite der App ist eingesperrt und kann es nicht - und zeichnet die Bilder dort ueber die Seite, wo sie es sagt.
//
// Wege: nur WebRTC von Browser zu Browser, direkt oder ueber das Relay einer fremden Arcade (/rt/ice). NIE ueber die
// Leitung dieser Arcade: ein Paar ohne WebRTC-Verbindung bekommt weder Bild noch Ton (Regel des Nutzers 2026-12-22).
// Ausgehandelt wird auf dem Kanal 'm' der bestehenden Verbindung, Wort fuer Wort wie die Arcades (rtcsvc.rs):
//   {d: {type, sdp}} Angebot/Antwort · {x: id} dieser Strom ist der Bildschirm · {yours: 1} mach du das Angebot
// Jede Art (Kamera, Mikrofon, Bildschirm, sein Ton) hat je Richtung ihren eigenen Abschnitt.
//
// Zustimmung: eine Karte dieses Fensters vor dem ersten Mal, dann die Frage des Browsers. Solange etwas laeuft, steht es
// mit "Stop" in der Kopfzeile, wo die App nicht hinkommt; Stop vergisst die Zustimmung. Gesendet wird nur an Spieler,
// denen die App es freigibt (share); die Seite selbst sieht Bilder nur nach einer eigenen Karte (frames, levels).

const CAM = { most: 640, fps: 20, bitrate: 600000 }, SCR = { most: 1280, fps: 10, bitrate: 1500000 };
const LOUDEST = 4, TILES = 16, SPEAK_ON = 0.04, SPEAK_HOLD = 600;
const FRAME_MAX_W = 1920, FRAME_MAX_H = 1080, FRAME_MAX_FPS = 30;
const DRAWN_MOST = 1280, DRAWN_FPS = 24, DRAWN_LEAD = 0.08, DRAWN_PIECE_S = 10, DRAWN_QUEUE_S = 20;
const YIELD = 1500, AFTER = 4000, STUCK = 10000;
const KINDS = ['cam', 'mic', 'scr', 'snd'], isVideo = (k) => k === 'cam' || k === 'scr';
const NO_CUTOUT = 'this arcade cannot hide the background yet';
const NOT_DIRECT = 'not direct: pictures and sound only go from browser to browser here, and this player cannot be reached that way';

// env: tell(room, event, transfer) an die App · card(title, lines, yes, no) · name() der App · layer: Ebene ueber dem Rahmen · air: Anzeige in der Kopfzeile
export function makeMedia(env) {
  const seats = new Map();                         // Platz -> Raumname
  const ok = { cam: false, mic: false, scr: false, pictures: false, cut: false };
  let ctx = null;

  const say = (s, ev) => env.tell(seats.get(s), ev);
  const peerOf = (s, id) => (s.fast && s.fast.peers[id]) || null;
  const open = (peer) => !!peer && !!peer.pc && !!peer.m && peer.m.readyState === 'open' && !['failed', 'closed'].includes(peer.pc.connectionState);

  function mediaOf(name, s) {
    if (!s.media) {
      s.media = { stream: null, xstream: null, video: false, audio: false, screen: false, drawn: null, drawnSound: null,
        out: new MediaStream(), xout: new MediaStream(), share: {}, hear: {}, volume: {}, place: {}, muted: { video: false, audio: false, sound: false },
        tiles: {}, rx: {}, said: {}, voices: {}, frames: {}, levels: null, spatial: null, speaking: {}, mine: null };
      seats.set(s, name);
      s.media.watch = setInterval(() => watch(s), 150);
    }
    return s.media;
  }

  // ---------------- Ton: ein AudioContext fuer das Fenster
  function audio() {
    if (!ctx) ctx = new AudioContext();
    wake(ctx);
    return ctx;
  }
  // Vor dem ersten Klick haelt der Browser den Ton an; ein Klick in der App zaehlt auch
  function wake(c) { if (c.state === 'suspended' && (!navigator.userActivation || navigator.userActivation.hasBeenActive)) c.resume().catch(() => {}); }
  const buf = new Float32Array(1024);
  function loud(an) {
    if (!an) return 0;
    an.getFloatTimeDomainData(buf);
    let sum = 0; for (let i = 0; i < buf.length; i++) sum += buf[i] * buf[i];
    return Math.sqrt(sum / buf.length) * 1.5;
  }
  function analyser(c) { const a = c.createAnalyser(); a.fftSize = 1024; return a; }

  // ---------------- senden: je Verbindung und Art ein eigener Abschnitt
  const trackOf = (md, kind) => {
    const from = isVideo(kind) ? 'getVideoTracks' : 'getAudioTracks', st = kind === 'cam' || kind === 'mic' ? md.stream : md.xstream;
    return (st && st[from]()[0]) || null;
  };
  function wanted(s, peer, kind) {
    const md = s.media, sh = md.share[peer.p.id];
    return sh && sh[isVideo(kind) ? 'video' : 'audio'] ? trackOf(md, kind) : null;
  }
  // so gross, schnell und schwer wie in v1: eine Kamera hoechstens 640, ein Bildschirm hoechstens 1280 Punkte breit
  function limits(md, kind, track) {
    if (!isVideo(kind)) return { maxBitrate: kind === 'snd' ? 96000 : 32000 };
    const o = kind === 'scr' || md.screen ? SCR : CAM, st = track.getSettings();
    return { maxBitrate: o.bitrate, maxFramerate: o.fps, scaleResolutionDownBy: Math.max(1, Math.max(st.width || 0, st.height || 0) / o.most) };
  }
  function tune(md, kind, sender, track) {
    try {
      const p = sender.getParameters();
      if (!p.encodings || !p.encodings.length) return;
      Object.assign(p.encodings[0], limits(md, kind, track));
      sender.setParameters(p).catch(() => {});
    } catch {}
  }
  function sync(s, peer) {
    const md = s.media;
    if (!md || !open(peer)) return;
    const L = peer.link;
    for (const kind of KINDS) {
      const track = wanted(s, peer, kind), had = L.tx[kind];
      if (track && !had) {
        const second = kind === 'scr' || kind === 'snd';
        if (second && !L.saidX) { L.saidX = true; mSay(peer, { x: md.xout.id }); }
        L.tx[kind] = { t: peer.pc.addTransceiver(track, { direction: 'sendonly', streams: [second ? md.xout : md.out], sendEncodings: [limits(md, kind, track)] }), on: true, track };
        L.dirty = true;
      } else if (track && had.track !== track) {
        had.t.sender.replaceTrack(track).then(() => tune(md, kind, had.t.sender, track), () => {});
        had.track = track;
        if (!had.on) { had.on = true; had.t.direction = 'sendonly'; L.dirty = true; }
      } else if (!track && had && had.on) {
        had.t.sender.replaceTrack(null).catch(() => {});
        had.on = false; had.track = null; had.t.direction = 'inactive'; L.dirty = true;
      }
    }
    if (L.dirty) offerSoon(s, peer);
  }
  function syncAll(s) { if (s.fast) for (const peer of Object.values(s.fast.peers)) sync(s, peer); }

  // ---------------- aushandeln auf 'm'. Wer die groessere Kennung hat, gibt nach (und wartet darum kurz).
  function mSay(peer, o) { try { peer.m.send(JSON.stringify(o)); } catch {} }
  function offerSoon(s, peer, wait) {
    const L = peer.link;
    clearTimeout(L.timer);
    L.timer = setTimeout(() => offer(s, peer).catch(() => {}), wait !== undefined ? wait : L.polite && L.theirs ? YIELD : 0);
  }
  async function offer(s, peer) {
    const L = peer.link, pc = peer.pc;
    if (!open(peer) || L.making || !L.dirty) return;
    if (pc.signalingState !== 'stable') return;     // danach geht es weiter (settled)
    L.making = true; L.dirty = false;
    try {
      await pc.setLocalDescription();
      if (peer.pc === pc && pc.signalingState === 'have-local-offer') {
        mSay(peer, { d: { type: 'offer', sdp: pc.localDescription.sdp } });
        clearTimeout(L.stuck);
        L.stuck = setTimeout(() => undo(s, peer, pc), STUCK);
      }
    } catch { L.dirty = true; } finally { L.making = false; }
  }
  async function undo(s, peer, pc, wait) {
    if (peer.pc !== pc || pc.signalingState !== 'have-local-offer') return;
    try { await pc.setLocalDescription({ type: 'rollback' }); } catch { return; }
    peer.link.dirty = true;
    offerSoon(s, peer, wait);
  }
  function settled(s, peer) {
    const L = peer.link;
    clearTimeout(L.stuck);
    scan(s, peer);
    if (L.dirty) offerSoon(s, peer);
  }
  async function mHeard(name, s, peer, pc, text) {
    let o; try { o = JSON.parse(text); } catch { return; }
    if (!o || typeof o !== 'object' || peer.pc !== pc) return;
    const L = peer.link;
    if (typeof o.x === 'string') { L.xid = o.x.slice(0, 128); return; }
    if (o.yours) { L.theirs = true; await undo(s, peer, pc, AFTER); return; }
    const d = o.d;
    if (!d || typeof d.sdp !== 'string') return;
    if (d.type === 'offer') {
      L.theirs = true;
      const clash = L.making || pc.signalingState !== 'stable';
      if (clash && !L.polite) return;                // ihres faellt weg, unseres laeuft weiter
      mediaOf(name, s);
      try {
        if (clash) L.dirty = true;                   // unseres wird zurueckgenommen und kommt danach noch einmal
        await pc.setRemoteDescription({ type: 'offer', sdp: d.sdp });
        await pc.setLocalDescription();
        mSay(peer, { d: { type: 'answer', sdp: pc.localDescription.sdp } });
      } catch { mSay(peer, { yours: 1 }); }
      if (peer.pc === pc) settled(s, peer);
    } else if (d.type === 'answer' && pc.signalingState === 'have-local-offer') {
      try { await pc.setRemoteDescription({ type: 'answer', sdp: d.sdp }); } catch { return; }
      if (peer.pc === pc && s.media) settled(s, peer);
    }
  }

  // ---------------- empfangen: welche Abschnitte bringen gerade etwas
  function scan(s, peer) {
    const md = s.media, id = peer.p.id, L = peer.link, rx = {};
    for (const t of peer.pc.getTransceivers()) {
      if (!t.currentDirection || !t.currentDirection.includes('recv')) continue;
      const second = !!L.xid && L.sid.get(t) === L.xid, video = t.receiver.track.kind === 'video';
      rx[video ? (second ? 'scr' : 'cam') : second ? 'snd' : 'mic'] = t.receiver.track;
    }
    setRx(s, id, peer.p, rx);
  }
  function setRx(s, id, who, rx) {
    const md = s.media, video = !!(rx.cam || rx.scr), sound1 = !!rx.mic;
    if (Object.keys(rx).length) md.rx[id] = rx; else delete md.rx[id];
    for (const slot of ['mic', 'snd']) voice(s, slot === 'mic' ? id : `${id}#screen`, rx[slot] || null);
    drawAll(s);
    const is = (video ? 'v' : '') + (sound1 ? 'a' : '');
    if (is === (md.said[id] || '')) return;
    if (is) { md.said[id] = is; say(s, { type: 'media', member: who, video, audio: sound1 }); }
    else { delete md.said[id]; say(s, { type: 'media-off', member: who }); }
  }
  // Eine Stimme: Quelle -> Ort -> Abstand -> Lautstaerke. Gehoert wird sie erst, wenn die App es sagt (hear).
  function voice(s, key, track) {
    const md = s.media, had = md.voices[key];
    if (had && had.track === track) return;
    if (had) { for (const n of [had.src, had.an, had.pan, had.fade, had.vol]) { try { n.disconnect(); } catch {} } had.el.srcObject = null; delete md.voices[key]; }
    if (!track) return;
    const c = audio(), st = new MediaStream([track]), el = new Audio();
    el.muted = true; el.srcObject = st; el.play().catch(() => {});      // Chrome laesst einen fernen Ton nur fliessen, wenn ein Element ihn haelt
    const src = c.createMediaStreamSource(st), an = analyser(c), pan = c.createPanner(), fade = c.createGain(), vol = c.createGain();
    pan.panningModel = 'HRTF'; pan.distanceModel = 'linear'; pan.rolloffFactor = 0; vol.gain.value = 0;
    src.connect(an); src.connect(pan); pan.connect(fade); fade.connect(vol); vol.connect(c.destination);
    md.voices[key] = { track, el, src, an, pan, fade, vol };
    sound(s);
  }
  function sound(s) {
    const md = s.media;
    if (!md || !ctx) return;
    const sc = md.spatial, L = ctx.listener;
    if (sc && L.positionX) {
      const [p, f, u] = [sc.listener.p, sc.listener.f, sc.listener.u];
      L.positionX.value = p[0]; L.positionY.value = p[1]; L.positionZ.value = p[2];
      L.forwardX.value = f[0]; L.forwardY.value = f[1]; L.forwardZ.value = f[2];
      L.upX.value = u[0]; L.upY.value = u[1]; L.upZ.value = u[2];
    }
    for (const [key, o] of Object.entries(md.voices)) {
      const id = key.replace(/#screen$/, ''), at = sc && sc.sources[key];
      const level = key in md.volume ? md.volume[key] : id in md.volume ? md.volume[id] : 1;
      o.vol.gain.value = md.hear[id] ? level : 0;
      const lp = sc ? sc.listener.p : [L.positionX ? L.positionX.value : 0, L.positionY ? L.positionY.value : 0, L.positionZ ? L.positionZ.value : 0];
      const pos = at ? at.p : [lp[0], lp[1], lp[2] - 1];                // kein Ort: geradeaus
      if (o.pan.positionX) { o.pan.positionX.value = pos[0]; o.pan.positionY.value = pos[1]; o.pan.positionZ.value = pos[2]; }
      if (at) {
        const dist = Math.hypot(pos[0] - lp[0], pos[1] - lp[1], pos[2] - lp[2]);
        o.fade.gain.value = dist <= at.full ? 1 : dist >= at.end ? 0 : Math.cos(Math.PI / 2 * (dist - at.full) / (at.end - at.full)) ** 2;
        if (at.cone) { o.pan.coneInnerAngle = at.cone[0]; o.pan.coneOuterAngle = at.cone[1]; o.pan.coneOuterGain = at.cone[2]; }
      } else o.fade.gain.value = 1;
    }
  }

  // ---------------- die Bilder ueber der Seite und die Anzeige in der Kopfzeile
  function drawAll(s) {
    const md = s.media, keep = {};
    if (!md) return;
    if (md.stream && md.video) keep.me = trackOf(md, 'cam');
    if (md.xstream) keep['me#screen'] = trackOf(md, 'scr');
    for (const [id, rx] of Object.entries(md.rx)) {
      if (rx.cam) keep[id] = rx.cam;
      if (rx.scr) keep[`${id}#screen`] = rx.scr;
    }
    for (const k of Object.keys(md.tiles)) if (!keep[k]) { md.tiles[k].srcObject = null; md.tiles[k].remove(); delete md.tiles[k]; }
    for (const [k, track] of Object.entries(keep)) {
      let el = md.tiles[k];
      if (!el) {
        el = md.tiles[k] = document.createElement('video');
        el.muted = true; el.playsInline = true; el.autoplay = true; el.className = 'tile'; el.dataset.media = k;
        env.layer().append(el);
      }
      if (el._track !== track) { el._track = track; el.srcObject = new MediaStream([track]); el.play().catch(() => {}); }
      const at = md.place[k];
      if (at && at.w > 0 && at.h > 0) Object.assign(el.style, { opacity: '1', left: `${at.x}px`, top: `${at.y}px`, width: `${at.w}px`, height: `${at.h}px`, objectFit: at.fit, transform: at.mirror ? 'scaleX(-1)' : '' });
      else Object.assign(el.style, { opacity: '0', left: '0', top: '0', width: '1px', height: '1px' });   // laeuft weiter (frames), ohne zu sehen zu sein
    }
    sound(s);
    onAir();
  }
  function onAir() {
    let what = '';
    for (const s of seats.keys()) {
      const md = s.media, parts = [];
      if (md.xstream || md.screen) parts.push('your screen');
      if (md.stream) {
        if (md.video && !md.screen) parts.push(md.drawn ? 'the app\u2019s picture' : 'camera');
        if (md.audio) parts.push(md.drawnSound ? 'the app\u2019s sound' : 'microphone');
      }
      const n = Object.keys(md.share).filter((id) => open(peerOf(s, id))).length;
      if (parts.length) what = `On: ${parts.join(', ')}${md.muted.video && md.muted.audio ? ' (muted)' : ''} \u00b7 ${n ? `shared with ${n}` : 'shared with nobody'}`;
      if (Object.keys(md.frames).length || md.levels) what = what ? `${what} \u00b7 pictures shown in the app` : 'Pictures shown in the app';
    }
    env.air(what);
  }
  function stopEverything() {
    for (const k of Object.keys(ok)) ok[k] = false;                      // die App muss neu fragen
    for (const s of seats.keys()) stopAll(s);
  }

  // Alle 150 ms: wer spricht
  function watch(s) {
    const md = s.media, now = Date.now();
    if (!md) return;
    if (ctx) wake(ctx);
    const level = (who, lv) => {
      const st = md.speaking[who.id] || (md.speaking[who.id] = { on: false, at: 0 });
      if (lv > SPEAK_ON) st.at = now;
      const on = lv > SPEAK_ON || (st.on && now - st.at < SPEAK_HOLD);
      if (on !== st.on) { st.on = on; say(s, { type: 'media-speaking', member: who, on }); }
    };
    for (const id of Object.keys(md.rx)) {
      const peer = peerOf(s, id), v = md.voices[id];
      if (peer) level(peer.p, v && md.hear[id] ? loud(v.an) : 0);
    }
    if (s.me && (md.mine || (md.speaking[s.me.id] || {}).on)) level(s.me, md.mine && !md.muted.audio ? loud(md.mine.an) : 0);
  }
  // die eigene Stimme nur messen, nie abspielen
  function listenSelf(md) {
    if (md.mine) { try { md.mine.src.disconnect(); } catch {} md.mine = null; }
    const t = trackOf(md, 'mic');
    if (!t) return;
    const c = audio(), src = c.createMediaStreamSource(new MediaStream([t])), an = analyser(c);
    src.connect(an);
    md.mine = { src, an };
  }

  // ---------------- Bilder fuer die Seite selbst (nur nach eigener Karte)
  async function pictures() {
    if (ok.pictures) return;
    if (!(await env.card(`Let ${env.name()} see the pictures?`, ['Normally this window draws the camera pictures over the app and the app never gets them. This app asks for the pictures themselves, yours and those of the others.', 'It could use or store them. You can end this with Stop at the top.'], 'Allow', 'Not now'))) throw new Error('off: the player did not allow pictures in the app');
    ok.pictures = true;
  }
  function framesStop(md, key) { const f = md.frames[key]; if (f) clearInterval(f.timer); delete md.frames[key]; }
  function framesStart(s, key, want) {
    const md = s.media;
    framesStop(md, key);
    const f = md.frames[key] = { busy: false };
    f.timer = setInterval(() => {
      const el = md.tiles[key];
      if (s.media !== md || md.frames[key] !== f || f.busy || !el || !el.videoWidth || el.readyState < 2) return;
      const k = Math.min(1, want.w / el.videoWidth, want.h / el.videoHeight), w = Math.max(1, Math.round(el.videoWidth * k)), h = Math.max(1, Math.round(el.videoHeight * k)), t = Date.now();
      f.busy = true;
      createImageBitmap(el, { resizeWidth: w, resizeHeight: h }).then((bm) => {
        f.busy = false;
        if (s.media !== md || md.frames[key] !== f) { bm.close(); return; }
        const owner = key.replace(/#screen$/, '');
        say(s, { type: 'media-frame', key, member: owner === 'me' ? s.me : (peerOf(s, owner) || {}).p || null, t, w, h, bitmap: bm }, [bm]);
      }, () => { f.busy = false; });
    }, Math.round(1000 / want.fps));
  }
  function levelsTick(s) {
    const md = s.media, lv = md && md.levels, out = {};
    if (!lv) return;
    const c = lv.canvas || (lv.canvas = Object.assign(document.createElement('canvas'), { width: 4, height: 4 })), g = lv.g || (lv.g = c.getContext('2d', { willReadFrequently: true }));
    for (const key of lv.keys) {
      const el = md.tiles[key], v = md.voices[key];
      let rgb = null;
      if (el && el.videoWidth) {
        g.drawImage(el, 0, 0, 4, 4);
        const d = g.getImageData(0, 0, 4, 4).data, sum = [0, 0, 0];
        for (let i = 0; i < d.length; i += 4) for (let j = 0; j < 3; j++) sum[j] += d[i + j];
        rgb = sum.map((x) => Math.round(x / 16));
      }
      out[key] = { rgb, loud: Math.round(Math.min(1, v && md.hear[key.replace(/#screen$/, '')] ? loud(v.an) : 0) * 100) / 100 };
    }
    say(s, { type: 'media-levels', levels: out });
  }

  // ---------------- gezeichnetes Bild und gemachter Ton (start({drawn, sound: 'drawn'}))
  function drawnVideo(want) {
    const n = (v, lo, hi, d) => { v = Math.round(Number(v)); return Number.isFinite(v) && v > 0 ? Math.min(hi, Math.max(lo, v)) : d; };
    const w = n(want.width, 16, DRAWN_MOST, 640), h = n(want.height, 16, DRAWN_MOST, 360), fps = n(want.fps, 1, DRAWN_FPS, DRAWN_FPS);
    const canvas = Object.assign(document.createElement('canvas'), { width: w, height: h }), g = canvas.getContext('2d');
    g.fillStyle = '#000'; g.fillRect(0, 0, w, h);
    return { canvas, g, w, h, fps, track: canvas.captureStream(fps).getVideoTracks()[0] };
  }
  function drawnAudio() {
    const c = audio(), dest = c.createMediaStreamDestination();
    return { ctx: c, dest, next: 0, sources: new Set(), track: dest.stream.getAudioTracks()[0] };
  }
  function drawnFlush(ds) { for (const x of ds.sources) { try { x.onended = null; x.stop(); x.disconnect(); } catch {} } ds.sources.clear(); ds.next = 0; }
  function drawnOff(dv, ds) {
    if (dv) { dv.track.stop(); dv.canvas.width = dv.canvas.height = 0; }
    if (ds) { drawnFlush(ds); ds.track.stop(); }
  }
  function drawnDraw(md, bm) {
    const dv = md.drawn;
    try {
      if (!dv) throw new Error('no drawn video: start({drawn: {width, height, fps}}) first');
      if (!bm || !bm.width || !bm.height) throw new Error('draw takes an ImageBitmap');
      const k = Math.min(dv.w / bm.width, dv.h / bm.height), w = bm.width * k, h = bm.height * k;
      dv.g.fillStyle = '#000'; dv.g.fillRect(0, 0, dv.w, dv.h);
      dv.g.drawImage(bm, (dv.w - w) / 2, (dv.h - h) / 2, w, h);
    } finally { try { if (bm && bm.close) bm.close(); } catch {} }
  }
  function drawnPlay(md, m) {
    const ds = md.drawnSound;
    if (!ds) throw new Error('no drawn sound: start({sound: \'drawn\'}) first');
    const queued = () => Math.max(0, Math.round((ds.next - ds.ctx.currentTime) * 1000));
    if (m.flush) { drawnFlush(ds); return { queued_ms: 0 }; }
    const x = m.samples, rate = Math.round(Number(m.rate));
    if (!(x instanceof Float32Array)) throw new Error('play takes a Float32Array of mono samples');
    if (!(rate >= 8000 && rate <= 48000)) throw new Error('a rate is 8000 to 48000');
    if (!x.length) return { queued_ms: queued() };
    if (x.length > rate * DRAWN_PIECE_S) throw new Error(`at most ${DRAWN_PIECE_S} s in one play`);
    if (queued() > DRAWN_QUEUE_S * 1000) throw new Error(`busy: ${DRAWN_QUEUE_S} s are queued already`);
    wake(ds.ctx);
    const b = ds.ctx.createBuffer(1, x.length, rate), src = ds.ctx.createBufferSource(), at = Math.max(ds.next, ds.ctx.currentTime + DRAWN_LEAD);
    b.copyToChannel(x, 0);
    src.buffer = b; src.connect(ds.dest);            // nur in den Anruf, nie in diese Lautsprecher
    src.onended = () => { ds.sources.delete(src); src.disconnect(); };
    ds.sources.add(src); src.start(at); ds.next = at + b.duration;
    return { queued_ms: queued() };
  }

  // ---------------- an und aus
  function stopStream(s) {
    const md = s.media;
    if (md.stream) md.stream.getTracks().forEach((t) => t.stop());
    md.stream = null; md.video = md.audio = md.screen = false;
    drawnOff(md.drawn, md.drawnSound);
    md.drawn = md.drawnSound = null;
  }
  function stopScreen(s, told) {
    const md = s.media;
    if (!md.xstream) return;
    md.xstream.getTracks().forEach((t) => t.stop());
    md.xstream = null;
    syncAll(s); drawAll(s);
    if (told) say(s, { type: 'media-state', state: 'screen-off' });
  }
  function stopAll(s, quiet) {
    const md = s.media;
    if (!md) return;
    const had = !!(md.stream || md.xstream);
    stopStream(s); stopScreen(s, false); listenSelf(md);
    md.share = {};
    for (const k of Object.keys(md.frames)) framesStop(md, k);
    if (md.levels) { clearInterval(md.levels.timer); md.levels = null; }
    syncAll(s); drawAll(s);
    if (had && !quiet) say(s, { type: 'media-state', state: 'off' });
  }
  async function allowed(s, want, cutout) {
    const need = KINDS.filter((k) => want[k] && !ok[k]), words = { cam: 'camera', mic: 'microphone', scr: 'screen' };
    if (!need.length && !(cutout && !ok.cut)) return;
    const what = (need.length ? need : ['cam']).map((k) => words[k]).join(' and ');
    const lines = ['The app decides which players in this room see or hear you. Pictures and sound go encrypted from browser to browser, or through another arcade\u2019s relay when there is no direct way; never over this arcade.',
      'While it is on, it says so at the top of this window, with Stop beside it.'];
    if (cutout) lines.unshift('The app wants to hide your background. This arcade cannot do that yet: the others would see your room.');
    if (!(await env.card(`Let ${env.name()} use your ${what}?`, lines, 'Allow', 'Not now'))) {
      say(s, { type: 'media-state', state: 'denied' });
      throw new Error('denied');
    }
    for (const k of need) ok[k] = true;
    if (cutout) ok.cut = true;
  }
  async function pickScreen(withSound) {
    const md = navigator.mediaDevices;
    if (!(md && md.getDisplayMedia)) throw new Error('no screen');
    // der Browser verlangt einen frischen Klick; ist er zu lange her, holt ihn eine Karte
    if (navigator.userActivation && !navigator.userActivation.isActive
      && !(await env.card('Choose what to share', ['Your browser asks next which screen, window or tab the others may see.'], 'Choose', 'Not now'))) throw new Error('cancelled');
    try { return await md.getDisplayMedia({ video: { width: { max: 1920 }, height: { max: 1080 }, frameRate: { max: 15 } }, audio: !!withSound }); }
    catch (e) { throw new Error(e && e.name === 'NotAllowedError' ? 'cancelled' : String((e && (e.name || e.message)) || e)); }
  }
  async function start(s, m) {
    const md = s.media, want = { video: !!m.video, audio: !!m.audio, screen: !!m.screen, sound: !!(m.sound && m.screen), drawn: m.drawn && typeof m.drawn === 'object' ? m.drawn : null, drawnSound: !!m.drawnSound };
    const cutout = m.cutout ? String(m.cutout) : '';
    if (cutout && !CUTS.includes(cutout)) throw new Error(`a cutout is ${CUTS.join(', ')} or none`);
    if (cutout && want.drawn) throw new Error('the cutout is for a camera');
    if (want.drawn && want.screen) throw new Error('drawn pictures go where the camera\u2019s go: ask for drawn or screen, not both');
    if (want.drawn || want.screen) want.video = false;
    if (want.drawnSound) want.audio = false;
    if (!want.video && !want.audio && !want.screen && !want.drawn && !want.drawnSound) throw new Error('ask for video, audio, screen or a pair');
    await allowed(s, { cam: want.video, mic: want.audio, scr: want.screen }, want.video && cutout);
    const stream = new MediaStream(), take = (x) => x.getTracks().forEach((t) => stream.addTrack(t)), drop = () => stream.getTracks().forEach((t) => t.stop());
    if (want.screen) { const x = await pickScreen(want.sound); x.getVideoTracks().forEach((t) => { t.contentHint = 'detail'; }); take(x); }
    if (want.video || want.audio) {
      try {
        take(await navigator.mediaDevices.getUserMedia({
          video: want.video ? { width: { ideal: 640, max: 1280 }, height: { ideal: 480, max: 1280 }, ...(m.facing ? { facingMode: { ideal: m.facing } } : {}) } : false,
          audio: want.audio ? { echoCancellation: true, noiseSuppression: true, autoGainControl: true } : false,
        }));
      } catch { drop(); say(s, { type: 'media-state', state: 'denied' }); throw new Error('denied'); }
    }
    if (s.media !== md) { drop(); throw new Error('the room was left'); }
    let dv = null, ds = null;
    if (want.drawn) { dv = drawnVideo(want.drawn); stream.addTrack(dv.track); }
    if (want.drawnSound) { ds = drawnAudio(); stream.addTrack(ds.track); }
    stopStream(s);
    Object.assign(md, { stream, drawn: dv, drawnSound: ds, video: stream.getVideoTracks().length > 0, audio: stream.getAudioTracks().length > 0 });
    md.screen = want.screen && md.video;
    mutes(md); listenSelf(md);
    stream.getTracks().forEach((t) => t.addEventListener('ended', () => {        // im Browser beendet oder Geraet weg
      if (md.stream !== stream || !stream.getTracks().includes(t)) return;
      const shown = md.screen && t.kind === 'video';
      stream.removeTrack(t);
      md.video = stream.getVideoTracks().length > 0; md.audio = stream.getAudioTracks().length > 0; if (!md.video) md.screen = false;
      if (!md.video && !md.audio) md.stream = null;
      listenSelf(md); syncAll(s); drawAll(s);
      say(s, { type: 'media-state', state: shown ? 'screen-off' : md.stream ? 'on' : 'off' });
    }));
    syncAll(s); drawAll(s);
    say(s, { type: 'media-state', state: 'on' });
    const out = { video: md.video, audio: md.audio, screen: md.screen };
    if (dv) out.drawn = { width: dv.w, height: dv.h, fps: dv.fps };
    if (ds) out.drawnSound = true;
    if (cutout) Object.assign(out, { cutout: 'off', cutoutWhy: want.video ? NO_CUTOUT : 'no camera' });
    return out;
  }
  const CUTS = ['blur', 'composite', 'transparent'];
  function mutes(md) {
    const set = (k, off) => { const t = trackOf(md, k); if (t) t.enabled = !off; };
    set('cam', md.muted.video); set('mic', md.muted.audio); set('snd', md.muted.sound);
  }
  function spatialClean(scene) {
    if (!scene || typeof scene !== 'object') return null;
    const v3 = (a, d) => (Array.isArray(a) && a.length === 3 && a.every((x) => Number.isFinite(Number(x))) ? a.map(Number) : d);
    const l = scene.listener || {}, out = { listener: { p: v3(l.p, [0, 0, 0]), f: v3(l.f, [0, 0, -1]), u: v3(l.u, [0, 1, 0]) }, sources: {} };
    for (const [k, x] of Object.entries(scene.sources && typeof scene.sources === 'object' ? scene.sources : {}).slice(0, TILES)) {
      const o = x || {}, cone = Array.isArray(o.cone) ? o.cone.map(Number) : null, full = Math.max(0, Number(o.full) || 0);
      out.sources[k] = { p: v3(o.p, [0, 0, 0]), full, end: Math.max(full + 0.01, Number(o.end) || 30), cone: cone && cone.length === 3 && cone.every(Number.isFinite) ? cone : null };
    }
    return out;
  }

  async function door(name, s, m) {
    if (!s.fast) throw new Error('media needs a room joined with {fast: true}');
    const md = mediaOf(name, s), player = (id) => { if (!peerOf(s, id)) throw new Error('no such player'); return id; };
    const owner = (key) => { const id = key.replace(/#screen$/, ''); if (id !== 'me') player(id); return key; };
    switch (m.do) {
      case 'start': return start(s, m);
      case 'stop': stopAll(s); return {};
      case 'screen': {
        if (!m.on) { stopScreen(s, false); return {}; }
        await allowed(s, { scr: true });
        const x = await pickScreen(m.sound);
        if (s.media !== md) { x.getTracks().forEach((t) => t.stop()); throw new Error('the room was left'); }
        if (md.xstream) md.xstream.getTracks().forEach((t) => t.stop());
        md.xstream = x; md.muted.sound = false;
        x.getVideoTracks().forEach((t) => { t.contentHint = 'detail'; t.addEventListener('ended', () => { if (md.xstream === x) stopScreen(s, true); }); });
        syncAll(s); drawAll(s);
        return x.getAudioTracks().length ? { sound: true } : {};
      }
      case 'share': {
        const id = player(String(m.peer || '')), peer = peerOf(s, id);
        const kinds = m.on && typeof m.on === 'object' ? { video: !!m.on.video, audio: !!m.on.audio } : { video: !!m.on, audio: !!m.on };
        if (!kinds.video && !kinds.audio) { delete md.share[id]; sync(s, peer); onAir(); return {}; }
        // steht die Verbindung der Browser noch nicht, gilt die Freigabe, sobald sie steht
        if (!open(peer) && !env.coming(peer)) throw new Error(NOT_DIRECT);
        md.share[id] = kinds;
        sync(s, peer); onAir();
        return { sending: open(peer) && !!(md.stream || md.xstream) };
      }
      case 'hear': { const id = player(String(m.peer || '')); if (m.on) md.hear[id] = true; else delete md.hear[id]; sound(s); return {}; }
      case 'volume': {
        const level = Number(m.level);
        if (!Number.isFinite(level)) throw new Error(`a volume is a number from 0 to ${LOUDEST}`);
        md.volume[String(m.peer || '')] = Math.min(LOUDEST, Math.max(0, level));
        sound(s); return {};
      }
      case 'place': {
        const key = owner(String(m.who || '')), r = m.rect, n = (v) => (Number.isFinite(Number(v)) ? Number(v) : 0);
        if (r == null) delete md.place[key];
        else {
          if (!md.place[key] && Object.keys(md.place).length >= TILES) throw new Error('too many pictures');
          md.place[key] = { x: n(r.x), y: n(r.y), w: Math.max(0, n(r.w)), h: Math.max(0, n(r.h)), fit: m.fit === 'contain' ? 'contain' : 'cover', mirror: !!m.mirror };
        }
        drawAll(s); return {};
      }
      case 'mute':
        for (const k of ['video', 'audio', 'sound']) if (typeof m[k] === 'boolean') md.muted[k] = m[k];
        mutes(md); onAir();
        return { muted: { ...md.muted } };
      case 'frames': {
        const key = String(m.key || '');
        if (!m.size) { framesStop(md, key); onAir(); return {}; }
        owner(key); await pictures();
        if (s.media !== md) throw new Error('the room was left');
        const n = (v, lo, hi) => { v = Number(v); return Number.isFinite(v) ? Math.min(hi, Math.max(lo, Math.round(v))) : hi; };
        framesStart(s, key, { w: n(m.size.w, 16, FRAME_MAX_W), h: n(m.size.h, 16, FRAME_MAX_H), fps: n(m.size.fps, 1, FRAME_MAX_FPS) });
        onAir(); return {};
      }
      case 'levels': {
        const keys = Array.isArray(m.keys) ? m.keys.slice(0, TILES).map(String) : [];
        if (md.levels) { clearInterval(md.levels.timer); md.levels = null; }
        if (keys.length) { await pictures(); if (s.media !== md) throw new Error('the room was left'); md.levels = { keys, timer: setInterval(() => levelsTick(s), 500) }; }
        onAir(); return {};
      }
      case 'spatial': md.spatial = spatialClean(m.scene); sound(s); return {};
      case 'cutout': {
        const mode = m.mode ? String(m.mode) : '';
        if (mode && !CUTS.includes(mode)) throw new Error(`a cutout is ${CUTS.join(', ')} or none`);
        return mode ? { cutout: 'off', cutoutWhy: NO_CUTOUT } : {};
      }
      case 'draw': drawnDraw(md, m.bitmap); return {};
      case 'play': return drawnPlay(md, m);
      case 'shown': return {};
      default: throw new Error('media ops are start, stop, screen, share, hear, volume, place, mute, frames, spatial, levels, cutout, draw and play');
    }
  }

  return {
    door, stopEverything,
    can: () => typeof RTCPeerConnection === 'function' && !!(navigator.mediaDevices && navigator.mediaDevices.getUserMedia),
    canScreen: () => !!(navigator.mediaDevices && navigator.mediaDevices.getDisplayMedia),
    // Eine neue Verbindung zu einem Spieler (window.js fastPc): der Kanal 'm' und was darauf ankommt
    link(name, s, peer, pc) {
      if (peer.link) { clearTimeout(peer.link.timer); clearTimeout(peer.link.stuck); }
      const L = peer.link = { tx: {}, sid: new Map(), xid: '', saidX: false, dirty: false, making: false, theirs: false, polite: s.me.id > peer.p.id, timer: 0, stuck: 0 };
      const m = peer.m = pc.createDataChannel('m', { negotiated: true, id: 2, ordered: true });
      let row = Promise.resolve();                   // eins nach dem anderen, in der Reihenfolge der Ankunft
      m.onopen = () => { if (peer.pc === pc && s.media) { sync(s, peer); onAir(); } };
      m.onmessage = (ev) => { if (typeof ev.data === 'string') row = row.then(() => mHeard(name, s, peer, pc, ev.data)).catch(() => {}); };
      pc.addEventListener('track', (ev) => { L.sid.set(ev.transceiver, ev.streams[0] ? ev.streams[0].id : ''); });
      if (s.media && s.media.rx[peer.p.id]) setRx(s, peer.p.id, peer.p, {});      // die alte Verbindung bringt nichts mehr
    },
    // Ein Spieler ist weg; keep: nur die Verbindung ist neu, was die App fuer ihn gesagt hat, gilt weiter
    gone(s, peer, keep) {
      const md = s.media, id = peer.p.id;
      if (peer.link) { clearTimeout(peer.link.timer); clearTimeout(peer.link.stuck); }
      if (!md) return;
      setRx(s, id, peer.p, {});
      if (keep) return;
      delete md.share[id]; delete md.hear[id]; delete md.place[id]; delete md.place[`${id}#screen`]; delete md.speaking[id];
      framesStop(md, id); framesStop(md, `${id}#screen`);
      onAir();
    },
    // Der Raum ist verlassen: alles aus
    close(s) {
      const md = s.media;
      if (!md) return;
      stopAll(s, true);
      for (const key of Object.keys(md.voices)) voice(s, key, null);
      clearInterval(md.watch);
      for (const el of Object.values(md.tiles)) { el.srcObject = null; el.remove(); }
      seats.delete(s);
      s.media = null;
      onAir();
    },
  };
}
