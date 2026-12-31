#!/usr/bin/env python3
"""
TZF / TZFB utility for TinyASR:
  - prune-en: Surgically prune ru & uk token blocks out of en-ru-uk.tzf -> pure en.tzf
  - bundle:   Pack en.tzf + el.tzf + silero_vad.onnx + tinylid.bin into one en-el.tzfb file
"""
import struct, sys, os, gzip

def read_tzf(path):
    data = open(path, "rb").read()
    pos = 0
    magic = data[pos:pos+4]; pos += 4
    v2 = magic != b"TZF1"
    v3 = magic in (b"TZF3", b"TZF4", b"TZF5", b"TZF6", b"TZF7")
    def u8():
        nonlocal pos; v = data[pos]; pos += 1; return v
    def u16():
        nonlocal pos; v = struct.unpack_from("<H", data, pos)[0]; pos += 2; return v
    def u32():
        nonlocal pos; v = struct.unpack_from("<I", data, pos)[0]; pos += 4; return v
    def i32():
        nonlocal pos; v = struct.unpack_from("<i", data, pos)[0]; pos += 4; return v
    def rstr():
        nonlocal pos; n = u16(); s = data[pos:pos+n].decode("utf-8"); pos += n; return s
    def align4():
        nonlocal pos; pos = (pos + 3) & ~3

    cfg = []
    for _ in range(u32()):
        cfg.append((rstr(), i32()))
    text = []
    if v3:
        for _ in range(u32()):
            text.append((rstr(), rstr()))
    tensors = []
    for _ in range(u32()):
        k = rstr()
        integer = v2 and (u8() == 1)
        nd = u8()
        dims = [u32() for _ in range(nd)]
        n = 1
        for d in dims: n *= d
        if not integer:
            align4()
            raw = data[pos:pos + n * 4]; pos += n * 4
            tensors.append({"name": k, "integer": False, "dims": dims, "raw": raw})
        else:
            bits = u8(); group = u32(); st = u8(); align4()
            rows = dims[0]
            row = ((n // rows + group - 1) // group) * group
            total = rows * row
            raw_len = total if bits == 8 else (total + 1) // 2
            raw = data[pos:pos + raw_len]; pos += raw_len
            align4()
            scale_len = (total // group) * (2 if st == 1 else 4)
            scales = data[pos:pos + scale_len]; pos += scale_len
            tensors.append({
                "name": k, "integer": True, "dims": dims,
                "bits": bits, "group": group, "st": st,
                "row": row, "raw": raw, "scales": scales
            })
    pieces = [rstr() for _ in range(u32())]
    assert pos == len(data), f"Trailing bytes: {pos} != {len(data)}"
    return magic, cfg, text, tensors, pieces

def write_tzf(path, magic, cfg, text, tensors, pieces):
    out = bytearray()
    out += magic
    v2 = magic != b"TZF1"
    v3 = magic in (b"TZF3", b"TZF4", b"TZF5", b"TZF6", b"TZF7")
    def w_u8(v): out.append(v)
    def w_u16(v): out.extend(struct.pack("<H", v))
    def w_u32(v): out.extend(struct.pack("<I", v))
    def w_i32(v): out.extend(struct.pack("<i", v))
    def w_str(s):
        b = s.encode("utf-8")
        w_u16(len(b))
        out.extend(b)
    def align4():
        pad = (4 - (len(out) % 4)) % 4
        if pad: out.extend(b"\x00" * pad)

    w_u32(len(cfg))
    for k, v in cfg:
        w_str(k); w_i32(v)
    if v3:
        w_u32(len(text))
        for k, v in text:
            w_str(k); w_str(v)
    w_u32(len(tensors))
    for t in tensors:
        w_str(t["name"])
        if v2:
            w_u8(1 if t["integer"] else 0)
        w_u8(len(t["dims"]))
        for d in t["dims"]: w_u32(d)
        if not t["integer"]:
            align4()
            out.extend(t["raw"])
        else:
            w_u8(t["bits"]); w_u32(t["group"]); w_u8(t["st"])
            align4()
            out.extend(t["raw"])
            align4()
            out.extend(t["scales"])
    w_u32(len(pieces))
    for p in pieces:
        w_str(p)
    with open(path, "wb") as f:
        f.write(out)

def prune_en(src, dst):
    magic, cfg, text, tensors, pieces = read_tzf(src)
    cfg_d = dict(cfg)
    shared = cfg_d["shared"]
    lang_size = cfg_d["lang_size"]
    new_vocab = shared + lang_size # 32 + 1024 = 1056
    old_vocab = cfg_d["vocab"]
    print(f"Pruning {src}: vocab {old_vocab} -> {new_vocab}, n_langs {cfg_d['n_langs']} -> 1")

    new_cfg = []
    for k, v in cfg:
        if k == "n_langs": new_cfg.append((k, 1))
        elif k == "vocab": new_cfg.append((k, new_vocab))
        else: new_cfg.append((k, v))

    new_text = [(k, v) for k, v in text if k == "lang.0" or k.startswith("lang.0.")]

    new_tensors = []
    for t in tensors:
        name = t["name"]
        if name in ("decoder.embedding.weight", "joiner.output_linear.weight"):
            assert t["integer"] and t["dims"][0] == old_vocab
            cols = t["dims"][1]
            row = t["row"]
            bits = t["bits"]
            group = t["group"]
            st = t["st"]
            assert bits == 8 and row == cols and group == cols
            new_raw = t["raw"][:new_vocab * row]
            scale_elem = 2 if st == 1 else 4
            new_scales = t["scales"][:new_vocab * (row // group) * scale_elem]
            nt = dict(t)
            nt["dims"] = [new_vocab, cols]
            nt["raw"] = new_raw
            nt["scales"] = new_scales
            new_tensors.append(nt)
        elif name == "joiner.output_linear.bias":
            assert not t["integer"] and t["dims"] == [old_vocab]
            nt = dict(t)
            nt["dims"] = [new_vocab]
            nt["raw"] = t["raw"][:new_vocab * 4]
            new_tensors.append(nt)
        else:
            new_tensors.append(t)

    new_pieces = pieces[:new_vocab]
    write_tzf(dst, magic, new_cfg, new_text, new_tensors, new_pieces)
    print(f"Wrote {dst}: {os.path.getsize(src):,} -> {os.path.getsize(dst):,} bytes (saved {os.path.getsize(src)-os.path.getsize(dst):,} bytes)")

def bundle(en_path, el_path, vad_path, lid_path, out_path):
    # TZFB v1 format:
    # magic: b"TZFB" (4 bytes)
    # version: u32 = 1
    # count: u32 = number of named blobs
    # for each blob:
    #   name_len: u16, name: utf8
    #   data_len: u64, data: bytes
    blobs = [
        ("en.tzf", open(en_path, "rb").read()),
        ("el.tzf", open(el_path, "rb").read()),
        ("silero_vad.onnx", open(vad_path, "rb").read()),
        ("tinylid.bin", open(lid_path, "rb").read()),
    ]
    out = bytearray(b"TZFB")
    out.extend(struct.pack("<II", 1, len(blobs)))
    for name, data in blobs:
        nb = name.encode("utf-8")
        out.extend(struct.pack("<H", len(nb)))
        out.extend(nb)
        out.extend(struct.pack("<Q", len(data)))
        out.extend(data)
    with open(out_path, "wb") as f:
        f.write(out)
    print(f"Wrote bundle {out_path}: {len(out):,} bytes ({len(out)/1024/1024:.2f} MiB)")

if __name__ == "__main__":
    cmd = sys.argv[1]
    if cmd == "prune-en":
        prune_en(sys.argv[2], sys.argv[3])
    elif cmd == "bundle":
        bundle(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5], sys.argv[6])
    else:
        raise SystemExit(f"Unknown cmd {cmd}")
