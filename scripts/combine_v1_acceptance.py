"""Combine complementary local tests for the exact same binary; preserve raw reports."""
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASE = ROOT / 'research/v1-acceptance'
sources = [BASE / 'user-run-2026-12-08/report.json', BASE / 'user-resume-2026-12-08/report.json']
reports = [json.loads(p.read_text(encoding='utf-8')) for p in sources]
first, recovery = reports
assert first['binary_sha256'] == recovery['binary_sha256']
assert first['fixture'] == recovery['fixture']
assert first['independent_peer_source_sha256'] == recovery['independent_peer_source_sha256']
assert hashlib.sha256(Path(first['binary']).read_bytes()).hexdigest() == first['binary_sha256']
assert recovery['status'] == 'PASS' and recovery['suite'] == 'restart-only'
assert [(t['name'], t['error']) for t in first['tests'] if t['status'] == 'FAIL'] == [
    ('complete_download_restart', 'AssertionError: (2031616, 0, 0)')]
assert not any(t['status'] == 'BLOCKED' for t in first['tests'])
tests = [dict(t, source=0) for t in first['tests'] if t['status'] == 'PASS']
tests += [dict(t, source=1) for t in recovery['tests']]
required = {'download_stop_new_process_resume', 'upload_to_independent_python_peer',
            'upload_payload_limit_524288', 'upload_payload_limit_1048576',
            'download_payload_limit_524288', 'download_payload_limit_1048576',
            'upload_two_rates_distinguishable', 'download_two_rates_distinguishable'}
assert {t['name'] for t in tests} == required and all(t['status'] == 'PASS' for t in tests)
report = {'status': 'PASS', 'scope': 'Combined synthetic localhost V1 acceptance; not full A00 or visual GUI qualification',
          'binary_sha256': first['binary_sha256'], 'tests': tests,
          'sources': [{'path': p.relative_to(ROOT).as_posix(), 'sha256': hashlib.sha256(p.read_bytes()).hexdigest(),
                       'original_status': r['status']} for p, r in zip(sources, reports)],
          'superseded_assertion': 'Historical complete_download_restart FAIL preserved. It compared RAM counters '
              'across processes. Corrected restart-only test independently hashes saved pieces and measures remaining wire bytes.',
          'gui_visual_test': 'NOT_RUN', 'public_swarm_interoperability': 'NOT_QUALIFIED'}
output = BASE / 'combined-local-v1-2026-12-08.json'
with output.open('x', encoding='utf-8') as file:
    json.dump(report, file, indent=2)
    file.write('\n')
print(json.dumps({'status': report['status'], 'tests': len(tests), 'output': str(output)}))
