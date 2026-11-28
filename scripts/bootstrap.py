#!/usr/bin/env python3
"""Isolated Stage 04 bootstrap; fails closed on incomplete evidence."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def execute(out, manifest, env, label, command, cwd, extra=None, expected=0, timeout=1800):
    e = env.copy()
    if extra:
        e.update(extra)
    try:
        p = subprocess.run([str(x) for x in command], cwd=cwd, env=e,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    except subprocess.TimeoutExpired as exc:
        p = subprocess.CompletedProcess(command, -1, exc.stdout or b'', exc.stderr or b'')
    (out / (label + '.stdout')).write_bytes(p.stdout)
    (out / (label + '.stderr')).write_bytes(p.stderr)
    manifest['files'][label + '.stdout'] = digest(out / (label + '.stdout'))
    manifest['files'][label + '.stderr'] = digest(out / (label + '.stderr'))
    manifest['commands'].append({'label': label, 'argv': [str(x) for x in command], 'cwd': str(cwd), 'exit': p.returncode, 'timeout_seconds': timeout})
    (out / 'manifest.json').write_text(json.dumps(manifest, indent=2, sort_keys=True) + '\n')
    if p.returncode != expected:
        raise RuntimeError(label + ' unexpected exit ' + str(p.returncode))
    return p.stdout

def stage03_pass(report, ir_exists):
    statuses = re.findall(r'(?m)Статус:\s*(?:\*\*)?(PASS|BLOCKED|IN_PROGRESS)(?:\*\*)?(?=[.\s]|$)', report)
    return statuses == ['PASS'] and ir_exists and 'ir.aipl` в C1 отсутствует' not in report

def valid_ir(data):
    return data.split(b'\n', 1)[0] == b'aipl-ir 1'

def contract_checks(run, base, source, generations):
    """Check fixed verdicts with C0 independently and enforce each generation's build gate."""
    for case, requirement, verdict, expected in (
        ('proven', 'a + b', 'PROVEN', 0),
        ('violated', 'a - b', 'VIOLATED', 1),
        ('unknown', 'b + a', 'UNKNOWN', 1),
    ):
        for index, compiler in enumerate(generations):
            project = base / f'contract-{case}-c{index}'
            project.mkdir()
            (project / 'core.aipl').write_text('use calc\nmain:\n    print(calc.add(1, 2))\n')
            (project / 'calc.aipl').write_text('function add(a, b):\n    return a + b\n')
            (project / 'dependencies.aipl').write_text('')
            (project / 'requirements.aipl').write_text(f'require calc.add: result == {requirement}\n')
            for command in ('verify', 'build'):
                result = run(f'{base.name}-{case}-c{index}-{command}', [compiler, command, project], source, expected=expected)
                if verdict.encode() not in result:
                    raise RuntimeError(f'{case} missing {verdict} verdict in {command}')
                if expected and (project / 'build/app').exists():
                    raise RuntimeError(f'{case} created an executable')
    for index, compiler in enumerate(generations):
        project = base / f'invalid-c{index}'
        project.mkdir()
        (project / 'core.aipl').write_text('main:\n    int x = true\n')
        (project / 'dependencies.aipl').write_text('')
        (project / 'requirements.aipl').write_text('')
        run(f'{base.name}-invalid-c{index}-build', [compiler, 'build', project], source, expected=1)
        if (project / 'build/app').exists(): raise RuntimeError('invalid build created an executable')

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', required=True, help='new evidence directory')
    parser.add_argument('--timeout', type=int, default=1800, help='per-command timeout in seconds')
    args = parser.parse_args()
    if args.timeout <= 0: parser.error('timeout must be positive')
    out = Path(args.output).resolve()
    if out == ROOT or ROOT in out.parents:
        parser.error('output must be outside the source tree')
    out.mkdir(parents=True, exist_ok=False)
    env = {k: os.environ[k] for k in ('PATH', 'HOME', 'RUSTUP_HOME', 'CARGO_HOME', 'TMPDIR', 'SYSTEMROOT') if k in os.environ}
    env.update({'LC_ALL': 'C', 'TZ': 'UTC', 'CARGO_NET_OFFLINE': 'true'})
    manifest = {'platform': platform.platform(), 'environment': {k: env[k] for k in ('PATH', 'LC_ALL', 'TZ', 'CARGO_NET_OFFLINE') if k in env}, 'tool_paths': {k: shutil.which(k) for k in ('cargo', 'rustc', 'mkdir')}, 'build_parameters': ['cargo build --locked --offline --release', 'generated backend: rustc --edition=2021 --crate-name aipl_app -O --remap-path-prefix=<generated.rs>=aipl_generated.rs'], 'files': {}, 'commands': [], 'status': 'BLOCKED'}
    def save():
        (out / 'manifest.json').write_text(json.dumps(manifest, indent=2, sort_keys=True) + '\n')
    def run(label, command, cwd, extra=None, expected=0):
        return execute(out, manifest, env, label, command, cwd, extra, expected, args.timeout)
    try:
        report = (ROOT / 'reports/stage-03.md').read_text()
        if not stage03_pass(report, (ROOT / 'compiler/ir.aipl').is_file()):
            raise RuntimeError('Stage 03 PASS gate is not established')
        if 'AIPL_C1_BIN' not in (ROOT / 'tests/support/mod.rs').read_text():
            raise RuntimeError('corpus does not support explicit generation selection')
        for name in ('rustc', 'cargo', 'mkdir'):
            run(name + '-version', [name, '--version'] if name == 'mkdir' else [name, '--version', '--verbose'], ROOT)
        run('git-head', ['git', 'rev-parse', 'HEAD'], ROOT)
        run('git-status', ['git', 'status', '--short'], ROOT)
        snapshot = out / 'snapshot'
        snapshot.mkdir()
        for name in ('Cargo.toml', 'Cargo.lock', 'src', 'compiler', 'tests', 'examples', 'SPECIFICATION.md', 'IR.md'):
            item = ROOT / name
            if item.is_dir():
                shutil.copytree(item, snapshot / name, ignore=shutil.ignore_patterns('build', '__pycache__'))
            else:
                shutil.copy2(item, snapshot / name)
        for path in sorted(snapshot.rglob('*')):
            if path.is_file(): manifest['files'][str(path.relative_to(out))] = digest(path)
        save()
        for run_id in ('run1', 'run2'):
            base = out / run_id
            base.mkdir()
            source = base / 'source'
            shutil.copytree(snapshot, source)
            for path in sorted(source.rglob('*')):
                if path.is_file(): manifest['files'][str(path.relative_to(out))] = digest(path)
            save()
            run(run_id + '-cargo', ['cargo', 'build', '--locked', '--offline', '--release'], source)
            c0 = source / 'target/release/aiplc'
            manifest['files'][str(c0.relative_to(out))] = digest(c0)
            save()
            generations = [c0]
            for index in range(1, 4):
                project = base / ('project' + str(index))
                shutil.copytree(source / 'compiler', project)
                run(f'{run_id}-c{index}-build', [generations[-1], 'build', project], source)
                generations.append(project / 'build/app')
                manifest['files'][str(generations[-1].relative_to(out))] = digest(generations[-1])
                manifest['files'][str((project / 'build/generated.rs').relative_to(out))] = digest(project / 'build/generated.rs')
            irs = {}
            for index, compiler in enumerate(generations):
                if index >= 2:
                    ir = run(f'{run_id}-c{index}-ir', [compiler, 'ir', source / 'compiler'], source)
                    if not valid_ir(ir): raise RuntimeError('missing or unsupported IR version')
                    irs[index] = ir
                if index:
                    run(f'{run_id}-c{index}-corpus', ['cargo', 'test', '--locked', '--offline', '--test', 'c1corpus', '--test', 'c1verify', '--test', 'c1ir', '--test', 'c1cow'], source, {'AIPL_C1_BIN': str(compiler)})
            contract_checks(run, base, source, generations)
            if irs[2] != irs[3]: raise RuntimeError('C2/C3 IR differs')
            if (base / 'project2/build/generated.rs').read_bytes() != (base / 'project3/build/generated.rs').read_bytes(): raise RuntimeError('C2/C3 generated Rust differs')
            if generations[2].read_bytes() != generations[3].read_bytes(): raise RuntimeError('C2/C3 binary differs; investigate before PASS')
        # Cross-run comparison includes all relevant artifacts, not absolute paths.
        for rel in ('project2/build/generated.rs', 'project3/build/generated.rs', 'project2/build/app', 'project3/build/app'):
            if (out / 'run1' / rel).read_bytes() != (out / 'run2' / rel).read_bytes(): raise RuntimeError('clean runs differ: ' + rel)
        for i in (2, 3):
            if (out / f'run1-c{i}-ir.stdout').read_bytes() != (out / f'run2-c{i}-ir.stdout').read_bytes(): raise RuntimeError('clean IR runs differ')
        for log in out.glob('*.stdout'):
            manifest['files'][str(log.relative_to(out))] = digest(log)
        manifest['status'] = 'PASS'
    except (OSError, RuntimeError) as exc:
        manifest['error'] = str(exc)
        print('BLOCKED:', exc, file=sys.stderr)
        save()
        return 1
    save()
    return 0

if __name__ == '__main__':
    sys.exit(main())
