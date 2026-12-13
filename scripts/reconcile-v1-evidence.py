"""Read-only reconciliation of a historical acceptance failure with its raw logs.

Does not rewrite the original report or convert its failed assertion to PASS.
"""
import argparse
import hashlib
import json
from pathlib import Path


def reconcile(directory):
    report_path = directory / 'report.json'
    report = json.loads(report_path.read_text(encoding='utf-8'))
    snapshots = []
    for command in report['commands']:
        if command['argv'][-2:] != ['run', '8']:
            continue
        if not any('restart' in arg for arg in command['argv']):
            continue
        for line in (directory / command['log']).read_text(encoding='utf-8').splitlines():
            try:
                value = json.loads(line)
            except json.JSONDecodeError:
                continue
            if value.get('torrents'):
                snapshots.append(value['torrents'][0])
    if not snapshots:
        raise ValueError('No restart run snapshots found')
    payload = directory / 'restart/payload/payload.bin'
    digest = hashlib.sha256(payload.read_bytes()).hexdigest()
    final = snapshots[-1]
    return {
        'source_report': str(report_path.resolve()),
        'source_report_sha256': hashlib.sha256(report_path.read_bytes()).hexdigest(),
        'source_status_preserved': report['status'],
        'binary_sha256': report['binary_sha256'],
        'original_results': [{k: t[k] for k in ('name', 'status', 'error') if k in t}
                             for t in report['tests']],
        'restart_final_verified_bytes': final['verified_bytes'],
        'restart_session_downloaded_bytes': final['downloaded_bytes'],
        'restart_final_activity': final['activity'],
        'payload_sha256': digest,
        'payload_hash_matches': digest == report['fixture']['payload_sha256'],
        'interpretation': 'Historical counter assertion failed. Final file and log show completion; '
                          'a fresh corrected recovery test must independently measure saved pieces '
                          'and remaining wire bytes before that case is marked PASS.',
    }


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    evidence = reconcile(args.directory)
    with args.output.open('x', encoding='utf-8') as file:
        json.dump(evidence, file, indent=2)
        file.write('\n')
    print(json.dumps(evidence, indent=2))
