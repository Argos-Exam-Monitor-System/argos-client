"""Canários comprovam que o auditor encontra vazamentos sem usar chaves reais."""
import io
import os
from pathlib import Path
import secrets
import tempfile
import unittest

from secret_audit import audit_files, audit_registry, stream_contains, variants


class SecretAuditTests(unittest.TestCase):
    def test_binary_marker_across_chunk_boundary(self):
        marker = b'T24-synthetic-marker'
        self.assertTrue(stream_contains(io.BytesIO(b'x'*7+marker+b'y'*20), (marker,), 8))
        self.assertFalse(stream_contains(io.BytesIO(b'x'*50), (marker,), 8))

    def test_files_include_nested_temp_and_utf16(self):
        marker = b'T24-public-canary'
        with tempfile.TemporaryDirectory(prefix='argos-t24-audit-') as folder:
            root = Path(folder)
            (root/'temp').mkdir()
            (root/'temp/canary.txt').write_bytes(marker.decode().encode('utf-16-le'))
            (root/'empty.lock').touch()
            result = audit_files(root, variants([marker]))
            self.assertTrue(result['complete'])
            self.assertEqual(result['matches'], 1)
            self.assertEqual(result['empty_files'], 1)

    @unittest.skipUnless(os.name == 'nt', 'Registro exige Windows')
    def test_registry_canary_is_found_and_removed(self):
        import winreg
        path = r'Software\ArgosT24Audit' + chr(92) + secrets.token_hex(12)
        marker = b'T24-public-registry-canary'
        try:
            with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, path) as key:
                winreg.SetValueEx(key, 'canary', 0, winreg.REG_SZ, marker.decode())
                winreg.SetValueEx(key, 'binary', 0, winreg.REG_BINARY, marker)
            result = audit_registry(variants([marker]), [(winreg.HKEY_CURRENT_USER,path,0)])
            self.assertTrue(result['complete'])
            self.assertEqual(result['matches'], 2)
        finally:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER,path)


if __name__ == '__main__':
    unittest.main()
