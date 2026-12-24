#!/usr/bin/env python3
"""Makes the files in data/, which say what Java's blocks, items and so on are called in Bedrock.

    python3 tools/make_data.py GEYSER MAPPINGS REPORTS_OLD REPORTS_NEW

GEYSER       the source of https://github.com/GeyserMC/Geyser (MIT)
MAPPINGS     the source of https://github.com/GeyserMC/mappings (MIT)
REPORTS_OLD  what `java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports` writes into generated/reports,
             for the Java version that MAPPINGS was made for
REPORTS_NEW  the same for the version of the server

Everything is stored by name, so that a new Java version that only adds things needs no new files.
"""
import base64, json, re, struct, sys, zlib
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from nbt import load, network, text, varint, zigzag

GEYSER, MAPPINGS, OLD, NEW = map(Path, sys.argv[1:5])
BEDROCK = GEYSER / "core/src/main/resources/bedrock"
OUT = Path(__file__).parent.parent / "data"
VERSIONS = [("26_40", 2168), ("26_50", 2193), ("26_60", 2225), ("26_70", 2259)]
short = lambda n: n.removeprefix("minecraft:")


def save(name, data):
    packer = zlib.compressobj(9, zlib.DEFLATED, -15, 9)
    packed = packer.compress(data) + packer.flush()
    (OUT / name).write_bytes(packed)
    print(f"{name}: {len(data)} bytes, {len(packed)} packed")


def listed(items):
    items = list(items)
    return varint(len(items)) + b"".join(items)


# ---- blocks ----


def java_states(folder):
    """number of the state -> (block, properties)"""
    all = {}
    for name, b in json.loads((folder / "blocks.json").read_text()).items():
        for s in b["states"]:
            all[s["id"]] = (short(name), s.get("properties", {}))
    return [all[i] for i in range(len(all))]


old_states, new_states = java_states(OLD), java_states(NEW)
mapping = load(MAPPINGS / "blocks.nbt")["bedrock_mappings"]
assert len(mapping) == len(old_states), "REPORTS_OLD is another version than the mappings"
key = lambda s: (s[0], tuple(sorted(s[1].items())))
known = {}
for (name, props), m in zip(old_states, mapping):
    known[key((name, props))] = (short(m.get("bedrock_identifier", name)), m.get("state", {}))
by_name = defaultdict(list)
for (name, _), m in known.items():
    by_name[name].append(m)

# Blocks that are newer than the mappings look like an older block with another name.
LIKE = {"slab": "polished_diorite_slab", "stairs": "polished_diorite_stairs", "wall": "diorite_wall", "calcite_pillar": "quartz_pillar",
        "ice_crystal": "amethyst_cluster"}


def translate(name, props):
    """Java state -> name and state in the newest Bedrock version"""
    if m := known.get(key((name, props))):
        return m
    if name in by_name:  # a property that Bedrock doesn't have was added
        return by_name[name][0]
    if name == "icicle":
        thick = {"tip_merge": "merge"}.get(props["thickness"], props["thickness"])
        return name, {"attached_bit": (1, int(props["attached"] == "true")), "dripstone_thickness": thick,
                      "hanging": (1, int(props["vertical_direction"] == "down"))}
    if name == "brittle_ice":
        return name, {"age": (3, int(props["age"]))}
    like = LIKE.get(name) or LIKE.get(name.rsplit("_", 1)[-1])
    if like:
        old, state = known[key((like, props))]
        double = old.endswith("double_slab")
        return name.removesuffix("_slab") + "_double_slab" if double else name, state
    return name, {}


def java_fallbacks():
    """What Geyser shows to clients that are older than a block. Its source is a list of `addBlock(new, old)`."""
    source = (GEYSER / "core/src/main/java/org/geysermc/geyser/registry/populator/conversion/WildernessBoundConverter.java").read_text()
    name = r'(?:Blocks\.(\w+)|"minecraft:(\w+)")'
    out = {}
    for m in re.finditer(rf"addBlock(?:Only)?\({name},\s*{name}", source):
        new, old = (m[1] or m[2]).lower(), (m[3] or m[4]).lower()
        out[new] = old
    return out


FALLBACK_26_40 = java_fallbacks() | {"prismarine_bricks_stairs": "prismarine_bricks_stairs"}
# newer than 26.60 / 26.50, not known to Geyser yet
FALLBACK_26_60 = {"calcite": "calcite", "polished_calcite": "polished_diorite", "polished_calcite_brick": "stone_brick", "snow_brick": "quartz_brick",
                  "packed_ice_brick": "prismarine_brick"}
SINGLE = {"brittle_ice": "ice", "calcite_pillar": "quartz_pillar", "chiseled_packed_ice": "packed_ice", "chiseled_soulshale": "chiseled_deepslate",
          "packed_ice_bricks": "packed_ice", "polished_calcite": "polished_diorite", "polished_calcite_bricks": "calcite", "snow_bricks": "snow",
          "ice_crystal": "amethyst_cluster", "icicle": "pointed_dripstone"}
SHAPES = {"slab": "smooth_quartz_slab", "double_slab": "smooth_quartz_double_slab", "stairs": "smooth_quartz_stairs", "wall": "diorite_wall"}


def older(name, state, version, palette):
    """The same block in an older version of Bedrock"""
    state = dict(state)
    drop = lambda *names: [state.pop(k, None) for k in names]
    if version < 2259 and name not in palette:
        for base in FALLBACK_26_60:
            for shape, instead in SHAPES.items():
                if name == f"{base}_{shape}":
                    name = instead
        if name in SINGLE:
            name = SINGLE[name]
            if name in ("ice", "packed_ice", "snow"):
                state = {}
            drop("attached_bit")
    if version < 2259 and name.endswith("powered_repeater"):
        drop("locked")
    if version < 2259 and name == "scaffolding":
        drop("bottom")
    if version < 2225:
        if name in ("fire", "chorus_plant"):
            drop(*[k for k in state if k.startswith("minecraft:connection_")])
        if name == "redstone_wire":
            drop(*[k for k in state if k.startswith("redstone_") and k != "redstone_signal"])
    if version < 2193:
        name2 = FALLBACK_26_40.get(name, name)
        if name in ("shelf_mushroom", "straw_bed"):
            state = {}
        name = name2
        if name.endswith("_stairs"):
            drop("minecraft:corner")
        drop(*[k for k in state if k.startswith("minecraft:connection_")])
    return name, state


missing = Counter()
palettes = {}
blocks = defaultdict(lambda: [[] for _ in VERSIONS])
frozen = lambda state: tuple(sorted((k, v if isinstance(v, str) else v[1]) for k, v in state.items()))
for i, (file, version) in enumerate(VERSIONS):
    palette = load(BEDROCK / f"block_palette.{file}.nbt")["blocks"]
    exact, first = {}, {}
    for n, b in enumerate(palette):
        exact[short(b["name"]), frozen(b["states"])] = n
        first.setdefault(short(b["name"]), (n, b["states"]))
    palettes[version] = (palette, exact, first)
    for name, props in new_states:
        want, state = older(*translate(name, props), version, first)
        n = exact.get((want, frozen(state)))
        if n is None:
            missing[file, name, want in first] += 1
            n = first.get(want, first["info_update"])[0]
        blocks[name][i].append(n)
    # item frames are blocks in Bedrock, one for each direction
    for name in ("frame", "glow_frame"):
        for facing in range(6):
            blocks["bedrock:" + name][i].append(exact[name, frozen({"facing_direction": (3, facing), "item_frame_map_bit": (1, 0), "item_frame_photo_bit": (1, 0)})])
print("blocks without an exact match:", dict(missing) or "none")

data = listed(varint(v) + varint(len(palettes[v][0])) for _, v in VERSIONS)
rows = []
for name, per_version in blocks.items():
    row = text(name) + varint(len(per_version[0]))
    before = None
    for ids in per_version:
        # mostly the same steps as in the version before
        last = 0
        steps = []
        for n in ids:
            steps.append(n - last)
            last = n
        row += b"".join(zigzag(s - (before[j] if before else 0)) for j, s in enumerate(steps))
        before = steps
    rows.append(row)
save("blocks.bin", data + listed(rows))

# ---- items ----

items = json.loads((MAPPINGS / "items.json").read_text())
java_items = [short(n) for n, _ in sorted(json.loads((NEW / "registries.json").read_text())["minecraft:item"]["entries"].items(), key=lambda e: e[1]["protocol_id"])]
source = (GEYSER / "core/src/main/java/org/geysermc/geyser/registry/populator/conversion/WildernessBoundConverter.java").read_text()
ITEMS_26_40 = {m[1].lower(): m[2].lower() for m in re.finditer(r"addItem\(Items\.(\w+), Items\.(\w+)", source)}
ITEMS_26_40 |= {m[1].lower(): m[2].lower() for m in re.finditer(r"Items\.(\w+), Items\.(\w+), (?:false|true)", source)}
ITEMS_26_40 |= FALLBACK_26_40
ITEMS_26_60 = {"frostbite_spawn_egg": "stray_spawn_egg", "ice_ball": "snowball", "music_disc_flurry": "music_disc_cat"}

nbts, nbt_number = [b""], {b"": 0}


def nbt(b):
    if b not in nbt_number:
        nbt_number[b] = len(nbts)
        nbts.append(b)
    return nbt_number[b]


def data_driven(name, number, size, texture=None, title=None, swing=False):
    """Bedrock stacks some items differently. An item of this kind has the size that we want; Geyser does the same."""
    properties = {"allow_off_hand": (1, 1), "max_stack_size": (3, size)}
    if texture:
        properties = {"minecraft:icon": {"textures": {"default": texture}}} | properties
    components = {"item_properties": properties}
    if title:
        components = {"minecraft:display_name": {"value": title}} | components
    if swing:
        components["minecraft:throwable"] = {"do_swing_animation": (1, 1)}
        components["minecraft:projectile"] = {"projectile_entity": "minecraft:snowball"}
    return network({"name": "minecraft:" + name, "id": (3, number), "components": components})



names, name_number = [], {}
versions = []
unmatched = []
for file, version in VERSIONS:
    palette, exact, first = palettes[version]
    components = load(BEDROCK / f"item_components.{file}.nbt")
    states = {}
    ids = {}
    for e in json.loads((BEDROCK / f"runtime_item_states.{file}.json").read_text()):
        name, number, kind_, based = short(e["name"]), e["id"], e["version"], e["componentBased"]
        c = components.get(e["name"])
        c = network(c) if c else b""
        if name == "cake":
            c, based = data_driven(name, number, 1), True
        elif name == "armor_stand":
            c, based, kind_ = data_driven(name, number, 16, "armor_stand", "item.armor_stand.name"), True, 1
        elif name == "firework_rocket":
            c, based, kind_ = data_driven(name, number, 64, "fireworks", "item.fireworks.name", True), True, 1
        if name not in name_number:
            name_number[name] = len(names)
            names.append(name)
        ids[name] = (number, kind_ | based << 2, nbt(c))

    creative = json.loads((BEDROCK / f"creative_items.{file}.json").read_text())

    def block_of(e):
        if "block_state_b64" not in e:
            return None
        b = LittleEndian(base64.b64decode(e["block_state_b64"]))
        return exact[short(b["name"]), frozen(b["states"])]

    def LittleEndian(data):
        from nbt import Reader

        r = Reader(data)
        r.order = "<"
        t = r.number("b")
        r.text()
        return r.value(t)

    groups = [[["all", "construction", "nature", "equipment", "items", "itemCommandOnly", "undefined"].index(g["category"]), g["name"],
               short(g["icon"]["id"]), block_of(g["icon"])] for g in creative["groups"]]
    listing, blocks_of_items = [], defaultdict(list)
    for e in creative["items"]:
        name = short(e["id"])
        if name == "empty_map" and e.get("damage") == 2 or name not in ids:
            continue
        block = block_of(e)
        if block is not None:
            blocks_of_items[name].append(block)
        tag = base64.b64decode(e["nbt_b64"]) if "nbt_b64" in e else b""
        listing.append([name, e.get("damage", 0), block, nbt(tag), e["groupId"]])
    without_block = {name for name, _, block, _, _ in listing if block is None} | {"structure_block", "structure_void"}

    # Java item -> Bedrock item, number after the name, block that is drawn
    table = []
    for java in java_items:
        like = java
        if version < 2193:
            like = ITEMS_26_40.get(java, java)
        old = items.get("minecraft:" + like)
        if old:
            want, extra = short(old["bedrock_identifier"]), old.get("bedrock_data", 0)
        else:
            want, extra = like, 0
        if want not in ids:
            new = ITEMS_26_60.get(want)
            if not new:
                new = older(want, {}, version, first)[0]
            want = new
        if want not in ids:
            unmatched.append((file, java, want))
            want = "barrier"
        block = None
        if like in blocks and want not in without_block:
            of_java = blocks[like][[v for _, v in VERSIONS].index(version)]
            options = blocks_of_items[want]
            if len(options) == 1:
                block = options[0]
            else:
                # several blocks have this item, such as old slabs: the one among them that is a state of this block
                block = next((o for o in options if o in of_java), None)
                if block is None:
                    # the first state in the palette with the values that all states of the Java block share
                    kinds = Counter(palette[n]["name"] for n in of_java)
                    main = palette[options[0]]["name"] if options and palette[options[0]]["name"] in kinds else kinds.most_common(1)[0][0]
                    same = [set(frozen(palette[n]["states"])) for n in of_java if palette[n]["name"] == main]
                    shared = set.intersection(*same)
                    block = next(n for n, b in enumerate(palette) if b["name"] == main and shared <= set(frozen(b["states"])))
        table.append((want, extra, block))
    versions.append((ids, groups, listing, table))
print("items without a match:", unmatched or "none")

number_or_none = lambda n: varint(0 if n is None else n + 1)
data = listed(map(text, names)) + listed(varint(len(b)) + b for b in nbts) + listed(map(text, java_items))
for ids, groups, listing, table in versions:
    rows, last = [], 0
    for name in names:
        if name in ids:
            n, flags, c = ids[name]
            rows.append(varint(flags + 1) + zigzag(n - last) + varint(c))
            last = n
        else:
            rows.append(b"\0")
    data += b"".join(rows)
    data += b"".join(varint(name_number[w]) + varint(extra) + number_or_none(block) for w, extra, block in table)
    data += listed(varint(c) + text(n) + varint(name_number[i]) + number_or_none(b) for c, n, i, b in groups)
    data += listed(varint(name_number[n]) + varint(d) + number_or_none(b) + varint(t) + varint(g) for n, d, b, t, g in listing)
save("items.bin", data)

# ---- the world ----

short_le = lambda n: struct.pack("<H", n & 0xFFFF)
float_le = lambda f: struct.pack("<f", f)

strings, string_number = [], {}


def string(s):
    if s not in string_number:
        string_number[s] = len(strings)
        strings.append(s)
    return short_le(string_number[s])


# The content of the packet "BiomeDefinitionList", the same for all versions
rows = []
for name, b in json.loads((BEDROCK / "stripped_biome_definitions.json").read_text()).items():
    c = b["mapWaterColor"]
    row = string(short(name)) + short_le(-1 if b["id"] is None else b["id"])
    row += b"".join(float_le(b[k]) for k in ("temperature", "downfall", "foliageSnow", "depth", "scale"))
    row += struct.pack("<I", c["a"] << 24 | c["r"] << 16 | c["g"] << 8 | c["b"]) + bytes([b["rain"], 1])
    rows.append(row + listed(string(t) for t in b["tags"]) + b"\0")
biome_packet = listed(rows) + listed(map(text, strings))
biome_ids = {short(n): b["bedrock_id"] for n, b in json.loads((MAPPINGS / "biomes.json").read_text()).items()}
entity_packet = network(load(BEDROCK / "entity_identifiers.dat", network=True))
# blocks that Bedrock itself wants to be told about in "StartGame"
driven = []
for file, _ in VERSIONS:
    path = BEDROCK / f"data_driven_blocks.{file}.nbt"
    all = load(path) if path.exists() else {}
    driven.append(listed(text(k) + network(v) for k, v in all.items()))
data = listed(text(n) + varint(i) for n, i in sorted(biome_ids.items()))
data += b"".join(varint(len(p)) + p for p in [biome_packet, entity_packet, *driven])
save("world.bin", data)

# ---- lists of names: one line for each thing, words separated by tabs ----

lines = []


def line(*words):
    lines.append("\t".join(str(w) for w in words))


plain = lambda v: f"{v:g}" if isinstance(v, float) else v
for name, to in json.loads((MAPPINGS / "sounds.json").read_text()).items():
    how = to if isinstance(to, dict) else {"play_sound": to}
    # the name in Bedrock, and what to multiply loudness and pitch with
    line("sound", short(name), how["play_sound"], *[plain(float(how.get(k, 1))) for k in ("volume", "pitch") if len(how) > 1])
for name, to in json.loads((MAPPINGS / "particles.json").read_text()).items():
    for kind in ("bedrock_id", "level_event", "particle_type"):
        # Geyser's own particles come with its resource pack, which this plugin doesn't have
        if kind in to and not to[kind].startswith("geyser"):
            line("particle", short(name), kind, to[kind])
for name, to in json.loads((MAPPINGS / "map_decorations.json").read_text()).items():
    line("marker", short(name), to["bedrock_id"], to.get("color", -1))


def calls(chain):
    """The parts of `.a(b).c(d)`"""
    at = 0
    while m := re.compile(r"\.\s*(?:<[\w<>, ?]+>)?(\w+)\(").search(chain, at):
        at, depth = m.end(), 1
        while depth:
            depth += {"(": 1, ")": -1}.get(chain[at], 0)
            at += 1
        yield m[1], chain[m.end():at - 1].strip()


def setter(call):
    """What an entry of an entity's metadata is for"""
    if m := re.search(r"::(?:set)?(\w+)$", call):
        return re.sub(r"(?<!^)(?=[A-Z])", "_", m[1]).lower()
    if m := re.search(r"EntityFlag\.(\w+)", call):
        return "flag:" + m[1].lower()
    if m := re.search(r"EntityDataTypes\.(\w+)", call):
        return "data:" + m[1].lower()
    return "pose" if "setPose" in call else "-"


source = (GEYSER / "core/src/main/java/org/geysermc/geyser/entity/VanillaEntities.java").read_text()
source = re.sub(r"/\*.*?\*/", "", re.sub(r"//[^\n]*", "", source[source.index("static {"):]), flags=re.S)
size = lambda n: float(eval(n.lower().replace("f", "")))
known_entities = {}
for m in re.finditer(r"(\w+) = (\w+\s*\.(?:[^;]|;(?=[^\n]*\n\s*[\w}]*\s*\}?\)))*?\.build\([^;]*\));", source):
    e = {"name": None, "id": None, "width": 0.0, "height": 0.0, "offset": 0.0, "data": []}
    for call, value in calls(m[2]):
        if call in ("inherited", "baseInherited"):
            base = known_entities[value.split(",")[-1].strip()]
            e |= {k: base[k] for k in ("width", "height", "offset")} | {"data": list(base["data"])}
        elif call == "type":
            e["name"] = value.split(".")[-1].lower()
        elif call in ("width", "height", "offset"):
            e[call] = size(value)
        elif call == "heightAndWidth":
            e["width"] = e["height"] = size(value)
        elif call == "bedrockIdentifier":
            e["id"] = short(value.strip('"'))
        elif call == "bedrockDefinition":
            same = value.split(".")[-1].lower()
            e["id"] = {"evocation_illager": same, "armor_stand": same, "splash_potion": same}.get(same, same)
        elif call == "addTranslator":
            e["data"].append(setter(value))
    known_entities[m[1]] = e
    if e["name"]:
        line("entity", e["name"], e["id"] or e["name"], *[plain(e[k]) for k in ("width", "height", "offset")], " ".join(e["data"]))

for item in java_items:
    n = json.loads((NEW / f"minecraft/components/item/{item}.json").read_text())["components"].get("minecraft:max_stack_size", 1)
    if n != 64:
        line("stack", item, n)
source = (GEYSER / "core/src/main/java/org/geysermc/geyser/level/block/Blocks.java").read_text()
for name, how in re.findall(r'new \w+\("(\w+)", builder\(\)(.*)', source):
    time = re.search(r"destroyTime\((-?[\d.]+)", how)
    line("block", name, plain(float(time[1])) if time else 0, int("requiresCorrectToolForDrops" in how))
for name, items in json.loads((BEDROCK / "item_tags.26_30.json").read_text()).items():
    if len(items) > 1:
        line("tag", short(name), " ".join(sorted(short(i) for i in items)))
print(Counter(l.split("\t")[0] for l in lines))
save("names.bin", "\n".join(lines).encode())
