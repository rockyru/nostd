import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const SIZE = 1024;
const CORNER_R = 220;
const SYMBOL_SIZE = 640;
const SYMBOL_OFFSET = (SIZE - SYMBOL_SIZE) / 2;
const UNIT_PX = SYMBOL_SIZE / 64;
const SUB = 4;

const BG = [0x0a, 0x0a, 0x0a];
const PAPER = [0xfa, 0xfa, 0xfa];
const PHOSPHOR = [0xb7, 0xf3, 0x4d];

function inRoundedRect(x, y, size, radius) {
  if (x < 0 || y < 0 || x > size || y > size) return false;
  if (x < radius && y < radius) {
    return Math.hypot(radius - x, radius - y) <= radius;
  }
  if (x > size - radius && y < radius) {
    return Math.hypot(x - (size - radius), radius - y) <= radius;
  }
  if (x < radius && y > size - radius) {
    return Math.hypot(radius - x, y - (size - radius)) <= radius;
  }
  if (x > size - radius && y > size - radius) {
    return Math.hypot(x - (size - radius), y - (size - radius)) <= radius;
  }
  return true;
}

function inUnitA(ux, uy) {
  const inStem = ux >= 8 && ux <= 18 && uy >= 8 && uy <= 56;
  const inWing = uy >= 8 && uy <= 24 && ux >= 18 && ux <= 22 + 0.5 * (uy - 8);
  if (!inStem && !inWing) return false;
  if (ux < 10 && uy < 10) return Math.hypot(10 - ux, 10 - uy) <= 2;
  if (ux < 10 && uy > 54) return Math.hypot(10 - ux, uy - 54) <= 2;
  return true;
}

function inUnitB(ux, uy) {
  if (uy < 28 || uy > 44) return false;
  const shift = 0.5 * (uy - 28);
  return ux >= 22 + shift && ux <= 34 + shift;
}

function inUnitC(ux, uy) {
  const inStem = ux >= 46 && ux <= 56 && uy >= 8 && uy <= 56;
  const inWing = uy >= 40 && uy <= 56 && ux <= 46 && ux >= 34 + 0.5 * (uy - 40);
  if (!inStem && !inWing) return false;
  if (ux > 54 && uy < 10) return Math.hypot(ux - 54, 10 - uy) <= 2;
  if (ux > 54 && uy > 54) return Math.hypot(ux - 54, uy - 54) <= 2;
  return true;
}

function makeCrcTable() {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
}

const CRC_TABLE = makeCrcTable();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const typeBuf = Buffer.from(type, 'ascii');
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcPayload = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcPayload), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function renderIcon() {
  const stride = 1 + SIZE * 4;
  const raw = Buffer.alloc(stride * SIZE);
  const sampleCount = SUB * SUB;

  for (let y = 0; y < SIZE; y += 1) {
    const rowStart = y * stride;
    raw[rowStart] = 0; // PNG filter type 0 (None)

    for (let x = 0; x < SIZE; x += 1) {
      let rSum = 0;
      let gSum = 0;
      let bSum = 0;
      let aSum = 0;

      for (let sy = 0; sy < SUB; sy += 1) {
        const py = y + (sy + 0.5) / SUB;
        const uy = (py - SYMBOL_OFFSET) / UNIT_PX;
        for (let sx = 0; sx < SUB; sx += 1) {
          const px = x + (sx + 0.5) / SUB;
          if (!inRoundedRect(px, py, SIZE, CORNER_R)) {
            continue;
          }
          const ux = (px - SYMBOL_OFFSET) / UNIT_PX;
          let color = BG;
          if (inUnitB(ux, uy)) {
            color = PHOSPHOR;
          } else if (inUnitA(ux, uy) || inUnitC(ux, uy)) {
            color = PAPER;
          }
          rSum += color[0];
          gSum += color[1];
          bSum += color[2];
          aSum += 255;
        }
      }

      const idx = rowStart + 1 + x * 4;
      if (aSum === 0) {
        raw[idx] = 0;
        raw[idx + 1] = 0;
        raw[idx + 2] = 0;
        raw[idx + 3] = 0;
      } else {
        // Straight alpha average across covered samples
        const covered = aSum / 255;
        raw[idx] = Math.round(rSum / covered);
        raw[idx + 1] = Math.round(gSum / covered);
        raw[idx + 2] = Math.round(bSum / covered);
        raw[idx + 3] = Math.round(aSum / sampleCount);
      }
    }
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(SIZE, 0);
  ihdr.writeUInt32BE(SIZE, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const idat = zlib.deflateSync(raw, { level: 9 });
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

  return Buffer.concat([
    signature,
    chunk('IHDR', ihdr),
    chunk('IDAT', idat),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

const outPath = path.resolve(process.cwd(), 'docs/design/app-icon-1024.png');
fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(outPath, renderIcon());
console.log(`Generated ${outPath}`);
