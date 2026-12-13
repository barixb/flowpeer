"""Exercise the exact setup in isolated portable mode, preserving test user data."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--setup', type=Path, required=True)
    parser.add_argument('--stage', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--upgrade-from', type=Path, help='Previous BurstPeer setup to qualify the rename upgrade')
    args = parser.parse_args()
    setup, stage, output = args.setup.resolve(), args.stage.resolve(), args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    installed = output / 'installed'
    installed.mkdir()
    sentinels = [installed / 'BurstPeer-profile/keep-user-state.txt', installed / 'downloads/keep-content.txt']
    for path in sentinels:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b'Original synthetic user data: preserve on upgrade and uninstall.\n')
    sentinel_hashes = {str(path): sha(path) for path in sentinels}
    manifest = json.loads((stage / 'manifest.json').read_text(encoding='utf-8'))
    desktop_name=manifest.get('desktop_executable','BurstPeer.exe')
    cli_name=manifest.get('cli_executable','burstpeer-cli.exe')
    report = {'setup': str(setup), 'setup_sha256': sha(setup),
              'mode': '/PORTABLE=1; same setup and payload, no shell shortcuts/uninstall registry entry',
              'system_integration': 'NOT_RUN: Start menu, optional desktop shortcut, default user directory and Add/Remove Programs require normal installation',
              'tests': []}
    def run(argv, timeout=90, env=None):
        result = subprocess.run(list(map(str, argv)), capture_output=True, timeout=timeout,
                                env=env, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        if result.returncode:
            raise RuntimeError(f'{Path(str(argv[0])).name} exited {result.returncode}: {result.stderr.decode(errors="replace")}')
        return result.stdout.decode('utf-8')
    def verify_files():
        for name, metadata in manifest['files'].items():
            path = installed / name
            assert path.is_file() and path.stat().st_size == metadata['bytes'] and sha(path) == metadata['sha256'], f'Installed payload mismatch: {name}'
        assert sha(installed / 'manifest.json') == sha(stage / 'manifest.json')
        for path in sentinels:
            assert sha(path) == sentinel_hashes[str(path)], f'User data changed: {path.name}'
    try:
        if desktop_name == 'flowpeer.exe':
            fresh = output / 'fresh-portable'
            user_dir = output / 'fresh-user-appdata'
            user_dir.mkdir()
            clean_env = dict(os.environ, LOCALAPPDATA=str(user_dir))
            run([setup, '/SP-', '/PORTABLE=1', '/VERYSILENT', '/SUPPRESSMSGBOXES',
                 '/NORESTART', '/NOICONS', '/LANG=english', f'/DIR={fresh}',
                 f'/LOG={output / "fresh-install.log"}'], env=clean_env)
            run([fresh / desktop_name, '--initialize-language'], env=clean_env)
            portable_state = fresh / 'flowpeer-profile' / 'state'
            assert portable_state.is_dir() and any(portable_state.iterdir())
            assert not (user_dir / 'flowpeer').exists()
            assert not (user_dir / 'BurstPeer').exists()
            run([fresh / 'unins000.exe', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'], env=clean_env)
            assert portable_state.is_dir() and any(portable_state.iterdir())
            report['tests'].append({'name': 'fresh_portable_profile_is_local_and_preserved', 'status': 'PASS'})
        if args.upgrade_from:
            run([args.upgrade_from.resolve(), '/SP-', '/PORTABLE=1', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS',
                 f'/DIR={installed}', f'/LOG={output / "legacy-install.log"}'])
            legacy_profile=installed / 'BurstPeer-profile'
            run([installed / 'burstpeer-cli.exe', '--profile', legacy_profile, '--isolated', 'set', 'ui.theme', 'dark'])
            run([installed / 'burstpeer-cli.exe', '--profile', legacy_profile, '--isolated', 'set', 'colors.error', '#13579B'])
            report['upgrade_from_sha256']=sha(args.upgrade_from.resolve())
        language_profile = output / 'language-profile'
        for operation, setup_language, expected in (
                ('install', 'english', 'en'), ('upgrade_same_version', 'italian', 'it')):
            run([setup, '/SP-', '/PORTABLE=1', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS',
                 f'/LANG={setup_language}', f'/DIR={installed}', f'/LOG={output / (operation + ".log")}'])
            verify_files()
            if args.upgrade_from and operation=='install':
                for obsolete in ['BurstPeer.exe','burstpeer-cli.exe','BurstPeer.ico']:
                    assert not (installed / obsolete).exists(), f'Old branded payload survived: {obsolete}'
                run([installed / desktop_name, '--initialize-language'])
                settings=json.loads(run([installed / cli_name, '--profile', installed / 'BurstPeer-profile', '--isolated', 'settings']))
                assert settings['values']['ui.theme']['requested']=='dark'
                assert settings['values']['colors.error']['requested']=='#13579B'
                assert settings['values']['ui.language']['requested']==expected
                assert not (installed / 'flowpeer-profile').exists(), 'Upgrade silently created a new empty profile'
                report['tests'].append({'name':'burstpeer_to_flowpeer_upgrade_reuses_profile','status':'PASS','legacy_executables_removed':True,'existing_settings_preserved':True})
            assert (installed / 'unins000.exe').is_file(), 'No uninstaller created'
            report['tests'].append({'name': operation, 'status': 'PASS', 'verified_files': len(manifest['files']) + 1,
                                    'test_profile_and_downloads_preserved': True})
            marker = (installed / 'setup-language.txt').read_text(encoding='utf-8-sig')
            assert marker.startswith(expected + '|'), f'Wrong setup language marker: {marker}'
            run([installed / desktop_name, '--profile', language_profile, '--initialize-language'])
            settings = json.loads(run([installed / cli_name, '--profile', language_profile, '--isolated', 'settings']))
            assert settings['values']['ui.language']['requested'] == expected
            changed = 'it' if expected == 'en' else 'en'
            run([installed / cli_name, '--profile', language_profile, '--isolated', 'set', 'ui.language', changed])
            run([installed / desktop_name, '--profile', language_profile, '--initialize-language'])
            settings = json.loads(run([installed / cli_name, '--profile', language_profile, '--isolated', 'settings']))
            assert settings['values']['ui.language']['requested'] == changed, 'Setup marker overwrote later language preference'
            report['tests'].append({'name': f'setup_language_{setup_language}', 'status': 'PASS',
                                    'app_language': expected, 'later_user_change_preserved': True})
        cli = installed / cli_name
        profile = output / 'smoke-profile'
        run([cli, '--profile', profile, '--isolated', 'set', 'ui.language', 'en'])
        run([cli, '--profile', profile, '--isolated', 'set', 'ui.theme', 'dark'])
        settings = json.loads(run([cli, '--profile', profile, '--isolated', 'settings']))
        assert settings['values']['ui.language']['requested'] == 'en'
        assert settings['values']['ui.theme']['requested'] == 'dark'
        catalog = json.loads(run([cli, '--profile', profile, '--isolated', 'list']))
        assert catalog['torrents'] == []
        run([installed / desktop_name, '--help'])
        report['tests'].append({'name': 'installed_cli_and_desktop_help', 'status': 'PASS', 'gui_window_opened': False})
        run([installed / 'unins000.exe', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', f'/LOG={output / "uninstall.log"}'])
        assert not (installed / desktop_name).exists(), 'Desktop survived uninstall'
        assert not cli.exists(), 'CLI survived uninstall'
        assert not (installed / 'setup-language.txt').exists(), 'Setup language marker survived uninstall'
        for name in manifest['files']:
            assert not (installed / name).exists(), f'Installed file survived uninstall: {name}'
        for path in sentinels:
            assert sha(path) == sentinel_hashes[str(path)], f'Uninstaller touched user data: {path.name}'
        report['tests'].append({'name': 'uninstall_preserves_test_profile_and_downloads', 'status': 'PASS'})
        report['status'] = 'PASS'
    except Exception as error:
        report['status'] = 'FAIL'
        report['error'] = f'{type(error).__name__}: {error}'
    (output / 'installer-lifecycle.json').write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(report, indent=2))
    return 0 if report['status'] == 'PASS' else 1

if __name__ == '__main__':
    raise SystemExit(main())
