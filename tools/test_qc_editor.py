import importlib.util
from pathlib import Path
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / ".agents/skills/qc-catalog/scripts/editor_mapping.py"
spec = importlib.util.spec_from_file_location("editor_mapping", SCRIPT)
editor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(editor)


def mapping(slug, *names):
    entries = "".join(f'<device model="{name}"/>' for name in names)
    return f'<mapping plugin="{slug}">{entries}<parameter_mapping/></mapping>'.encode()


def compare(data):
    catalog = {
        "format": "rigzen.qc-catalog", "version": 1, "device": "quad_cortex_full_size",
        "firmware": "2.0.0", "sha256": "sample",
        "definitions": {"models": {
            str(i): {"name": name, "plugin": plugin, "sku": sku}
            for i, (name, plugin, sku) in enumerate([
                ("Clean", 7, 8), ("Gain", None, None), ("Shared", 1, 2),
                ("Shared", 7, 8), ("Cab", 7, 9), ("Drive", 1, 2),
            ], 1)
        }},
    }
    return editor.compare(data, catalog, "1.0.2")


class EditorTest(unittest.TestCase):
    def test_exact_names_only_and_multiple_skus(self):
        doc = mapping("alpha", "Clean", "Cab", "Gain", "Shared", "Unknown")
        result = compare(b"other data" + doc + b"\0" + doc)
        self.assertEqual(result["mapping_documents"], 2)
        self.assertFalse(result["ownership_verified"])
        self.assertFalse(result["device_write_allowed"])
        self.assertEqual(result["coros"], "2.0.0")
        self.assertEqual(result["editor_version"], "1.0.2")
        row, = result["families"]
        self.assertEqual(row["distinct_names"], 5)
        self.assertEqual(row["candidate_plugin_id"], 7)
        self.assertEqual(row["missing"], 1)
        self.assertEqual(row["ambiguous"], 1)
        self.assertEqual(row["without_direct_plugin"], 1)
        self.assertEqual({item["sku"] for item in row["exact_name_evidence"][7]}, {8, 9})

    def test_ambiguous_associations_remain_unresolved(self):
        for binary in (mapping("a", "Clean", "Drive"), mapping("a", "Clean") + mapping("b", "Cab")):
            for row in compare(binary)["families"]:
                self.assertIsNone(row["candidate_plugin_id"])

    def test_no_mapping_or_partial_mapping(self):
        for data in (b"absent", mapping("a", "Clean")[:-1], mapping("a"), mapping("../a", "Clean")):
            with self.assertRaises(ValueError):
                editor.mappings(data)
