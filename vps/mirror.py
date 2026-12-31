#!/usr/bin/env python3
"""Publish a verified, static Pepsa update mirror. No GitHub token required."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.request import urlopen

PUBLIC = 'b10c4eb61664ade24f0c533945ba7d1d2150dea5999e9b552a60c5b182567a74'
PAGES = 'https://whitesuns-eng.github.io/Luma-LAN/version.json'
ROOT = 'https://github.com/whitesuns-eng/Luma-LAN/releases/download/'

def read(url, limit):
    with urlopen(url, timeout=90) as response:
        data = response.read(limit + 1)
    if len(data) > limit:
        raise ValueError('Asset exceeds size limit')
    return data

def sync(out):
    try:
        manifest = json.loads(read(PAGES, 65536))
    except (OSError, ValueError):
        manifest = json.loads(read(PAGES.replace('/Luma-LAN/', '/Pepsa/'), 65536))
    tag = manifest['tag_name']
    if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', tag) or manifest['draft'] or manifest['prerelease']:
        raise ValueError('Not a stable release')
    name = f'LumaLAN-{tag[1:]}-windows-x64.exe'
    asset, = manifest['assets']
    url = ROOT + tag + '/' + name
    if asset['browser_download_url'] == url.replace('/Luma-LAN/', '/Pepsa/'):
        url = asset['browser_download_url']
    if asset['name'] != name or asset['browser_download_url'] != url or asset['state'] != 'uploaded':
        raise ValueError('Invalid asset reference')
    out.mkdir(parents=True, exist_ok=True)
    pointer = out / 'version.json'
    reuse = False
    if pointer.exists():
        previous = json.loads(pointer.read_bytes())['tag_name']
        if tuple(map(int, previous[1:].split('.'))) > tuple(map(int, tag[1:].split('.'))):
            raise ValueError('Refusing to downgrade the mirror')
        reuse = previous == tag and (out/name).is_file() and (out/(name+'.sig')).is_file()
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        path = Path(tmp)
        payload = (out/name).read_bytes() if reuse else read(url, 80*1024*1024)
        if reuse and 'sha256:'+hashlib.sha256(payload).hexdigest() != asset['digest']:
            payload = read(url, 80*1024*1024)
        digest = 'sha256:'+hashlib.sha256(payload).hexdigest()
        if len(payload) != asset['size'] or digest != asset['digest']:
            raise ValueError('Size or digest mismatch')
        (path/name).write_bytes(payload)
        sig = name + '.sig'
        (path/sig).write_bytes(read(url+'.sig', 64))
        (path/'key.der').write_bytes(bytes.fromhex('302a300506032b6570032100'+PUBLIC))
        (path/'message').write_bytes((name+'\n'+digest).encode())
        subprocess.run(['openssl','pkeyutl','-verify','-pubin','-inkey','key.der','-keyform','DER',
                        '-rawin','-in','message','-sigfile',sig],cwd=path,check=True)
        (path/'version.json').write_text(json.dumps(manifest),encoding='utf-8')
        for f in (name,sig,'version.json'):
            (path/f).chmod(0o644)
            os.replace(path/f,out/f)
        print('Published', name, digest)

if __name__ == '__main__':
    sync(Path(sys.argv[1]).resolve())
