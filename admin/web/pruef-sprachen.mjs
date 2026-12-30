// Prueft die Sprachen der Admin-Seite: jeder Satz aus app.js und index.html hat alle vier Uebersetzungen, keine ist
// uebrig, Werte ({0}) und HTML-Teile stimmen ueberein, die Saetze der Box stehen wirklich so in ihrem Programm.
import { readFileSync, readdirSync } from 'node:fs';
import { TEXTS, BOX } from './static/sprachen.js';
const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8');
const app = read('./static/app.js'), html = read('./static/index.html');
const bad = [];
const used = new Set([...html.matchAll(/data-t="([^"]+)"/g)].map((m) => m[1]));
for (const m of app.matchAll(/\bT\('((?:[^'\\]|\\.)*)'/g)) used.add(m[1].replace(/\\n/g, '\n').replace(/\\'/g, "'"));
for (const k of used) if (!TEXTS[k]) bad.push(`fehlt: ${k}`);
for (const k of Object.keys(TEXTS)) if (!used.has(k)) bad.push(`unbenutzt: ${k}`);
const parts = (s) => [...s.matchAll(/\{\d\}|<[^>]+>|&\w+;|\n/g)].map((m) => m[0]).filter((x) => x !== '&amp;').sort().join('|');
for (const [k, row] of Object.entries(TEXTS)) {
  if (row.length !== 4 || row.some((x) => !x)) bad.push(`nicht vollstaendig: ${k}`);
  row.forEach((x, i) => { if (parts(x) !== parts(k)) bad.push(`Werte oder HTML anders (${i}): ${k}`); if (/ & |"/.test(x.replace(/<[^>]+>/g, ''))) bad.push(`Zeichen, das im HTML stoert (${i}): ${k}`); });
}
const rust = readdirSync(new URL('../src/', import.meta.url)).filter((f) => f.endsWith('.rs')).map((f) => read(`../src/${f}`)).join('\n').replace(/\\"/g, '"').replace(/\\\n\s*/g, '') + read('./static/crypto.js');
const plain = (s) => s.replace(/\{[\w.:]*\}/g, '{}');
const source = plain(rust);
for (const [from, ...row] of BOX) {
  if (row.length !== 5 || row.some((x) => !x || parts(x) !== parts(from))) bad.push(`Box-Satz: ${from}`);
  if (!source.includes(plain(from))) bad.push(`sagt die Box nicht: ${from}`);
}
// deutsche Reste: Texte ausserhalb von T( ... )
const rest = app.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|\s)\/\/.*$/gm, '').replace(/\bT\('(?:[^'\\]|\\.)*'/g, 'T(');
for (const m of rest.matchAll(/[>'`"][^<>'`"$]*(?:[äöüß„]|\b(?:nicht|und|der|die|das|ist|von|bis|seit|wird|Block|Knoten)\b)[^<>'`"$]*/g)) bad.push(`deutsch geblieben: ${m[0].trim()}`);
console.log(bad.length ? bad.join('\n') : `ok: ${used.size} Saetze, ${BOX.length} Saetze der Box`);
process.exit(bad.length ? 1 : 0);
