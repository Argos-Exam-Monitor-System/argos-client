"""Executor T16 isolado. Requer Docker, Python 3 e cryptography.

Usa a base da infra e o overlay existente de evidências somente em leitura.
Nunca lê .env, altera outro checkout ou remove volumes. Nenhuma coleta real.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec

ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--infra-root', type=Path, default=ROOT.parent)
    args = parser.parse_args()
    infra = args.infra_root.resolve()
    evidence = infra / 'argos-evidence'
    vector = (infra / 'docs/project/contratos/vetor-hmac.json').read_bytes()
    client_vector = (ROOT / 'docs/vetor-hmac.json').read_bytes()
    java_vector = subprocess.check_output(['git', '-C', str(infra/'argos-backend'), 'show', 'HEAD:docs/vetor-hmac.json'])
    if vector != client_vector or vector != java_vector:
        raise SystemExit('Vetor difere do original normativo ou do blob Git do backend.')
    project = 'argos-t16-' + secrets.token_hex(4)
    output = ROOT / 'target' / project
    assets = output / 'assets'
    assets.mkdir(parents=True)
    env = os.environ.copy()
    env.pop('COMPOSE_FILE', None)
    env.pop('COMPOSE_PROFILES', None)
    for line in (infra / '.env.example').read_text(encoding='utf-8').splitlines():
        if line.strip() and not line.lstrip().startswith('#') and '=' in line:
            key, value = line.split('=', 1)
            env[key] = value
    for key in list(env):
        if key in {'ARGOS_DEV_PASSWORD', 'RABBITMQ_DEFAULT_PASS'} or (
            key.startswith(('POSTGRES_', 'KEYCLOAK_', 'RABBITMQ_', 'MINIO_'))
            and (key.endswith('PASSWORD') or key.endswith('SECRET_KEY'))
        ):
            env[key] = secrets.token_urlsafe(24)
    env.update(T22_INFRA_ROOT=infra.as_posix(), T22_EVIDENCE_ROOT=evidence.as_posix(),
               T22_ASSETS=assets.as_posix(), T16_CLIENT_ROOT=ROOT.as_posix())
    env['T22_SIGNING_KEY'] = ec.generate_private_key(ec.SECP256R1()).private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()).decode()
    for source, target in [('postgres/init-keycloak-db.sh','init-keycloak-db.sh'),
                           ('rabbitmq/provision.sh','rabbitmq-provision.sh'),
                           ('minio/provision.sh','minio-provision.sh')]:
        (assets/target).write_bytes((infra/source).read_bytes().replace(b'\r\n',b'\n'))
    command = ['docker','compose','--project-name',project,'--project-directory',str(infra),
               '--env-file',str(infra/'.env.example'),'-f',str(infra/'compose.yaml'),
               '-f',str(evidence/'tests/compose.integration.yaml'),'-f',str(ROOT/'tests/t16/compose.contract.yaml')]

    def compose(*arguments, capture=False, check=True):
        return subprocess.run(command+list(arguments), env=env, check=check, text=True,
                              encoding='utf-8', errors='replace', capture_output=capture)

    print(json.dumps({'project':project,'status':'STARTED', 'vector_sha256':hashlib.sha256(vector).hexdigest()}),flush=True)
    try:
        compose('config','--quiet')
        compose('build','contract-runner','api','evidence','dashboard','minio','minio-init','rabbitmq-init')
        compose('up','-d','postgres','rabbitmq','rabbitmq-init','minio','minio-init','keycloak','api','evidence','dashboard','proxy')
        result=compose('run','--rm','--no-deps','-T','contract-runner',capture=True,check=False)
        rows=[]
        for line in result.stdout.splitlines():
            if line.startswith('{'):
                rows.append(json.loads(line))
                print(line,flush=True)
        (output/'results.jsonl').write_text(''.join(json.dumps(row,ensure_ascii=False)+'\n' for row in rows),encoding='utf-8')
        if result.returncode:
            (output/'diagnostic.txt').write_text(result.stderr,encoding='utf-8')
            raise RuntimeError('Teste real falhou; diagnóstico local em target/, sem imprimir tokens ou chaves.')
        compose('ps','-a')
        print(json.dumps({'project':project,'status':'PASS',
            'passed':sum(row['status']=='PASS' for row in rows),
            'blocked':sum(row['status']=='BLOCKED' for row in rows)}),flush=True)
    finally:
        compose('stop','--timeout','30',check=False)
        print(json.dumps({'project':project,'volumes':'preserved'}),flush=True)


if __name__ == '__main__':
    try:
        main()
    except (RuntimeError,subprocess.CalledProcessError) as error:
        print(json.dumps({'status':'FAIL','error':str(error)}),flush=True)
        sys.exit(1)
