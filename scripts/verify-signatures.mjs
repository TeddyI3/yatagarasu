// Checks the update signatures (<file>.sig) of the given packages against the
// public key in src-tauri/tauri.conf.json, the one installed copies trust.
// Usage: node scripts/verify-signatures.mjs dist/<version>/*.AppImage ...
// Minisign format: prehashed Ed25519 (BLAKE2b-512) plus the global signature
// over the trusted comment, as the Tauri updater verifies them.
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";

const decode = (b64) => Buffer.from(b64.trim(), "base64").toString("utf8").split("\n");
const conf = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
const pub = Buffer.from(decode(conf.plugins.updater.pubkey)[1], "base64");
if (pub.length !== 42 || pub.subarray(0, 2).toString() !== "Ed") throw new Error("unexpected public key format");
const keyId = pub.subarray(2, 10);
const key = createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x: pub.subarray(10).toString("base64url") }, format: "jwk" });

let failed = false;
for (const file of process.argv.slice(2)) {
  try {
    const [, sigLine, trusted, globalLine] = decode(readFileSync(`${file}.sig`, "utf8"));
    const sig = Buffer.from(sigLine, "base64");
    const alg = sig.subarray(0, 2).toString();
    if (sig.length !== 74 || (alg !== "ED" && alg !== "Ed")) throw new Error("unexpected signature format");
    if (!sig.subarray(2, 10).equals(keyId)) throw new Error("signed with another key");
    const data = readFileSync(file);
    const signed = alg === "ED" ? createHash("blake2b512").update(data).digest() : data;
    if (!verify(null, signed, key, sig.subarray(10))) throw new Error("bad signature");
    const comment = trusted.replace(/^trusted comment: /, "");
    const global = Buffer.from(globalLine, "base64");
    if (!verify(null, Buffer.concat([sig.subarray(10), Buffer.from(comment)]), key, global)) throw new Error("bad trusted comment signature");
    console.log(`ok  ${file}`);
  } catch (e) {
    failed = true;
    console.error(`BAD ${file}: ${e.message}`);
  }
}
if (failed || process.argv.length < 3) process.exit(1);
