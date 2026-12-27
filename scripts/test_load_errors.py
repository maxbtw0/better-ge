"""Regressionstest mit der Release-EXE im isolierten Hintergrundmodus."""
from pathlib import Path
import subprocess
import tempfile
import unittest

EXE = Path(__file__).resolve().parents[1] / "dist" / "betterGE.exe"


class LoadErrors(unittest.TestCase):
    def test_benchmark_rejects_broken_scene(self):
        with tempfile.TemporaryDirectory() as folder:
            for name, xml, cause in [
                ("broken.i3d", "<i3D><Scene", "XML"),
                ("missing.i3d", '<i3D><Shapes externalShapesFile="absent.shapes"/><Scene/></i3D>', "absent.shapes"),
            ]:
                with self.subTest(name=name):
                    path = Path(folder) / name
                    path.write_text(xml)
                    run = subprocess.run(
                        [EXE, "--background", "--bench", "0.3", path],
                        capture_output=True, timeout=60, encoding="utf-8", errors="replace",
                    )
                    self.assertEqual(run.returncode, 3)
                    self.assertIn(name, run.stderr)
                    self.assertIn(cause, run.stderr)
                    self.assertNotIn(" FPS", run.stderr)


if __name__ == "__main__":
    unittest.main()
