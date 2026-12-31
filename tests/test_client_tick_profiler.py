"""Resource-free checks for the client tick profiler harness."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools import compare_client_tick_profiles as profiles
from tools import test_client_tick_profiler_parity as parity


class ClientTickProfilerTests(unittest.TestCase):
    def test_prepared_jars_and_launcher_assets_have_distinct_roots(self):
        with tempfile.TemporaryDirectory() as tmp:
            launcher = Path(tmp) / 'launcher'
            index = launcher / 'assets/indexes/sample.json'
            index.parent.mkdir(parents=True)
            index.write_text('{}')
            prepared = Path(tmp) / 'prepared'
            prepared.mkdir()
            jar = prepared / 'jars/client.jar'
            jar.parent.mkdir()
            jar.write_bytes(b'fixture')
            manifest = prepared / 'manifest.json'
            manifest.write_text(json.dumps({
                'javaVersion': {'majorVersion': 25}, 'libraries': [],
                'assetIndex': {'id': 'sample', 'sha1': parity.lab.digest(index, 'sha1')},
            }))
            lock = {'minecraft': {
                'version': 'sample', 'java_major': 25,
                'manifest_sha1': parity.lab.digest(manifest, 'sha1'),
                'client_sha1': parity.lab.digest(jar, 'sha1'),
            }}
            with (patch.dict(os.environ, HORIZON_MINECRAFT_DIR=str(launcher)),
                  patch.object(parity.lab, 'config', return_value=(lock, prepared)),
                  patch.object(parity.base, 'verify_artifacts', return_value=(lock, {'client': jar}, []))):
                self.assertEqual(parity.client_inputs(), (lock, jar, index, launcher / 'assets'))

    def test_focused_counts_scale_with_parent_visits(self):
        def sample(ticks, chests):
            return {'chest': {'counts': {
                'root.tick.entities': ticks,
                'root.tick.blockEntities': ticks,
                'root.tick.blockEntities.minecraft:chest': chests,
            }}}

        for count in (1, 2, 3):
            with self.subTest(count=count), patch.object(
                    profiles, 'read', side_effect=[sample(28, 28), sample(2, count)]):
                if count == 2:
                    profiles.compare_horizon('vanilla', 'candidate')
                else:
                    with self.assertRaisesRegex(SystemExit, 'visits per parent'):
                        profiles.compare_horizon('vanilla', 'candidate')
