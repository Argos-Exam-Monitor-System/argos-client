"""Auditoria de segredos sintéticos do ensaio; nunca exporta valores nem caminhos pessoais."""
import os
from pathlib import Path
import time


def variants(values):
    result = set()
    for value in values:
        result.add(value)
        try:
            result.add(value.decode('ascii').encode('utf-16-le'))
        except UnicodeError:
            pass
    if not result or b'' in result:
        raise ValueError('Auditoria exige marcadores nao vazios')
    return tuple(result)


def stream_contains(stream, needles, chunk_size=1024*1024):
    overlap = max(map(len, needles)) - 1
    tail = b''
    while True:
        chunk = stream.read(chunk_size)
        if not chunk:
            return False
        data = tail + chunk
        if any(needle in data for needle in needles):
            return True
        tail = data[-overlap:] if overlap else b''


def audit_files(directory, needles):
    result = dict(files=0, empty_files=0, matches=0, unreadable=0, links=0)
    def onerror(_error):
        result['unreadable'] += 1
    for parent, dirs, files in os.walk(directory, followlinks=False, onerror=onerror):
        for name in list(dirs):
            path = Path(parent)/name
            if path.is_symlink() or path.is_junction():
                dirs.remove(name)
                result['links'] += 1
        for name in files:
            path = Path(parent)/name
            if path.is_symlink():
                result['links'] += 1
                continue
            try:
                # O lock Windows vazio não pode conter segredo e pode negar ReadFile.
                if path.stat().st_size == 0:
                    result['empty_files'] += 1
                    continue
                with path.open('rb') as stream:
                    result['matches'] += int(stream_contains(stream, needles))
                result['files'] += 1
            except OSError:
                result['unreadable'] += 1
    result['complete'] = not (result['unreadable'] or result['links'])
    return result


def audit_registry(needles, roots=None, timeout=30):
    import winreg
    if roots is None:
        roots = [
            (winreg.HKEY_CURRENT_USER, '', 0),
            (winreg.HKEY_LOCAL_MACHINE, r'SOFTWARE\Argos', winreg.KEY_WOW64_64KEY),
            (winreg.HKEY_LOCAL_MACHINE, r'SOFTWARE\Argos', winreg.KEY_WOW64_32KEY),
            (winreg.HKEY_LOCAL_MACHINE, r'SYSTEM\CurrentControlSet\Services\ArgosAgent', 0),
        ]
    result = dict(keys=0, values=0, matches=0, unreadable=0, missing_roots=0, bounded=False)
    deadline = time.monotonic() + timeout
    for hive, prefix, view in roots:
        pending = [prefix]
        while pending:
            if time.monotonic() >= deadline or result['keys'] >= 100_000:
                result['bounded'] = True
                break
            path = pending.pop()
            try:
                key = winreg.OpenKey(hive, path, 0, winreg.KEY_READ | view)
            except FileNotFoundError:
                if path == prefix:
                    result['missing_roots'] += 1
                else:
                    result['unreadable'] += 1
                continue
            except OSError:
                result['unreadable'] += 1
                continue
            with key:
                result['keys'] += 1
                try:
                    subkeys, values, _last_write = winreg.QueryInfoKey(key)
                    for index in range(values):
                        _name, value, _kind = winreg.EnumValue(key, index)
                        result['values'] += 1
                        data = value if isinstance(value, bytes) else str(value).encode('utf-16-le')
                        result['matches'] += int(any(needle in data for needle in needles))
                    for index in range(subkeys):
                        name = winreg.EnumKey(key, index)
                        pending.append(path+'\\'+name if path else name)
                except OSError:
                    result['unreadable'] += 1
    result['complete'] = not (result['unreadable'] or result['bounded'])
    return result
