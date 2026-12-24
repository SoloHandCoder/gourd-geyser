"""Reads NBT, the format of Minecraft's data. Numbers become (type, value) so that they can be compared and written again."""
import gzip, struct


class Reader:
    def __init__(self, data, network=False):
        self.b, self.i, self.net, self.order = data, 0, network, "<" if network else ">"

    def number(self, f):
        f = self.order + f
        v = struct.unpack_from(f, self.b, self.i)[0]
        self.i += struct.calcsize(f)
        return v

    def varint(self):
        v = shift = 0
        while True:
            c = self.b[self.i]
            self.i += 1
            v |= (c & 127) << shift
            shift += 7
            if c < 128:
                return v

    def zigzag(self):
        v = self.varint()
        return (v >> 1) ^ -(v & 1)

    def int(self):
        return self.zigzag() if self.net else self.number("i")

    def text(self):
        n = self.varint() if self.net else self.number("H")
        self.i += n
        return self.b[self.i - n : self.i].decode("utf8", "replace")

    def value(self, t):
        if t in (1, 2, 5, 6):
            return t, self.number("bh--fd"[t - 1])
        if t == 3:
            return t, self.int()
        if t == 4:
            return t, self.zigzag() if self.net else self.number("q")
        if t == 7:
            n = self.int()
            self.i += n
            return t, self.b[self.i - n : self.i]
        if t == 8:
            return self.text()
        if t == 9:
            kind, n = self.number("b"), self.int()
            return [self.value(kind) for _ in range(n)]
        if t == 10:
            d = {}
            while kind := self.number("b"):
                name = self.text()
                d[name] = self.value(kind)
            return d
        if t in (11, 12):
            return t, [self.value(t - 8)[1] for _ in range(self.int())]
        raise ValueError(f"NBT type {t}")


def load(path, network=False):
    data = open(path, "rb").read()
    r = Reader(gzip.decompress(data) if data[:2] == b"\x1f\x8b" else data, network)
    kind = r.number("b")
    r.text()
    return r.value(kind)


def varint(n):
    out = b""
    while n > 127:
        out += bytes([n & 127 | 128])
        n >>= 7
    return out + bytes([n])


def zigzag(n):
    return varint(n * 2 if n >= 0 else -n * 2 - 1)


def text(s):
    s = s.encode()
    return varint(len(s)) + s


def kind(v):
    return 10 if isinstance(v, dict) else 9 if isinstance(v, list) else 8 if isinstance(v, str) else v[0]


def content(v):
    """The value as Bedrock's network form: little endian and varints."""
    t = kind(v)
    if t == 10:
        return b"".join(bytes([kind(x)]) + text(k) + content(x) for k, x in v.items()) + b"\0"
    if t == 9:
        return bytes([kind(v[0]) if v else 0]) + zigzag(len(v)) + b"".join(map(content, v))
    if t == 8:
        return text(v)
    v = v[1]
    if t in (3, 4):
        return zigzag(v)
    if t == 7:
        return zigzag(len(v)) + v
    if t in (11, 12):
        return zigzag(len(v)) + b"".join(map(zigzag, v))
    return struct.pack("<" + "bh--fd"[t - 1], v)


def network(v):
    return b"\x0a\0" + content(v)
