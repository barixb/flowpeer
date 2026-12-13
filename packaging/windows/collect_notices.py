"""Collect actual local package notices without claiming a complete licensing audit."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--metadata',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--rust-sysroot',type=Path,required=True)
    parser.add_argument('--llvm-root',type=Path,required=True)
    args=parser.parse_args()
    args.output.mkdir(parents=True,exist_ok=False)
    metadata=json.loads(args.metadata.read_text(encoding='utf-8-sig'))
    packages={p['id']:p for p in metadata['packages']}
    nodes={n['id']:n for n in metadata['resolve']['nodes']}
    pending=[p['id'] for p in packages.values() if p['name'] in ('burstpeer-cli','burstpeer-launcher')]
    selected=set()
    while pending:
        value=pending.pop()
        if value in selected:continue
        selected.add(value)
        pending.extend(nodes.get(value,{}).get('dependencies',[]))
    inventory=[]
    for package_id in sorted(selected):
        package=packages[package_id]
        if package['name'].startswith('burstpeer-'):continue
        base=Path(package['manifest_path']).parent.resolve()
        destination=args.output/(package['name']+'-'+package['version'])
        records=[]
        for path in base.rglob('*'):
            if not path.is_file() or not path.resolve().is_relative_to(base):continue
            name=path.name.upper()
            explicit=package.get('license_file') and path.resolve()==(base/package['license_file']).resolve()
            font_text=('font' in str(path.relative_to(base)).lower() and path.suffix.lower() in ('.txt','.md'))
            if not (explicit or font_text or name.startswith(('LICENSE','LICENCE','COPYING','NOTICE','COPYRIGHT'))):continue
            relative=path.relative_to(base)
            target=destination/relative
            target.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(path,target)
            records.append({'path':str(relative).replace('\\','/'),'sha256':hashlib.sha256(path.read_bytes()).hexdigest()})
        inventory.append({'name':package['name'],'version':package['version'],'declared_license':package.get('license'),'source':package.get('source'),'notices':records})
    extra=[(args.llvm_root/'LICENSE.TXT',Path('llvm-mingw')/'LICENSE.TXT'),
           (args.rust_sysroot/'share/doc/rust/COPYRIGHT.html',Path('rust')/'COPYRIGHT.html'),
           (args.rust_sysroot/'share/doc/rust/COPYRIGHT-library.html',Path('rust')/'COPYRIGHT-library.html'),
           (args.rust_sysroot/'share/doc/cargo/LICENSE-MIT',Path('rust')/'LICENSE-MIT'),
           (args.rust_sysroot/'share/doc/cargo/LICENSE-APACHE',Path('rust')/'LICENSE-APACHE')]
    missing=[]
    for source,relative in extra:
        if not source.is_file():missing.append(str(relative));continue
        target=args.output/relative;target.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(source,target)
    document={'scope':'Cargo-resolved Windows gnullvm dependency closure of CLI and launcher, including build tools; package declarations and collected texts, not a legal clearance or exact binary SBOM.', 'packages':inventory,'missing_additional_notices':missing,'application_license':'Proprietary distribution intended; final EULA/rights review pending. Third-party notices retained.'}
    (args.output/'INVENTORY.json').write_text(json.dumps(document,indent=2,ensure_ascii=False),encoding='utf-8')
    (args.output/'README.txt').write_text('Third-party notices collected from the actual local Cargo package sources and installed Rust/LLVM toolchains. This may include notices for build tools and vendored components not linked into the executable. Final distribution audit remains open. No open-source licence has been granted to the BurstPeer application.\n',encoding='utf-8')
    print(json.dumps({'packages':len(inventory),'notice_files':sum(len(p['notices']) for p in inventory),'missing_additional_notices':missing}))

if __name__=='__main__':main()
