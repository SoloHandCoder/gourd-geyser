#!/usr/bin/env python3
"""Reads packets with Mojang's own description of them, to find mistakes that the plugin and its test client share.

    check_packets.py FOLDER < packets.txt

FOLDER is `json` of https://github.com/Mojang/bedrock-protocol-docs (not part of this repository, its licence doesn't allow
that). Each line on stdin is `PROTOCOL ID HEX`, as the tests in `server-tests` write them into the folder of the environment
variable DUMP. Only packets of the version that the folder describes can be checked; others are skipped.
"""
import collections, json, os, struct, sys

NUMBERS = {"uint8": "B", "int8": "b", "uint16": "H", "int16": "h", "uint32": "I", "int32": "i", "uint64": "Q", "int64": "q", "float": "f", "double": "d", "boolean": "?"}


# Places where the documentation is wrong: CloudburstMC's library and gophertunnel, which work with real clients, agree with each
# other and not with it.
LISTS = {"Camera Presets"}  # described as one preset
OTHER_INGREDIENTS = {"CraftingDataPacket.json"}  # ingredients are written in another way than in the requests of clients


class Wrong(Exception):
    pass


class In:
    def __init__(self, b):
        self.b, self.at = b, 0

    def take(self, n):
        if n < 0 or self.at + n > len(self.b):
            raise Wrong(f"needs {n} bytes, but {len(self.b) - self.at} are left")
        self.at += n
        return self.b[self.at - n:self.at]

    def fixed(self, f, big=False):
        n = struct.unpack((">" if big else "<") + f, self.take(struct.calcsize(f)))[0]
        if f == "f" and n != n:
            raise Wrong("not a number")
        return n

    def small(self, signed, bits):
        n = 0
        for shift in range(0, 70, 7):
            c = self.take(1)[0]
            n |= (c & 127) << shift
            if c < 128:
                break
        if n >> bits:
            raise Wrong("a number that is too big")
        return n >> 1 ^ -(n & 1) if signed else n

    def text(self):
        return self.take(self.small(False, 32)).decode()


def nbt(r):
    def value(kind):
        if kind == 10:
            while k := r.take(1)[0]:
                r.text()
                value(k)
        elif kind == 9:
            k = r.take(1)[0]
            for _ in range(r.small(True, 32)):
                value(k)
        elif kind in (7, 11, 12):
            for _ in range(r.small(True, 32)):
                r.take(1) if kind == 7 else r.small(True, 32 if kind == 11 else 64)
        else:
            {1: lambda: r.take(1), 2: lambda: r.take(2), 3: lambda: r.small(True, 32), 4: lambda: r.small(True, 64), 5: lambda: r.take(4), 6: lambda: r.take(8), 8: r.text}[kind]()

    kind = r.take(1)[0]
    if kind:
        r.text()
        value(kind)


def ingredient(r):
    if r.small(False, 32):
        if (kind := r.text()) not in ("name", "item_tag"):
            raise Wrong(f"an ingredient of kind {kind}")
        r.text()
    r.small(True, 32)
    r.small(True, 32)


class Docs:
    crafting = False

    def __init__(self, folder):
        self.folder, self.files, self.packets = folder, {}, {}
        for f in os.listdir(folder):
            d = self.load(f)
            if (n := d.get("$metaProperties", {}).get("[cereal:packet]")) is not None:
                self.packets[n] = f
            self.version = d["x-protocol-version"]

    def load(self, name):
        name = name.removeprefix("./")
        if name not in self.files:
            with open(os.path.join(self.folder, name)) as f:
                self.files[name] = json.load(f)
        return self.files[name]

    def number(self, o, r):
        kind = o.get("x-underlying-type")
        options = o.get("x-serialization-options", [])
        if kind not in NUMBERS:
            raise Wrong(f"the documentation has the unknown kind {kind}")
        if "Compression" in options and kind[-2:] in ("32", "64"):
            return r.small(kind[0] == "i", int(kind[-2:]))
        if kind == "boolean":
            n = r.take(1)[0]
            if n > 1:
                raise Wrong(f"{n} is not a boolean")
            return n
        return r.fixed(NUMBERS[kind], "Big Endian" in options)

    @staticmethod
    def count(o, r):
        return r.fixed("I") if "No size compression" in o.get("x-serialization-options", []) else r.small(False, 32)

    def read(self, o, r, path):
        name = ""
        if o.get("$ref", "").endswith("ItemStackNetIdVariant.json"):
            # a plain "integer" there; both libraries read it like this
            return r.small(True, 32) if "Compression" in o.get("x-serialization-options", []) else r.fixed("i")
        if path.rsplit("/", 1)[-1] in LISTS and "$ref" in o:
            for i in range(r.small(False, 32)):
                self.read(o, r, f"{path}/{i}")
            return None
        if self.crafting and o.get("$ref", "").endswith("RecipeIngredient.json"):
            return ingredient(r)
        while "$ref" in o:
            name = o["$ref"].removeprefix("./").removesuffix(".json")
            if name.endswith("CompoundTag"):
                return nbt(r)
            more = self.load(o["$ref"])
            o = {**more, **{k: v for k, v in o.items() if k != "$ref"}, **({"$ref": more["$ref"]} if "$ref" in more else {})}
        try:
            return self.value(o, r, path)
        except Wrong as e:
            if not e.args[1:]:
                raise Wrong(e.args[0], path or name, r.at) from None
            raise

    def value(self, o, r, path):
        if o.get("format") == "uuid" or o.get("x-underlying-type") == "uuid":
            return r.take(16)
        one = o.get("oneOf")
        if "enum" in o or one and all("const" in x for x in one):
            options = o.get("x-serialization-options", [])
            names = o.get("enum") or [x["const"] for x in one]
            if "Enum-as-Value" not in options:
                if (t := r.text()).lower() not in [str(n).lower() for n in names]:
                    raise Wrong(f"{t!r} is not in the list {names[:9]}")
                return t
            n = self.number(o, r)
            known = o.get("x-enum-binary-value") or [x.get("x-enum-binary-value") for x in one or []]
            if known and None not in known and n not in known and "Allow unknown enum values" not in options:
                raise Wrong(f"{n} is not one of {known[:20]}")
            return n
        if one:
            n = r.small(False, 32)
            if n >= len(one):
                raise Wrong(f"choice {n} of {len(one)}")
            return self.read(one[n], r, f"{path}/{n}")
        kind = o.get("type")
        if kind == "object":
            if o.get("additionalProperties"):
                for _ in range(r.small(False, 32)):
                    entry = o["additionalProperties"]
                    if set(entry.get("properties", {})) == {"key", "value"}:
                        self.read(entry["properties"]["key"], r, path + "/key")
                        entry = entry["properties"]["value"]
                    else:
                        r.text()
                    self.read(entry, r, path + "/entry")
            for k, v in sorted(o.get("properties", {}).items(), key=lambda e: e[1].get("x-ordinal-index", 0)):
                if k in o.get("required", []) or "default" in v or r.fixed("?"):
                    self.read(v, r, f"{path}/{k}")
        elif kind == "array":
            low, high = o.get("minItems"), o.get("maxItems")
            n = low if low is not None and low == high else self.count(o, r)
            if high is not None and n > high:
                raise Wrong(f"{n} entries, but {high} are allowed")
            options = {"x-serialization-options": o["x-serialization-options"]} if "Enum-as-Value" in o.get("x-serialization-options", []) else {}
            for i in range(n):
                self.read({**o["items"], **options}, r, f"{path}/{i}")
        elif kind == "string":
            n = len(r.take(self.count(o, r)))
            if n > o.get("maxLength", n):
                raise Wrong(f"{n} letters, but {o['maxLength']} are allowed")
        elif kind in ("integer", "number", "boolean"):
            n = self.number(o, r)
            if not o.get("minimum", n) <= n <= o.get("maximum", n):
                raise Wrong(f"{n} is not between {o.get('minimum')} and {o.get('maximum')}")
        elif kind is None:
            nbt(r)
        else:
            raise Wrong(f"the documentation has the unknown type {kind}")


def main():
    docs = Docs(sys.argv[1])
    good, bad, skipped = collections.Counter(), {}, collections.Counter()
    for line in sys.stdin:
        version, number, body = (line.split() + [""])[:3]
        number, body = int(number), bytes.fromhex(body)
        if int(version) != docs.version or number not in docs.packets:
            skipped[version if int(version) != docs.version else f"no description of {number}"] += 1
            continue
        r, name = In(body), docs.packets[number].removesuffix(".json")
        docs.crafting = docs.packets[number] in OTHER_INGREDIENTS
        try:
            docs.read(docs.load(docs.packets[number]), r, "")
            if r.at < len(body):
                raise Wrong(f"{len(body) - r.at} bytes are left", "the end", r.at)
            good[name] += 1
        except (Wrong, UnicodeDecodeError, RecursionError) as e:
            bad.setdefault((name, str(e.args[:2])), []).append((e.args, body))
    for (name, _), all in bad.items():
        args, body = all[0]
        print(f"WRONG {len(all)} x {name}: {args} in {body[:200].hex()}")
    print(f"protocol {docs.version}: {sum(good.values())} packets of {len(good)} kinds fit, {sum(map(len, bad.values()))} don't")
    print("fit:", ", ".join(f"{n.removesuffix('Packet')} {c}" for n, c in sorted(good.items())))
    print("skipped:", dict(skipped))
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
