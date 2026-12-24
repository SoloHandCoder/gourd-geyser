"""Connects to `cargo run --example echo` the way a Bedrock client does, with aiortc, a WebRTC library this plugin shares no
code with. Usage: pip install aiortc; python tools/check_aiortc.py 127.0.0.1:25722"""
import asyncio, base64, hashlib, json, os, sys, time, urllib.error, urllib.request
from aiortc import RTCConfiguration, RTCPeerConnection, RTCSessionDescription
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

b64 = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=").decode()
unb64 = lambda s: base64.urlsafe_b64decode(s + "=" * (-len(s) % 4))
KEY = ec.generate_private_key(ec.SECP384R1())


def jws(header, content):
    text = f"{b64(json.dumps(header).encode())}.{b64(content)}"
    r, s = decode_dss_signature(KEY.sign(text.encode(), ec.ECDSA(hashes.SHA384())))
    return f"{text}.{b64(r.to_bytes(48, 'big') + s.to_bytes(48, 'big'))}"


def prints(sdp):
    lines = [l[14:].strip().split(" ") for l in sdp.splitlines() if l.startswith("a=fingerprint:")]
    return json.dumps({"fingerprint": [{"algorithm": a, "digest": d} for a, d in lines]}, separators=(",", ":")).encode()


def sign(sdp):
    der = KEY.public_key().public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)
    token = jws({"alg": "ES384"}, json.dumps({"cpk": base64.b64encode(der).decode(), "xname": "Probe", "exp": time.time() + 60}).encode())
    head, _, signature = jws({"alg": "ES384"}, prints(sdp)).split(".")
    assertion = json.dumps({"token": token, "fingerprints": f"{head}..{signature}"})
    envelope = base64.b64encode(json.dumps({"idp": {"domain": "x", "protocol": "default"}, "assertion": assertion}).encode()).decode()
    at = sdp.index("m=")
    return sdp[:at] + f"a=identity:{envelope}\r\n" + sdp[at:]


def check_answer(sdp):
    """The steps a client does with the identity of a server, from section 5.2 of Mojang's guide."""
    assert sdp.index("a=fingerprint") < sdp.index("a=identity") < sdp.index("m=")
    line = next(l for l in sdp.splitlines() if l.startswith("a=identity:"))
    a = json.loads(json.loads(base64.b64decode(line[11:]))["assertion"])
    head, content, signature = a["token"].split(".")
    cpk = json.loads(unb64(content))["cpk"]
    assert (cpk["kty"], cpk["crv"]) == ("EC", "P-384")
    number = lambda n: int.from_bytes(unb64(cpk[n]), "big")
    key = ec.EllipticCurvePublicNumbers(number("x"), number("y"), ec.SECP384R1()).public_key()
    from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature
    der = lambda s: encode_dss_signature(int.from_bytes(unb64(s)[:48], "big"), int.from_bytes(unb64(s)[48:], "big"))
    key.verify(der(signature), f"{head}.{content}".encode(), ec.ECDSA(hashes.SHA384()))
    head, signature = a["fingerprints"].split("..")
    key.verify(der(signature), f"{head}.{b64(prints(sdp))}".encode(), ec.ECDSA(hashes.SHA384()))


async def main(server):
    pc = RTCPeerConnection(RTCConfiguration(iceServers=[]))
    reliable = pc.createDataChannel("ReliableDataChannel")
    unreliable = pc.createDataChannel("UnreliableDataChannel", ordered=False, maxRetransmits=0)
    ready, got = [asyncio.Event(), asyncio.Event()], asyncio.Queue()
    for c, r in zip((reliable, unreliable), ready):
        c.on("open", r.set)
        c.on("message", got.put_nowait)
    await pc.setLocalDescription(await pc.createOffer())

    def post(text):
        q = urllib.request.Request(f"http://{server}/v1/join/12345", text.encode(), {"Content-Type": "application/sdp"})
        return urllib.request.build_opener(urllib.request.ProxyHandler({})).open(q).read().decode()

    signed = sign(pc.localDescription.sdp)
    wrong = signed.replace("a=fingerprint:sha-256 " + signed.split("a=fingerprint:sha-256 ")[1][:2], "a=fingerprint:sha-256 " + ("00" if "sha-256 00" not in signed else "11"))
    for bad in (pc.localDescription.sdp, wrong):
        try:
            await asyncio.to_thread(post, bad)
            raise SystemExit("a bad offer was accepted")
        except urllib.error.HTTPError as e:
            assert e.code == 401, e
    answer = await asyncio.to_thread(post, signed)
    check_answer(answer)
    answer = "".join(l + "\r\n" for l in answer.splitlines() if not l.startswith("a=identity"))
    await pc.setRemoteDescription(RTCSessionDescription(answer, "answer"))
    await asyncio.wait_for(asyncio.gather(*(r.wait() for r in ready)), 15)
    # small, on both channels
    reliable.send(b"\0hello")
    assert await asyncio.wait_for(got.get(), 5) == b"\0hello"
    unreliable.send(b"\0fast")
    assert await asyncio.wait_for(got.get(), 5) == b"\0fast"
    # big, in pieces: 30 times 300,000 bytes
    text, start = os.urandom(300_000), time.time()
    for _ in range(30):
        parts = [text[i : i + 9999] for i in range(0, len(text), 9999)]
        for i, p in enumerate(parts):
            reliable.send(bytes([len(parts) - 1 - i]) + p)
        back = b""
        while True:
            m = await asyncio.wait_for(got.get(), 20)
            back += m[1:]
            if m[0] == 0:
                break
        assert hashlib.sha256(back).digest() == hashlib.sha256(text).digest()
    print(f"works; 9 MB both ways in {time.time() - start:.1f} s")
    await pc.close()


asyncio.run(main(sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:25722"))
