import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const SIZE = 512;
const raw = Buffer.alloc((SIZE * 4 + 1) * SIZE);

function setPixel(x, y, r, g, b, a) {
  if (x < 0 || x >= SIZE || y < 0 || y >= SIZE) return;
  const idx = y * (SIZE * 4 + 1) + 1 + x * 4;
  raw[idx] = r;
  raw[idx + 1] = g;
  raw[idx + 2] = b;
  raw[idx + 3] = a;
}

function insideRoundedRect(x, y, left, top, right, bottom, radius) {
  const cx = Math.max(left + radius, Math.min(x, right - radius));
  const cy = Math.max(top + radius, Math.min(y, bottom - radius));
  const dx = x - cx;
  const dy = y - cy;
  return dx * dx + dy * dy <= radius * radius;
}

// Bars for a minimalist 5-bar voice waveform centered in the icon
const bars = [
  { cx: 146, halfW: 20, halfH: 52 },
  { cx: 201, halfW: 20, halfH: 102 },
  { cx: 256, halfW: 22, halfH: 148 },
  { cx: 311, halfW: 20, halfH: 102 },
  { cx: 366, halfW: 20, halfH: 52 },
];

for (let y = 0; y < SIZE; y += 1) {
  raw[y * (SIZE * 4 + 1)] = 0; // filter type None
  for (let x = 0; x < SIZE; x += 1) {
    if (!insideRoundedRect(x, y, 16, 16, SIZE - 16, SIZE - 16, 108)) {
      setPixel(x, y, 0, 0, 0, 0);
      continue;
    }

    const t = (x + y) / (2 * SIZE);
    let r = Math.round(79 + (139 - 79) * t);   // #4f46e5 -> #8b5cf6
    let g = Math.round(70 + (92 - 70) * t);
    let b = Math.round(229 + (246 - 229) * t);
    let a = 255;

    for (const bar of bars) {
      if (
        insideRoundedRect(
          x,
          y,
          bar.cx - bar.halfW,
          256 - bar.halfH,
          bar.cx + bar.halfW,
          256 + bar.halfH,
          bar.halfW,
        )
      ) {
        r = 250;
        g = 250;
        b = 255;
        break;
      }
    }
    setPixel(x, y, r, g, b, a);
  }
}

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c ^= buf[i];
    for (let k = 0; k < 8; k += 1) {
      c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(SIZE, 0);
ihdr.writeUInt32BE(SIZE, 4);
ihdr[8] = 8; // bit depth
ihdr[9] = 6; // RGBA
ihdr[10] = 0;
ihdr[11] = 0;
ihdr[12] = 0;

const png = Buffer.concat([
  Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
  chunk("IHDR", ihdr),
  chunk("IDAT", zlib.deflateSync(raw)),
  chunk("IEND", Buffer.alloc(0)),
]);

const outPath = path.resolve("src-tauri/app-icon.png");
fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(outPath, png);
console.log(`Generated ${outPath} (${png.length} bytes)`);
