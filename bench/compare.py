#!/usr/bin/env python3
"""Compare two local ferroflate source trees on a directory of independent files."""

import argparse
import csv
import hashlib
import itertools
import json
import math
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path
from statistics import median

ROOT = Path(__file__).resolve().parent
ORDERS = list(itertools.permutations(('base', 'candidate', 'control')))
MODES = ('fresh', 'reuse')


def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as src:
        for block in iter(lambda: src.read(1 << 20), b''):
            h.update(block)
    return h.hexdigest()


def identity(path):
    return {'sha256': digest(path), 'mtime_ns': path.stat().st_mtime_ns}


def matches(path, record):
    # Some transfer tools preserve only whole seconds. Keep the original nanosecond
    # timestamps for ordering checks and always require the exact content hash.
    recorded = record['mtime_ns']
    whole_seconds = recorded - recorded % 1_000_000_000
    return path.stat().st_mtime_ns in (recorded, whole_seconds) and digest(path) == record['sha256']


def save(path, obj):
    path.write_text(json.dumps(obj, indent=2, sort_keys=True) + '\n')


def snapshot(src, dst, main):
    # Include working edits, not target directories, local Cargo config or cached binaries.
    dst.mkdir()
    for name in ('Cargo.toml', 'README.md'):
        shutil.copyfile(src / name, dst / name)
    shutil.copytree(src / 'src', dst / 'src')
    driver = dst / 'bench/regression'
    driver.mkdir(parents=True)
    for name in ('Cargo.toml', 'Cargo.lock', main):
        (driver / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / 'regression' / name, driver / name)
    # A version bump in the path dependency must not silently update registry dependencies.
    version, = [line.split('=', 1)[1].strip() for line in (dst / 'Cargo.toml').read_text().splitlines()
                if line.startswith('version = ')]
    lock = driver / 'Cargo.lock'
    lines = lock.read_text().splitlines()
    lines[lines.index('name = "ferroflate"') + 1] = 'version = ' + version
    lock.write_text('\n'.join(lines) + '\n')
    files = {str(p.relative_to(dst)): digest(p) for p in sorted(dst.rglob('*')) if p.is_file()}
    return {'files': files, 'sha256': hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()}


def build(src, dst, run, command, decode):
    # Only one driver is copied, so that neither affects the other's build.
    probe = 'decoder-probe' if decode else 'encoder-probe'
    source = snapshot(src, dst, 'src/bin/decoder-probe.rs' if decode else 'src/main.rs')
    builds = {}
    driver = dst / 'bench/regression'
    env = dict(os.environ, CARGO_TARGET_DIR=str(dst / 'target'), CARGO_INCREMENTAL='0',
               RUSTC_WRAPPER='', RUSTC_WORKSPACE_WRAPPER='')
    for kind in ('time', 'memory'):
        args = ['cargo', 'build', '--release', '--locked']
        if kind == 'memory':
            args += ['--features', 'allocation-counter']
        started = time.time_ns()
        command(args, cwd=driver, env=env, timeout=180)
        binary = run / (dst.name + '-' + kind + ('.exe' if os.name == 'nt' else ''))
        shutil.copy(dst / 'target/release' / (probe + binary.suffix), binary)
        builds[kind] = dict(identity(binary), command=args, start_ns=started, file=binary.name)
    return {'source': source, 'builds': builds}


def read_rows(raw, count, memory, decode=False):
    columns = 4 + memory + (memory and decode)
    rows = {}
    for line in raw.splitlines():
        index, mode, *values = line.split('\t')
        key = int(index), mode
        numbers = tuple(map(int, values))
        if key in rows or len(numbers) != columns or min(numbers) < 0:
            raise ValueError(f'invalid probe row: {line}')
        if not memory and not numbers[-1]:
            raise ValueError('zero elapsed time; increase --reps')
        rows[key] = numbers
    if rows.keys() != set(itertools.product(range(count), MODES)):
        raise ValueError('incomplete or unexpected file/mode pairs')
    return rows


def check_wire(work, output, count, rows):
    for i in range(count):
        wire = (output / str(i)).read_bytes()
        decoder = zlib.decompressobj()
        data = (work / 'inputs' / str(i)).read_bytes()
        if (len(wire) != rows[i, 'fresh'][0] or rows[i, 'fresh'][:2] != rows[i, 'reuse'][:2]
                or decoder.decompress(wire, len(data) + 1) != data or not decoder.eof or decoder.unused_data):
            raise ValueError(f'bad zlib stream or inconsistent output for input {i}')


def check_decoded(work, output, count, rows):
    for i in range(count):
        data = (work / 'inputs' / str(i)).read_bytes()
        if (len(data) != rows[i, 'fresh'][0] or rows[i, 'fresh'][:2] != rows[i, 'reuse'][:2]
                or (output / str(i)).read_bytes() != data):
            raise ValueError(f'decoded output differs from input {i}')


def prepare_streams(work, files, level, raw):
    # Independent of both checkouts, and written once, so every probe reads the same bytes.
    wbits = -zlib.MAX_WBITS if raw else zlib.MAX_WBITS
    streams = work / 'streams'
    streams.mkdir()
    for i, item in enumerate(files):
        path = streams / str(i)
        data = (work / 'inputs' / str(i)).read_bytes()
        encoder = zlib.compressobj(level, zlib.DEFLATED, wbits)
        wire = encoder.compress(data) + encoder.flush()
        decoder = zlib.decompressobj(wbits)
        if decoder.decompress(wire) != data or not decoder.eof or decoder.unused_data:
            raise ValueError(f'Python zlib did not restore input {i}')
        path.write_bytes(wire)
        item['stream_bytes'] = path.stat().st_size
        item['stream_sha256'] = digest(path)


def cpu():
    if sys.platform == 'linux':
        for line in Path('/proc/cpuinfo').read_text().splitlines():
            if line.startswith('model name'):
                return line.partition(':')[2].strip()
    elif sys.platform == 'darwin':
        return subprocess.check_output(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True).strip()
    return platform.processor() or platform.machine()


def measure(args, run, work):
    deadline = time.monotonic() + args.timeout

    def command(cmd, timeout, **kwargs):
        left = deadline - time.monotonic()
        if left <= 0:
            raise TimeoutError('overall deadline exceeded')
        return subprocess.check_output(cmd, timeout=min(left, timeout), text=True, **kwargs)

    inputs = work / 'inputs'
    inputs.mkdir()
    files = []
    for src in sorted(args.corpus.iterdir()):
        if src.is_file() and not src.is_symlink():
            target = inputs / str(len(files))
            shutil.copyfile(src, target)
            files.append({'name': src.name, 'bytes': target.stat().st_size, 'sha256': digest(target)})
    if not files:
        raise ValueError('no regular files in corpus')
    if args.decode:
        prepare_streams(work, files, args.level, args.raw)
    prefix = []
    if sys.platform == 'linux' and 'BENCH_CPU' in os.environ:
        prefix = ['taskset', '-c', str(int(os.environ['BENCH_CPU']))]
    info = {
        'files': files, 'host': platform.platform(), 'cpu': cpu(), 'prefix': prefix,
        'python': platform.python_version(), 'zlib': zlib.ZLIB_RUNTIME_VERSION,
        'rustc': command(['rustc', '-vV'], 10), 'cargo': command(['cargo', '-V'], 10).strip(),
        'rustflags': os.environ.get('RUSTFLAGS', ''), 'driver': digest(Path(__file__)),
        'level': args.level, 'rounds': args.rounds, 'reps': args.reps, 'warmups': 1,
        'build_timeout': 180, 'process_timeout': 120, 'timeout': args.timeout, 'start_ns': time.time_ns(),
        'cache': 'empty target per tree; separate allocation build reuses release dependencies',
        'control': 'base', 'orders': [ORDERS[i % len(ORDERS)] for i in range(args.rounds)],
    }
    if args.decode:
        info['decode'] = {'format': 'raw' if args.raw else 'zlib', 'input_size': args.input_size,
                          'output_size': args.output_size, 'streams': 'Python zlib.compressobj',
                          'zlib_headers': zlib.ZLIB_VERSION}
    for key in ('base', 'candidate'):
        info[key] = build(getattr(args, key), work / key, run, command, args.decode)
        print(f'built {key}: {info[key]["source"]["sha256"]}', flush=True)
    save(run / 'environment.json', info)
    output = work / 'output'
    output.mkdir()
    records = []

    def sample(key, kind, label):
        build_info = info[key]['builds'][kind]
        settings = [info['decode'][k] for k in ('format', 'input_size', 'output_size')] if args.decode else [args.level]
        cmd = prefix + [str(run / build_info['file']), *map(str, [*settings, args.reps, len(files)])]
        start = time.time_ns()
        load = os.getloadavg()[0] if hasattr(os, 'getloadavg') else None
        path = run / (label + '.tsv')
        with path.open('w') as sample_file:
            subprocess.run(cmd, cwd=output, stdout=sample_file, check=True,
                           timeout=min(120, max(0, deadline - time.monotonic())))
        records.append(dict(identity(path), file=path.name, binary=build_info['file'],
                            start_ns=start, end_ns=time.time_ns(), load=load))
        raw = path.read_text()
        return read_rows(raw, len(files), kind == 'memory', args.decode)

    memory = {}
    for key in ('base', 'candidate'):
        memory[key] = sample(key, 'memory', key + '-memory')
        (check_decoded if args.decode else check_wire)(work, output, len(files), memory[key])
        for i in range(len(files)):
            (output / str(i)).unlink()
    for i, order in enumerate(info['orders']):
        for name in order:
            key = 'base' if name == 'control' else name
            rows = sample(key, 'time', f'{i}-{name}')
            for case, values in rows.items():
                if values[:2] != memory[key][case][:2]:
                    raise ValueError(f'{name}: output changed for {case}')
        print(f'{i + 1}/{args.rounds} {" ".join(order)}', flush=True)
    if any(digest(inputs / str(i)) != item['sha256'] for i, item in enumerate(files)):
        raise ValueError('input changed during run')
    if args.decode and any(digest(work / 'streams' / str(i)) != item['stream_sha256']
                           for i, item in enumerate(files)):
        raise ValueError('stream changed during run')
    save(run / 'completed.json', {'environment': digest(run / 'environment.json'), 'records': records})


def timing(base, candidate, control):
    # Require separation from both copies in a majority of matched rounds, beyond
    # the worst absolute log-ratio observed between the two identical binaries.
    noise = max(abs(math.log(c / b)) for b, c in zip(base, control))
    changes = [math.log(t / b) for b, t in zip(base, candidate)]
    checks = [math.log(t / c) for c, t in zip(control, candidate)]
    label = 'unclear'
    for sign, direction in ((1, 'slower'), (-1, 'faster')):
        if sum(min(sign * x, sign * y) > noise for x, y in zip(changes, checks)) > len(base) / 2:
            label = direction
    return math.expm1(median(changes)) * 100, math.expm1(noise) * 100, label


def regression(row):
    return row['timing'] == 'slower' or any(v > 0 for k, v in row.items() if k.startswith('delta_'))


def report(run):
    completed = json.loads((run / 'completed.json').read_text())
    if digest(run / 'environment.json') != completed['environment']:
        raise ValueError('environment record changed')
    info = json.loads((run / 'environment.json').read_text())
    files = info['files']
    decode = info.get('decode')
    records = {item['file']: item for item in completed['records']}
    if len(records) != 2 + 3 * info['rounds'] or len(records) != len(completed['records']):
        raise ValueError('incomplete or duplicate samples')
    for key in ('base', 'candidate'):
        for build_info in info[key]['builds'].values():
            if not matches(run / build_info['file'], build_info):
                raise ValueError('binary changed since measurement')

    def load(label, key, kind):
        path = run / (label + '.tsv')
        row = records[path.name]
        binary = info[key]['builds'][kind]
        if (not matches(path, row) or row['binary'] != binary['file']
                or row['start_ns'] < max(binary['start_ns'], binary['mtime_ns'])
                or row['end_ns'] < row['start_ns']):
            raise ValueError(f'wrong binary or stale sample: {label}')
        return read_rows(path.read_text(), len(files), kind == 'memory', bool(decode))

    mem = {k: load(k + '-memory', k, 'memory') for k in ('base', 'candidate')}
    times = {name: [load(f'{i}-{name}', 'base' if name == 'control' else name, 'time')
                    for i in range(info['rounds'])] for name in ORDERS[0]}
    # Decoded bytes always equal the original's, or the run has failed.
    size = ('inline', 5) if decode else ('bytes', 0)
    rows = []
    for index, item in enumerate(files):
        for mode in MODES:
            case = index, mode
            row = {'file': item['name'], 'mode': mode, 'input_bytes': item['bytes']}
            if decode:
                room = decode['output_size']
                row.update(input_bytes=item['stream_bytes'], output_bytes=item['bytes'],
                           call_input_bytes=decode['input_size'] or item['stream_bytes'],
                           call_output_bytes=room or item['bytes'], caller_buffer_bytes=item['bytes'] + room)
            base, candidate = mem['base'][case], mem['candidate'][case]
            for field, col in [size, ('allocs', 2), ('peak', 3), ('retained', 4)]:
                row['base_' + field] = base[col]
                row['candidate_' + field] = candidate[col]
                row['delta_' + field] = candidate[col] - base[col]
            if not decode:
                row['size_pct'] = 100 * row['delta_bytes'] / row['base_bytes']
            series = [[r[case][-1] / info['reps'] for r in times[key]] for key in ORDERS[0]]
            for key, values in zip(ORDERS[0], series):
                row[key + '_ns'] = median(values)
            row['time_pct'], row['noise_pct'], row['timing'] = timing(*series)
            if decode:
                row['shortest_sample_ns'] = min(r[case][-1] for runs in times.values() for r in runs)
            row['regression'] = regression(row)
            rows.append(row)
    with (run / 'comparison.tsv').open('w', newline='') as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]), delimiter='\t')
        writer.writeheader()
        writer.writerows(rows)
    summary = [f"Level {info['level']}, {len(files)} files, {info['rounds']} rounds. Positive deltas cost more.",
               f"Timing unclear: {sum(r['timing'] == 'unclear' for r in rows)}/{len(rows)} file/mode pairs."]
    sizes = [('larger (bytes)', 'delta_bytes', 1), ('smaller (bytes)', 'delta_bytes', -1)]
    if decode:
        feed, room = (f'{decode[k]} bytes' if decode[k] else 'whole' for k in ('input_size', 'output_size'))
        summary[0] = (f"Decoding {decode['format']} level {info['level']} streams from Python zlib {info['zlib']}, "
                      f"{len(files)} files, {info['rounds']} rounds. Input per call: {feed}. Output room per call: "
                      f"{room}. Positive deltas cost more.")
        short = sum(r['shortest_sample_ns'] < 1_000_000 for r in rows)
        if short:
            summary.append(f'Timed under 1 ms in some round: {short}/{len(rows)} pairs. Raise --reps for these.')
        summary += [f"Inflater object: {rows[0]['base_inline']} bytes before, {rows[0]['candidate_inline']} after.",
                    "Memory below is the inflater's heap, without that object or the caller's output buffer."]
        sizes = []
    # Sizes are identical for fresh and reused calls. List each file once.
    for label, column, sign in [*sizes,
                                ('slower (%)', 'time_pct', 1), ('faster (%)', 'time_pct', -1),
                                ('more allocations', 'delta_allocs', 1), ('fewer allocations', 'delta_allocs', -1),
                                ('higher peak (bytes)', 'delta_peak', 1), ('lower peak (bytes)', 'delta_peak', -1),
                                ('more retained (bytes)', 'delta_retained', 1),
                                *([('less retained (bytes)', 'delta_retained', -1)] if decode else [])]:
        selected = [r for r in rows if sign * r[column] > 0
                    and (column != 'delta_bytes' or r['mode'] == 'fresh')
                    and (column != 'time_pct' or r['timing'] != 'unclear')]
        worst = sorted(selected, key=lambda r: -sign * r[column])[:5]
        entries = []
        for r in worst:
            name = json.dumps(r['file'], ensure_ascii=False)
            if column != 'delta_bytes':
                name += '/' + r['mode']
            value = f'{r[column]:+.2f}' if column == 'time_pct' else f'{r[column]:+d}'
            entries.append(f'{name} {value}')
        summary.append(f'{label}: {len(selected)}' + ('; ' + ', '.join(entries) if entries else ''))
    text = '\n'.join(summary)
    (run / 'summary.txt').write_text(text + '\n')
    print(text)
    return any(r['regression'] for r in rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('base', type=Path)
    parser.add_argument('candidate', type=Path)
    parser.add_argument('corpus', type=Path)
    parser.add_argument('--decode', action='store_true', help='compare zlib decoding instead of encoding')
    parser.add_argument('--raw', action='store_true', help='with --decode, raw DEFLATE streams instead of zlib')
    parser.add_argument('--input-size', type=int, default=0, metavar='N',
                        help='with --decode, feed the stream in pieces of N bytes; 0 (default) offers it all at once')
    parser.add_argument('--output-size', type=int, default=0, metavar='N',
                        help='with --decode, output room per call in bytes; 0 (default) offers it all at once')
    parser.add_argument('--level', type=int, choices=range(11), default=6,
                        help='with --decode, the level Python zlib compresses the inputs at, up to 9')
    parser.add_argument('--rounds', type=int, default=6, help='a positive multiple of six')
    parser.add_argument('--reps', type=int, default=3)
    parser.add_argument('--timeout', type=int, default=900, help='overall deadline in seconds')
    parser.add_argument('--out', type=Path)
    parser.add_argument('--fail-on-regression', action='store_true')
    args = parser.parse_args()
    if min(args.reps, args.rounds, args.timeout) <= 0 or args.rounds % len(ORDERS):
        parser.error('positive counts required; --rounds must be a multiple of six')
    if min(args.input_size, args.output_size) < 0:
        parser.error('--input-size and --output-size cannot be negative')
    if (args.raw or args.input_size or args.output_size) and not args.decode:
        parser.error('--raw, --input-size and --output-size need --decode')
    if args.decode and args.level > 9:
        parser.error('Python zlib has no level above 9')
    run = (args.out or ROOT / 'results' / time.strftime('compare-%Y%m%dT%H%M%SZ', time.gmtime())).resolve()
    try:
        run.mkdir(parents=True)
        print(run, flush=True)
        with tempfile.TemporaryDirectory() as work:
            measure(args, run, Path(work))
        changed = report(run)
    except (OSError, subprocess.SubprocessError, ValueError, zlib.error) as error:
        print(f'comparison failed: {error}', file=sys.stderr)
        return 2
    return int(args.fail_on_regression and changed)


if __name__ == '__main__':
    sys.exit(main())
