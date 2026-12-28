import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

// Generates Kotha v0.3.x Editorial Liquid-Metal Voice Orb app icon (512x512 RGBA PNG).
const SIZE = 512;
const raw = Buffer.alloc((SIZE * 4 + 1) * SIZE);

function clampByte(v) {
  return Math.max(0, Math.min(255, Math.round(v)));
}

function setPixel(x, y, r, g, b, a) {
  if (x < 0 || x >= SIZE || y < 0 || y >= SIZE) return;
  const idx = y * (SIZE * 4 + 1) + 1 + x * 4;
  raw[idx] = clampByte(r);
  raw[idx + 1] = clampByte(g);
  raw[idx + 2] = clampByte(b);
  raw[idx + 3] = clampByte(a);
}

// Signed distance to a rounded rectangle (negative inside)
function sdRoundedRect(x, y, left, top, right, bottom, radius) {
  const cx = (left + right) * 0.5;
  const cy = (top + bottom) * 0.5;
  const hx = (right - left) * 0.5 - radius;
  const hy = (bottom - top) * 0.5 - radius;
  const qx = Math.abs(x - cx) - hx;
  const qy = Math.abs(y - cy) - hy;
  const out = Math.hypot(Math.max(qx, 0), Math.max(qy, 0));
  const inn = Math.min(Math.max(qx, qy), 0);
  return out + inn - radius;
}

const CX = SIZE * 0.5;
const CY = SIZE * 0.5;
const ORB_R = 148;

for (let y = 0; y < SIZE; y += 1) {
  raw[y * (SIZE * 4 + 1)] = 0; // filter type None
  for (let x = 0; x < SIZE; x += 1) {
    const dBox = sdRoundedRect(x, y, 20, 20, SIZE - 20, SIZE - 20, 114);
    if (dBox > 1.0) {
      setPixel(x, y, 0, 0, 0, 0);
      continue;
    }

    const boxAlpha = dBox <= 0 ? 1.0 : Math.max(0, 1.0 - dBox);

    // Warm obsidian base (#161615 -> #1e1e1c subtle top-left studio lighting)
    const diag = (x + y) / (2 * SIZE);
    let r = 30 - diag * 10;
    let g = 30 - diag * 10;
    let b = 29 - diag * 10;

    // Subtle 1.5px warm ivory inner rim on the squircle
    if (dBox > -3.0 && dBox <= 0.0) {
      const rim = 1.0 - Math.abs(dBox + 1.5) / 1.5;
      r += rim * 28;
      g += rim * 28;
      b += rim * 26;
    }

    // Distance from center for the iridescent liquid-metal Voice Orb
    const dx = x - CX;
    const dy = y - CY;
    const dist = Math.hypot(dx, dy);
    const angle = Math.atan2(dy, dx);

    // Soft chromatic ambient halo behind the orb (cyan + lilac + warm sun)
    if (dist < ORB_R + 72) {
      const haloFalloff = Math.max(0, 1.0 - Math.max(0, dist - ORB_R * 0.85) / 96);
      const haloStrength = haloFalloff * haloFalloff * 0.42;
      const cCyan = Math.max(0, Math.cos(angle - 0.5));
      const cLilac = Math.max(0, Math.cos(angle - 2.6));
      const cSun = Math.max(0, Math.cos(angle + 1.6));
      r += haloStrength * (cCyan * 0 + cLilac * 186 + cSun * 242);
      g += haloStrength * (cCyan * 157 + cLilac * 128 + cSun * 233);
      b += haloStrength * (cCyan * 255 + cLilac * 255 + cSun * 124);
    }

    // Liquid-metal chrome sphere
    if (dist <= ORB_R + 1.2) {
      const edgeAlpha = dist <= ORB_R ? 1.0 : Math.max(0, 1.0 - (dist - ORB_R) / 1.2);
      const nx = dx / ORB_R;
      const ny = dy / ORB_R;
      const nz = Math.sqrt(Math.max(0, 1.0 - Math.min(1, nx * nx + ny * ny)));

      // Studio light direction (top-left front)
      const lx = -0.45;
      const ly = -0.52;
      const lz = 0.72;
      const ndotl = Math.max(0, nx * lx + ny * ly + nz * lz);

      // Liquid chrome reflection band
      const band = Math.sin((nx * 2.4 + ny * 1.8) * Math.PI) * 0.5 + 0.5;
      let sr = 128 + ndotl * 112 + band * 26;
      let sg = 130 + ndotl * 112 + band * 26;
      let sb = 136 + ndotl * 110 + band * 28;

      // Specular pearl highlight (top-left)
      const hx = nx + 0.34;
      const hy = ny + 0.38;
      const spec = Math.exp(-(hx * hx * 6.5 + hy * hy * 9.5));
      sr += spec * 115;
      sg += spec * 115;
      sb += spec * 115;

      // Subtle chromatic Fresnel rim dispersion around the sphere edge
      const fresnel = Math.pow(1.0 - nz, 2.4);
      const leftTint = Math.max(0, -nx);
      const rightTint = Math.max(0, nx);
      const bottomTint = Math.max(0, ny);
      sr += fresnel * (rightTint * 120 + bottomTint * 95);
      sg += fresnel * (leftTint * 115 + bottomTint * 85);
      sb += fresnel * (leftTint * 165 + rightTint * 150);

      // Subtle dark grounding shadow at bottom-right of sphere
      const shade = Math.max(0, nx * 0.5 + ny * 0.65);
      sr *= 1.0 - shade * 0.28;
      sg *= 1.0 - shade * 0.28;
      sb *= 1.0 - shade * 0.25;

      r = r * (1 - edgeAlpha) + sr * edgeAlpha;
      g = g * (1 - edgeAlpha) + sg * edgeAlpha;
      b = b * (1 - edgeAlpha) + sb * edgeAlpha;
    }

    setPixel(x, y, r, g, b, boxAlpha * 255);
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
