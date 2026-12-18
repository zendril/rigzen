"""Compare embedded Cortex Control plugin mapping names with a private Rigzen catalog."""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import re
import xml.etree.ElementTree as ET


def read_bounded(path, limit):
    if not path.is_file() or not 0 < path.stat().st_size <= limit:
        raise ValueError("expected a nonempty file within the input limit")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError("oversize input")
    return data


def mappings(binary):
    # Read only the import mappings. Never execute the editor or export its XML.
    start, end = b'<mapping plugin="', b"</mapping>"
    groups = defaultdict(set)
    count = 0
    pos = 0
    while (pos := binary.find(start, pos)) != -1:
        stop = binary.find(end, pos, pos + 524288)
        count += 1
        if stop == -1 or count > 256:
            raise ValueError("unsupported editor mapping boundary")
        block = binary[pos : stop + len(end)]
        pos = stop + len(end)
        if b"<!DOCTYPE" in block or b"<!ENTITY" in block or b"\0" in block:
            raise ValueError("unsupported editor mapping markup")
        root = ET.fromstring(block)
        slug = root.get("plugin", "")
        if not re.fullmatch(r"[a-zA-Z0-9._-]{1,64}", slug) or root.find("parameter_mapping") is None:
            raise ValueError("unrecognized editor mapping")
        names = {item.get("model") for item in root.iter() if item.get("model")}
        if not names:
            raise ValueError("no model references in mapping")
        groups[slug].update(names)
    if not groups:
        raise ValueError("no recognized plugin mappings in this editor")
    return count, groups


def compare(binary, catalog, editor_version):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", editor_version):
        raise ValueError("provide the exact editor version")
    if (catalog["format"], catalog["version"], catalog["device"]) != (
        "rigzen.qc-catalog", 1, "quad_cortex_full_size"
    ):
        raise ValueError("unsupported Rigzen catalog")
    count, groups = mappings(binary)
    index = defaultdict(list)
    for key, model in catalog["definitions"]["models"].items():
        index[model["name"]].append((int(key), model["plugin"], model["sku"]))
    rows = []
    ids = defaultdict(set)
    for slug, refs in sorted(groups.items()):
        candidates = defaultdict(list)
        missing = ambiguous = untagged = 0
        for name in sorted(refs):
            matches = index.get(name, [])
            if not matches:
                missing += 1
            elif len(matches) != 1:
                ambiguous += 1
            else:
                mid, plugin, sku = matches[0]
                if plugin is None:
                    untagged += 1
                else:
                    candidates[plugin].append({"id": mid, "sku": sku})
                    ids[plugin].add(slug)
        rows.append({
            "mapping": slug, "distinct_names": len(refs), "missing": missing,
            "ambiguous": ambiguous, "without_direct_plugin": untagged,
            "exact_name_evidence": dict(candidates),
        })
    for row in rows:
        keys = list(row["exact_name_evidence"])
        row["candidate_plugin_id"] = (
            keys[0] if len(keys) == 1 and len(ids[keys[0]]) == 1 else None
        )
    return {
        "format": "rigzen.qc-editor-evidence", "version": 1,
        "editor_version": editor_version, "coros": catalog["firmware"],
        "catalog_sha256": catalog["sha256"], "mapping_documents": count,
        "families": rows, "ownership_verified": False, "device_write_allowed": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--editor", required=True, type=Path)
    parser.add_argument("--version", required=True, help="Cortex Control release")
    parser.add_argument("--catalog", required=True, type=Path, help="checked private v1 JSON")
    args = parser.parse_args()
    try:
        catalog = json.loads(read_bounded(args.catalog, 4 * 1024 * 1024))
        result = compare(read_bounded(args.editor, 256 * 1024 * 1024), catalog, args.version)
    except (OSError, ValueError, KeyError, TypeError, ET.ParseError) as error:
        parser.error(f"unable to cross-check the editor and catalog ({type(error).__name__})")
    print(json.dumps(result, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
