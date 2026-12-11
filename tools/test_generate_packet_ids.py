#!/usr/bin/env python3
"""tools/generate_packet_ids.py renders rustfmt-clean output and --check compares it with the committed file."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate_packet_ids as gen

SCRIPT = Path(gen.__file__)
INFO = {"protocol_version": 1, "name": "test"}
REPORT = {
    "handshake": {"serverbound": {"minecraft:intention": {"protocol_id": 0}}},
    "status": {
        "clientbound": {"minecraft:status_response": {"protocol_id": 0}},
        "serverbound": {"minecraft:status_request": {"protocol_id": 0}},
    },
}


class GeneratePacketIdsTest(unittest.TestCase):
    def test_render_is_rustfmt_formatted(self):
        text = gen.render(REPORT, INFO)
        self.assertEqual(text, gen.rustfmt(text))
        self.assertIn("pub const INTENTION: i32 = 0;", text)

    def test_check_flags_a_stale_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "packets.json"
            report.write_text(json.dumps(REPORT))
            out = Path(tmp) / "ids.rs"
            out.write_text(gen.render(REPORT, INFO))
            gen.lab.version_info = lambda *a: INFO
            argv = sys.argv
            try:
                sys.argv = [str(SCRIPT), "--report", str(report), "--out", str(out), "--check"]
                self.assertEqual(gen.main(), 0)
                out.write_text(out.read_text() + "// stale\n")
                self.assertEqual(gen.main(), 1)
            finally:
                sys.argv = argv


if __name__ == "__main__":
    unittest.main()
