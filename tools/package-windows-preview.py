"""Bundle a Windows preview with a launcher that preserves the active workspace."""
import argparse
from hashlib import sha256
from pathlib import Path
import shutil

p = argparse.ArgumentParser()
p.add_argument('executable', type=Path)
p.add_argument('output', type=Path)
args = p.parse_args()
with args.executable.open('rb') as f:
    if f.read(2) != b'MZ':
        p.error("Expected a Windows executable")
    f.seek(0)
    digest = sha256()
    for block in iter(lambda:f.read(1024*1024),b''):
        digest.update(block)
template = Path(__file__).with_name('windows-preview-launcher.ps1.in')
script = ';'.join(template.read_text(encoding='ascii').splitlines()).replace('#SHA256#',digest.hexdigest().upper())
if '"' in script or len(script)>7000:
    p.error("Unexpected CMD syntax or launcher length")
args.output.mkdir(parents=True,exist_ok=False)
shutil.copyfile(args.executable,args.output/'spindle.exe')
with (args.output/'Open my workspace.cmd').open('x',encoding='ascii',newline='\r\n') as file:
    file.write('@echo off\nsetlocal\n')
    file.write('set "PSModulePath=%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\Modules"\n')
    file.write('set "SPINDLE_PREVIEW_HOME=%~dp0"\n')
    file.write(f'powershell.exe -NoProfile -Command "{script}"\nif errorlevel 1 pause\n')
