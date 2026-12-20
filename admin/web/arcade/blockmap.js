// The picture of a block for .litemap / .bitmap (2026-12-20, user "Ja, so bauen"), drawn the way the Bitmap standard
// and chikun.market draw it (checked square by square against chikun's litemap 2339615: 28 of 28 the same):
//   - every transaction of the block becomes a square, in block order (the coinbase first, on Litecoin the HogEx last);
//   - its side, in grid cells: max(1, ceil(log10(what it pays out, in the chain's smallest unit)) - 5);
//   - the grid is ceil(sqrt(sum of all square areas)) cells wide; the squares are packed as the Mondrian layout of
//     bitfeed (Mononaut, MIT) does it: each square takes the first free slot it fits in, rows from the top, slots
//     from the left; a new row when none fits;
//   - drawn on 576 x 576 pixels: cell = 576 / (larger side - 0.5), each square 2 * round(cell / 4) short on the right
//     and at the bottom (that is the gap), centred, on a transparent ground.
// The amounts come from the box (/api/ord/mapblock: chaind's getblock has none); everything else happens here.

const SIZE = 576;
/** Square colour per chain: Litecoin blue as on chikun.market, Bitcoin orange as on the Bitmap pictures */
export const COLOUR = { ltc: '#44579D', ltctest: '#44579D', btctest: '#F7931A' };

/** Side of a transaction's square in grid cells */
export function side(value) {
  if (!(value > 100000)) return 1;
  return Math.max(1, Math.ceil(Math.log10(value)) - 5);
}

// ------------------------------------------------------------------ Packing
// A row holds its free slots (square areas x, y, r) ordered by x, and a map x -> slot. The order of the steps below,
// changes of a row while it is being walked included, is the one of bitfeed's layout: the picture depends on it.

class Packer {
  constructor(width) {
    this.width = width;
    this.rows = [];
  }

  newRow() {
    const row = { y: this.rows.length, slots: [], at: new Map() };
    this.rows.push(row);
    return row;
  }

  addSlot(x, y, r) {
    if (r <= 0) return null;
    const row = this.rows[y];
    if (!row) return null;
    const there = row.at.get(x);
    if (there) {
      if (r > there.r) there.r = r;
      return there;
    }
    const slot = { x, y, r };
    const i = row.slots.findIndex((s) => s.x > x);
    if (i < 0) row.slots.push(slot); else row.slots.splice(i, 0, slot);
    row.at.set(x, slot);
    return slot;
  }

  dropSlot(slot) {
    const row = this.rows[slot.y];
    if (!row) return;
    row.at.delete(slot.x);
    row.slots.splice(row.slots.indexOf(slot), 1);
  }

  /** Puts a square of side n into `slot` and mends the free slots around it */
  fill(slot, n) {
    const left = slot.x, right = slot.x + n, top = slot.y + n;
    this.dropSlot(slot);
    // the rows the square covers
    for (let y = slot.y; y < top; y++) {
      const row = this.rows[y];
      if (!row) {
        this.newRow();
        if (left > 0) this.addSlot(0, y, left);
        if (right < this.width) this.addSlot(right, y, this.width - right);
        continue;
      }
      const hit = [];
      let over = 0;
      for (const s of row.slots) {
        if (!(s.x + s.r < left || s.x >= right)) {
          hit.push(s);
          over = Math.max(over, s.x + s.r - (slot.x + slot.r));
        }
      }
      if (right < this.width && !row.at.get(right)) this.addSlot(right, y, slot.r - n + over);
      for (const s of hit) {
        s.r = left - s.x;
        if (s.r <= 0) this.dropSlot(s);
      }
    }
    // the rows below it: slots that reach up into the square end under it, what is left beside them stays free
    for (let y = Math.max(0, slot.y - n); y < slot.y; y++) {
      const row = this.rows[y];
      if (!row) continue;
      for (let i = 0; i < row.slots.length; i++) {
        const s = row.slots[i];
        if (s.x < right && s.x + s.r > left && s.y + s.r >= slot.y) {
          const was = s.r;
          s.r = slot.y - s.y;
          if (s.r <= 0) this.dropSlot(s);
          let fx = s.x + s.r, fy = s.y, fw = was - s.r, fh = s.r;
          while (fw > 0 && fh > 0) {
            if (fw <= fh) { this.addSlot(fx, fy, fw); fy += fw; fh -= fw; } else { this.addSlot(fx, fy, fh); fx += fh; fw -= fh; }
          }
        }
      }
    }
    return { x: slot.x, y: slot.y, r: n };
  }

  place(n) {
    for (const row of this.rows) {
      for (const s of row.slots) if (s.r >= n) return this.fill(s, n);
    }
    const row = this.newRow();
    return this.fill(this.addSlot(0, row.y, this.width), n);
  }
}

/** The squares (x, y, r in grid cells) of a block whose transactions pay out `values` */
export function layout(values) {
  const sides = values.map((v) => side(Number(v)));
  const area = sides.reduce((a, s) => a + s * s, 0);
  const p = new Packer(Math.max(1, Math.ceil(Math.sqrt(area))));
  const squares = sides.map((n) => p.place(n));
  return squares.length ? squares : [{ x: 0, y: 0, r: 1 }];
}

/** Draws the block onto `canvas` (576 x 576; the page scales it with CSS) */
export function draw(canvas, values, colour) {
  const sq = layout(values);
  canvas.width = SIZE; canvas.height = SIZE;
  const g = canvas.getContext('2d');
  g.clearRect(0, 0, SIZE, SIZE);
  g.fillStyle = colour;
  const cw = Math.max(...sq.map((s) => s.x + s.r)), ch = Math.max(...sq.map((s) => s.y + s.r)), ext = Math.max(cw, ch);
  const cell = SIZE / (ext - 0.5), pad = Math.round(cell / 4);
  const ox = (SIZE - (cw * cell - 2 * pad)) / 2, oy = (SIZE - (ext * cell - 2 * pad)) / 2;
  for (const s of sq) {
    const x0 = Math.floor(ox + s.x * cell), y0 = Math.floor(oy + s.y * cell);
    const x1 = Math.min(SIZE, Math.ceil(ox + (s.x + s.r) * cell - 2 * pad)), y1 = Math.min(SIZE, Math.ceil(oy + (s.y + s.r) * cell - 2 * pad));
    if (x1 > x0 && y1 > y0) g.fillRect(Math.max(0, x0), Math.max(0, y0), x1 - Math.max(0, x0), y1 - Math.max(0, y0));
  }
  return sq.length;
}
