// Assemble un .ico (entrées PNG) à partir de fichiers « NxN.png ».
import { readFileSync, writeFileSync } from "node:fs";
const [out, ...files] = process.argv.slice(2);
const imgs = files.map((f) => ({ size: Number(/(\d+)x\d+\.png$/.exec(f)[1]), data: readFileSync(f) }));
const head = Buffer.alloc(6 + 16 * imgs.length);
head.writeUInt16LE(0, 0); head.writeUInt16LE(1, 2); head.writeUInt16LE(imgs.length, 4);
let offset = head.length;
imgs.forEach((im, k) => {
  const e = 6 + 16 * k;
  head.writeUInt8(im.size >= 256 ? 0 : im.size, e); head.writeUInt8(im.size >= 256 ? 0 : im.size, e + 1);
  head.writeUInt16LE(1, e + 4); head.writeUInt16LE(32, e + 6);
  head.writeUInt32LE(im.data.length, e + 8); head.writeUInt32LE(offset, e + 12);
  offset += im.data.length;
});
writeFileSync(out, Buffer.concat([head, ...imgs.map((i) => i.data)]));
console.log(`${out} : ${imgs.map((i) => i.size).join(", ")} px, ${offset} octets`);
