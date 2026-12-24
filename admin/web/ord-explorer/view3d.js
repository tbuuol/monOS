// 3D-Inschriften (glTF/GLB) mit three.js (liegt daneben, MIT). Erst nach einem Klick geladen. Ziehen dreht, Rad oder zwei
// Finger holen naeher; sonst dreht es sich langsam von selbst.
import * as T from './three/three.module.js';
import { GLTFLoader } from './three/GLTFLoader.js';

export async function show(el, src, still) {
  const g = await new GLTFLoader().loadAsync(src);
  if (!still()) return;
  const r = new T.WebGLRenderer({ antialias: true, alpha: true });
  r.setPixelRatio(Math.min(devicePixelRatio, 2));
  el.append(r.domElement);
  const scene = new T.Scene(), cam = new T.PerspectiveCamera(40, 1, 0.01, 1000), turn = new T.Group();
  scene.add(new T.HemisphereLight(0xffffff, 0x446677, 2.2), turn);
  const sun = new T.DirectionalLight(0xffffff, 2.4);
  sun.position.set(2, 3, 4);
  scene.add(sun);
  // jedes Modell auf dieselbe Groesse, Mitte in die Mitte
  const box = new T.Box3().setFromObject(g.scene), mid = box.getCenter(new T.Vector3()), size = box.getSize(new T.Vector3()).length() || 1;
  g.scene.position.sub(mid);
  const fit = new T.Group();
  fit.scale.setScalar(2 / size);
  fit.add(g.scene);
  turn.add(fit);
  const mix = g.animations.length ? new T.AnimationMixer(g.scene) : null;
  if (mix) mix.clipAction(g.animations[0]).play();
  let far = 3.2, tilt = 0.25, own = true, last = performance.now();
  const at = new Map();
  el.onpointerdown = (e) => { at.set(e.pointerId, [e.clientX, e.clientY]); el.setPointerCapture(e.pointerId); own = false; };
  el.onpointerup = el.onpointercancel = (e) => at.delete(e.pointerId);
  el.onpointermove = (e) => {
    const was = at.get(e.pointerId);
    if (!was) return;
    const gap = () => { const [a, b] = [...at.values()]; return Math.hypot(a[0] - b[0], a[1] - b[1]) || 1; };
    const before = at.size === 2 ? gap() : 0;
    at.set(e.pointerId, [e.clientX, e.clientY]);
    if (at.size === 2) far = Math.min(12, Math.max(0.6, far * before / gap()));
    else { turn.rotation.y += (e.clientX - was[0]) * 0.01; tilt = Math.min(1.5, Math.max(-1.5, tilt + (e.clientY - was[1]) * 0.01)); }
  };
  el.onwheel = (e) => { e.preventDefault(); far = Math.min(12, Math.max(0.6, far * (e.deltaY > 0 ? 1.1 : 0.9))); };
  (function draw(now) {
    if (!still()) { r.dispose(); r.forceContextLoss(); return; }
    requestAnimationFrame(draw);
    const w = el.clientWidth, h = el.clientHeight, s = Math.min(0.1, (now - last) / 1000 || 0);
    last = now;
    if (r.domElement.width !== Math.floor(w * r.getPixelRatio()) || r.domElement.height !== Math.floor(h * r.getPixelRatio())) { r.setSize(w, h); cam.aspect = w / h; cam.updateProjectionMatrix(); }
    if (own) turn.rotation.y += s * 0.5;
    mix?.update(s);
    cam.position.set(0, Math.sin(tilt) * far, Math.cos(tilt) * far);
    cam.lookAt(0, 0, 0);
    r.render(scene, cam);
  })(last);
}
