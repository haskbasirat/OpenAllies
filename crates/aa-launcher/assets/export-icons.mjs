// Regenerate with Node and ImageMagick 7 (RSVG): node export-icons.mjs
// No image tooling is required to build either executable.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";

const asset = name => new URL(name, import.meta.url);
const mark = readFileSync(asset("insignia.svg"), "utf8");
function render(size, touch = false) {
    const tile = touch ? 1200 : 1170;
    const radius = touch ? 0 : 485;
    const svg = mark.replace(/viewBox="[^"]+" width="\d+" height="\d+"/,
        'viewBox="-1200 -1200 2400 2400" width="2048" height="2048"')
        .replace("</title>", `</title><rect x="-${tile}" y="-${tile}" width="${tile * 2}" height="${tile * 2}" rx="${radius}" fill="#11151c"/>`);
    return execFileSync("magick", ["-background", "none", "rsvg:-", "-resize", `${size}x${size}`,
        "-strip", touch ? "PNG24:-" : "PNG32:-"], { input: svg });
}

writeFileSync(asset("launcher.png"), render(512));
writeFileSync(asset("apple-touch-icon.png"), render(180, true));

// One PNG frame per size. The ICO directory encodes a 256px side as zero.
const sizes = [256, 128, 96, 64, 48, 40, 32, 24, 20, 16];
const directory = Buffer.alloc(6 + sizes.length * 16);
directory.writeUInt16LE(1, 2);
directory.writeUInt16LE(sizes.length, 4);
let offset = directory.length;
const frames = sizes.map((size, index) => {
    const png = render(size);
    const entry = 6 + index * 16;
    directory[entry] = directory[entry + 1] = size % 256;
    directory.writeUInt16LE(1, entry + 4);
    directory.writeUInt16LE(32, entry + 6);
    directory.writeUInt32LE(png.length, entry + 8);
    directory.writeUInt32LE(offset, entry + 12);
    offset += png.length;
    return png;
});
writeFileSync(asset("launcher.ico"), Buffer.concat([directory, ...frames]));
