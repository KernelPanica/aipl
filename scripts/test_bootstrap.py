import importlib.util
from pathlib import Path
import tempfile
import json
import sys
import unittest

spec = importlib.util.spec_from_file_location('bootstrap', Path(__file__).with_name('bootstrap.py'))
b = importlib.util.module_from_spec(spec)
spec.loader.exec_module(b)

class ContractChecks(unittest.TestCase):
    def test_checks_each_generation_and_c0(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            seen = []
            def run(label, command, cwd, extra=None, expected=0):
                seen.append((label, expected))
                if 'violated' in label: return b'VIOLATED'
                if 'unknown' in label: return b'UNKNOWN'
                return b'PROVEN'
            b.contract_checks(run, base, base, [Path('c0'), Path('c1'), Path('c2'), Path('c3')])
            self.assertEqual(len(seen), 28)
            self.assertTrue(any('violated-c0-build' in label and code == 1 for label, code in seen))
            self.assertTrue(any('invalid-c3-build' in label and code == 1 for label, code in seen))

    def test_rejects_missing_verdict(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaisesRegex(RuntimeError, 'missing PROVEN'):
                b.contract_checks(lambda *a, **kw: b'', Path(d), Path(d), [Path('c0')])

    def test_rejects_executable_on_failed_build(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            def run(label, command, cwd, extra=None, expected=0):
                if 'violated' in label:
                    build = Path(command[-1]) / 'build'
                    build.mkdir(exist_ok=True)
                    (build / 'app').touch()
                    return b'VIOLATED'
                return b'PROVEN'
            with self.assertRaisesRegex(RuntimeError, 'created an executable'):
                b.contract_checks(run, base, base, [Path('c0')])

class RunnerChecks(unittest.TestCase):
    def test_actual_process_wrong_exit_persists_evidence(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d)
            manifest = {'files': {}, 'commands': [], 'status': 'BLOCKED'}
            with self.assertRaisesRegex(RuntimeError, 'unexpected exit 7'):
                b.execute(out, manifest, {}, 'failure', [sys.executable, '-c', "import sys; print('evidence'); sys.exit(7)"], out)
            saved = json.loads((out / 'manifest.json').read_text())
            self.assertEqual(saved['commands'][0]['exit'], 7)
            self.assertEqual((out / 'failure.stdout').read_text(), 'evidence\n')
            self.assertEqual(saved['files']['failure.stdout'], b.digest(out / 'failure.stdout'))

    def test_exact_ir_header_and_stage_gate(self):
        self.assertTrue(b.valid_ir(b'aipl-ir 1\nrest'))
        self.assertFalse(b.valid_ir(b'aipl-ir 10\n'))
        self.assertTrue(b.stage03_pass('Статус: **PASS**.', True))
        self.assertFalse(b.stage03_pass('Статус: **PASS**.', False))
        self.assertFalse(b.stage03_pass('Статус: **BLOCKED**. PASS', True))
        self.assertFalse(b.stage03_pass('Статус: **PASS**.\nСтатус: BLOCKED.', True))

if __name__ == '__main__': unittest.main()
