import contextlib
import io
import os
import tempfile
import unittest
import zlib
from pathlib import Path

from compare import (
    ORDERS,
    check_decoded,
    check_wire,
    digest,
    identity,
    matches,
    prepare_streams,
    read_rows,
    regression,
    report,
    save,
    timing,
)


class CompareTests(unittest.TestCase):
    def test_both_baselines_must_agree(self):
        base = [100] * 6
        control = [101, 99, 102, 99, 96, 101]
        self.assertEqual(timing(base, [103] * 6, control)[2], 'unclear')
        self.assertEqual(timing(base, [105] * 3 + [99] * 3, control)[2], 'unclear')
        self.assertEqual(timing(base, [90] * 5 + [300], control)[2], 'faster')
        self.assertEqual(timing(base, [110] * 5 + [60], control)[2], 'slower')
        self.assertEqual(timing(base, control, control)[2], 'unclear')

    def test_missing_duplicate_and_zero_time(self):
        first = '0\tfresh\t10\t1\t200\t150\n'
        second = '0\treuse\t10\t1\t200\t140\n'
        for raw in (first, first + second + first, first + second.replace('140', '0')):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                read_rows(raw, 1, False)

    def test_receipt_transferred_with_second_resolution(self):
        with tempfile.TemporaryDirectory() as tmp:
            sample = Path(tmp) / 'sample'
            sample.write_bytes(b'original')
            sec = 1_700_000_000_000_000_000
            os.utime(sample, ns=(sec, sec + 123456789))
            record = identity(sample)
            os.utime(sample, ns=(sec, sec))
            self.assertTrue(matches(sample, record))
            os.utime(sample, ns=(sec, sec - 1_000_000_000))
            self.assertFalse(matches(sample, record))
            sample.write_bytes(b'modified')
            os.utime(sample, ns=(sec, sec))
            self.assertFalse(matches(sample, record))

    def test_smaller_output_does_not_mask_higher_memory(self):
        row = {'timing': 'faster', 'delta_bytes': -2, 'delta_allocs': 0,
               'delta_peak': 0, 'delta_retained': 0}
        self.assertFalse(regression(row))
        for key in ('delta_allocs', 'delta_peak', 'delta_retained'):
            self.assertTrue(regression({**row, key: 1}))

    def test_trailing_truncated_and_wrong_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'inputs').mkdir()
            (root / 'inputs/0').write_bytes(b'data')
            good = zlib.compress(b'data')
            for wire in (good + b'x', good[:-1], zlib.compress(b'date')):
                (root / '0').write_bytes(wire)
                sizes = {(0, mode): (len(wire), 1) for mode in ('fresh', 'reuse')}
                with self.subTest(wire=wire), self.assertRaises(ValueError):
                    check_wire(root, root, 1, sizes)

    def test_wrong_or_misreported_decoded_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'inputs').mkdir()
            for i, data in enumerate((b'', b'data')):
                (root / 'inputs' / str(i)).write_bytes(data)
                (root / str(i)).write_bytes(data)
            rows = {(i, mode): (size, 1) for i, size in enumerate((0, 4)) for mode in ('fresh', 'reuse')}
            check_decoded(root, root, 2, rows)
            for change in ({(1, 'fresh'): (3, 1)}, {(1, 'reuse'): (4, 2)}):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    check_decoded(root, root, 2, {**rows, **change})
            for wrong in (b'date', b'dat', b'data '):
                (root / '1').write_bytes(wrong)
                with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                    check_decoded(root, root, 2, rows)

    def test_decode_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            (run / 'inputs').mkdir()
            files = []
            for i, data in enumerate((b'', b'data')):
                (run / 'inputs' / str(i)).write_bytes(data)
                files.append({'name': f'f{i}', 'bytes': len(data)})
            prepare_streams(run, files, 9, True)
            info = {'files': files, 'level': 9, 'rounds': 6, 'reps': 2, 'zlib': 'test',
                    'decode': {'format': 'raw', 'input_size': 0, 'output_size': 1}}
            for key in ('base', 'candidate'):
                info[key] = {'builds': {}}
                for kind in ('time', 'memory'):
                    binary = run / f'{key}-{kind}'
                    binary.write_bytes(b'')
                    info[key]['builds'][kind] = dict(identity(binary), file=binary.name, start_ns=0)
            records = []

            def sample(label, key, kind, values):
                path = run / (label + '.tsv')
                path.write_text(''.join(f'{i}\t{mode}\t{item["bytes"]}\t1\t{values}\n'
                                        for i, item in enumerate(files) for mode in ('fresh', 'reuse')))
                now = path.stat().st_mtime_ns
                records.append(dict(identity(path), file=path.name, binary=f'{key}-{kind}', start_ns=now, end_ns=now))

            sample('base-memory', 'base', 'memory', '2\t100\t90\t40')
            sample('candidate-memory', 'candidate', 'memory', '2\t100\t80\t48')
            for i in range(6):
                for name in ORDERS[0]:
                    sample(f'{i}-{name}', 'base' if name == 'control' else name, 'time', '9\t200')
            save(run / 'environment.json', info)
            save(run / 'completed.json', {'environment': digest(run / 'environment.json'), 'records': records})
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertTrue(report(run))
            header, *lines = (run / 'comparison.tsv').read_text().splitlines()
            row = dict(zip(header.split('\t'), lines[-1].split('\t')))
            self.assertEqual(len(lines), 4)
            self.assertEqual((row['input_bytes'], row['output_bytes'], row['call_output_bytes'],
                              row['caller_buffer_bytes']), (str(files[1]['stream_bytes']), '4', '1', '5'))
            self.assertEqual((row['delta_inline'], row['delta_retained'], row['base_ns']), ('8', '-10', '100.0'))
            self.assertIn('Timed under 1 ms in some round: 4/4', (run / 'summary.txt').read_text())
            self.assertEqual((run / 'streams/0').read_bytes(), b'\x03\0')
            self.assertEqual(zlib.decompress((run / 'streams/1').read_bytes(), -15), b'data')


if __name__ == '__main__':
    unittest.main()
