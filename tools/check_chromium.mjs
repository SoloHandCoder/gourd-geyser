// Connects to `cargo run --example echo` the way a Bedrock client does, with the WebRTC of Chromium. It is the same library
// (libwebrtc) that Mojang describes for the game. Usage: npm i playwright; node tools/check_chromium.mjs 192.168.0.5:25722
// The address must not be 127.0.0.1: browsers don't look for connections there. A name instead of an address works, too.
import { chromium } from "playwright";
import { generateKeyPairSync, sign } from "node:crypto";

const server = process.argv[2] ?? "127.0.0.1:25722";
const { publicKey, privateKey } = generateKeyPairSync("ec", { namedCurve: "P-384" });
const url = (v) => Buffer.from(typeof v === "string" ? v : JSON.stringify(v)).toString("base64url");
const jws = (header, content) => {
  const text = `${url(header)}.${url(content)}`;
  return `${text}.${sign("sha384", text, { key: privateKey, dsaEncoding: "ieee-p1363" }).toString("base64url")}`;
};
const withIdentity = (sdp) => {
  const lines = [...sdp.matchAll(/^a=fingerprint:(\S+) (\S+)/gm)].map(([, algorithm, digest]) => ({ algorithm, digest }));
  const cpk = publicKey.export({ type: "spki", format: "der" }).toString("base64");
  const token = jws({ alg: "ES384" }, { cpk, xname: "Chromium", exp: Date.now() / 1000 + 60 });
  const [head, , signature] = jws({ alg: "ES384" }, { fingerprint: lines }).split(".");
  const assertion = JSON.stringify({ token, fingerprints: `${head}..${signature}` });
  const line = `a=identity:${Buffer.from(JSON.stringify({ idp: { domain: "x", protocol: "default" }, assertion })).toString("base64")}\r\n`;
  return sdp.replace("m=", line + "m=");
};

// the game doesn't hide its addresses behind made-up names, as browsers do
const browser = await chromium.launch({ args: ["--disable-features=WebRtcHideLocalIpsWithMdns"] });
const page = await browser.newPage();
page.on("console", (m) => console.log("page:", m.text()));
const offer = await page.evaluate(async () => {
  window.pc = new RTCPeerConnection({ bundlePolicy: "max-bundle" });
  window.reliable = pc.createDataChannel("ReliableDataChannel");
  window.unreliable = pc.createDataChannel("UnreliableDataChannel", { ordered: false, maxRetransmits: 0 });
  pc.oniceconnectionstatechange = () => console.log("ICE", pc.iceConnectionState);
  pc.onconnectionstatechange = () => console.log("connection", pc.connectionState);
  await pc.setLocalDescription(await pc.createOffer());
  await new Promise((r) => setTimeout(r, 500)); // for its own addresses, which the server doesn't need
  return pc.localDescription.sdp;
});
const response = await fetch(`http://${server}/v1/join/99`, { method: "POST", body: withIdentity(offer), headers: { "Content-Type": "application/sdp" } });
const answer = await response.text();
if (!response.ok) throw new Error(`${response.status} ${answer}`);
console.log(answer.split("\r\n").filter((l) => l.includes("candidate")).join("\n"));
const result = await page.evaluate(async (sdp) => {
  const opened = Promise.all([reliable, unreliable].map((c) => new Promise((r) => (c.onopen = r))));
  await pc.setRemoteDescription({ type: "answer", sdp });
  const late = new Promise((_, no) => setTimeout(() => no(new Error("no connection after 15 seconds")), 15000));
  await Promise.race([opened, late]);
  reliable.binaryType = unreliable.binaryType = "arraybuffer";
  const next = (c) => new Promise((r) => (c.onmessage = (m) => r(new Uint8Array(m.data))));
  for (const c of [reliable, unreliable]) {
    const back = next(reliable); // the server always answers on this one
    c.send(new Uint8Array([0, 1, 2, 3]));
    if ((await back).join() !== "0,1,2,3") throw new Error("something else came back");
  }
  const start = performance.now();
  let bytes = 0;
  const all = new Promise((r) => (reliable.onmessage = (m) => (bytes += m.data.byteLength) >= 200 * 10000 && r()));
  for (let i = 0; i < 200; i++) {
    const m = new Uint8Array(10000).fill(i);
    m[0] = 0;
    reliable.send(m);
  }
  await all;
  return `works; 2 MB both ways in ${Math.round(performance.now() - start)} ms`;
}, answer.replace(/a=identity.*\r\n/, ""));
console.log(result);
await browser.close();
