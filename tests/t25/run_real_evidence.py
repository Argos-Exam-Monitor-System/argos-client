"""T25: prints do cliente Rust nativo contra a API, o Serviço de Evidências e o MinIO reais.

Somente dados sintéticos: o print é desenhado pelo adaptador, nunca lido da tela.
Tokens e chaves ficam em memória e no stdin do adaptador, nunca em parâmetros, arquivos
ou resultados. Não muda .env, hosts, realm ou volumes do ambiente do usuário; ao fim,
para os contêineres e preserva os volumes do projeto isolado.

Variáveis opcionais:
- T25_STACK_ROOT: pasta com a infra e os repositórios irmãos (padrão: a pasta acima do cliente).
- T25_OUTPUT: onde gravar a fila sintética e o results.jsonl (padrão: target/ do cliente).
"""
import base64
from datetime import datetime, timedelta, timezone
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import sys
import threading
import time

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec
import requests

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tests' / 't24'))
from run_real_api import HTTP, ROWS, Probe, emit, enrollment, login, require, wait  # noqa: E402
from secret_audit import audit_files, variants  # noqa: E402

STACK = Path(os.environ.get('T25_STACK_ROOT', ROOT.parent)).resolve()
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
OUTPUT = Path(os.environ.get('T25_OUTPUT', TARGET)).resolve()
# Nada do MinIO ou do RabbitMQ pode estar no cliente (CA-09).
FORBIDDEN_WORDS = [b'minio', b'rabbitmq', b'amqp', b':9000', b':5672']


class FaultHttp:
    """Proxy de falhas entre o cliente e o proxy real. Não registra corpos nem tokens."""

    def __init__(self, upstream):
        self.mode = 'pass'
        self.uploads = 0
        self.upstream_statuses = []
        self.proofs = set()
        owner = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = 'HTTP/1.1'

            def log_message(self, *_args):
                pass

            def handle_request(self):
                try:
                    body = self.rfile.read(int(self.headers.get('Content-Length', '0')))
                    upload = self.command == 'POST' and self.path.startswith('/evidence/')
                    mode = owner.mode if upload else 'pass'
                    if upload:
                        owner.uploads += 1
                    content_type = 'application/json'
                    retry_after = None
                    if mode == 'rate_limit':
                        status, result, retry_after = 429, b'{}', '2'
                    else:
                        headers = {key: value for key, value in self.headers.items()
                            if key.lower() not in {'host', 'content-length', 'connection', 'accept-encoding'}}
                        session = requests.Session()
                        session.trust_env = False
                        response = session.request(self.command, upstream + self.path, data=body,
                            headers=headers, timeout=20, allow_redirects=False)
                        status, result = response.status_code, response.content
                        content_type = response.headers.get('Content-Type', content_type)
                        retry_after = response.headers.get('Retry-After')
                        if upload:
                            owner.upstream_statuses.append(status)
                        if self.path.endswith('/heartbeat') and status == 200:
                            proof = response.json().get('proof_token')
                            if proof:
                                owner.proofs.add(proof.encode())
                        if mode == 'lost_answer':
                            # O serviço gravou; a resposta se perde no caminho (EVD-021).
                            status, result, retry_after = 503, b'{}', '1'
                    self.send_response(status)
                    if retry_after:
                        self.send_header('Retry-After', retry_after)
                    self.send_header('Content-Type', content_type)
                    self.send_header('Content-Length', str(len(result)))
                    self.end_headers()
                    self.wfile.write(result)
                except (OSError, ValueError, requests.RequestException):
                    self.close_connection = True

            do_GET = handle_request
            do_POST = handle_request
            do_PATCH = handle_request

        self.server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = 'http://127.0.0.1:' + str(self.server.server_port)

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def main():
    require(os.name == 'nt', 'Este ensaio exige o cliente Windows nativo')
    project = 'argos-t25-' + secrets.token_hex(4)
    output = OUTPUT / project
    assets = output / 'assets'
    assets.mkdir(parents=True)
    env = os.environ.copy()
    for name in ['COMPOSE_FILE', 'COMPOSE_PROFILES']:
        env.pop(name, None)
    for line in (STACK / '.env.example').read_text(encoding='utf-8').splitlines():
        if line.strip() and not line.lstrip().startswith('#') and '=' in line:
            key, value = line.split('=', 1)
            env[key] = value
    for key in list(env):
        if key in {'ARGOS_DEV_PASSWORD', 'RABBITMQ_DEFAULT_PASS'} or (key.startswith(('POSTGRES_', 'KEYCLOAK_', 'RABBITMQ_', 'MINIO_'))
            and (key.endswith('PASSWORD') or key.endswith('SECRET_KEY'))):
            # Hexadecimal: um valor começado por "-" vira opção nos scripts de provisionamento.
            env[key] = secrets.token_hex(20)
    # Credenciais sintéticas do MinIO e do RabbitMQ: nenhuma pode aparecer no cliente.
    backend_secrets = [env[key].encode() for key in env if env[key] and key.startswith(('MINIO_', 'RABBITMQ_'))
        and key.endswith(('PASSWORD', 'SECRET_KEY', 'ACCESS_KEY', '_PASS'))]
    with socket.socket() as reservation:
        reservation.bind(('127.0.0.1', 0))
        oidc_port = reservation.getsockname()[1]
    env.update(T22_INFRA_ROOT=STACK.as_posix(), T22_EVIDENCE_ROOT=(STACK / 'argos-evidence').as_posix(),
               T22_ASSETS=assets.as_posix(), T24_CLIENT_ROOT=ROOT.as_posix(), T24_OIDC_PORT=str(oidc_port),
               T24_HMAC_SECRET=base64.b64encode(secrets.token_bytes(32)).decode())
    env['T22_SIGNING_KEY'] = ec.generate_private_key(ec.SECP256R1()).private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()).decode()
    for source, target in [('postgres/init-keycloak-db.sh', 'init-keycloak-db.sh'), ('rabbitmq/provision.sh', 'rabbitmq-provision.sh'), ('minio/provision.sh', 'minio-provision.sh')]:
        (assets / target).write_bytes((STACK / source).read_bytes().replace(b'\r\n', b'\n'))
    (assets / 'oidc.conf').write_text(f'''server {{
        access_log off; error_log /dev/stderr crit;
        listen {oidc_port}; listen [::]:{oidc_port};
        location / {{ proxy_pass http://keycloak:8080; proxy_set_header Host $http_host; }}
    }}\n''', encoding='utf-8')
    (assets / 'nginx.conf').write_text('''server {
        access_log off; error_log /dev/stderr crit;
        listen 8080;
        location = /api/actuator/health { proxy_pass http://api:8080/actuator/health; }
        location = /evidence/health { proxy_pass http://evidence:8082/health; }
        location /api/ { proxy_pass http://api:8080; }
        location /.well-known/ { proxy_pass http://api:8080; }
        location /evidence/ { client_max_body_size 3m; proxy_pass http://evidence:8082; }
        location / { proxy_pass http://dashboard:8080; }
    }\n''', encoding='utf-8')
    command = ['docker', 'compose', '--project-name', project, '--project-directory', str(STACK), '--env-file', str(STACK / '.env.example'),
        '-f', str(STACK / 'compose.yaml'), '-f', str(STACK / 'argos-evidence/tests/compose.integration.yaml'), '-f', str(ROOT / 'tests/t24/compose.integration.yaml'),
        '-f', str(ROOT / 'tests/t25/compose.integration.yaml')]

    def compose(*args, capture=False, check=True):
        return subprocess.run(command + list(args), env=env, check=check, capture_output=capture, text=True, encoding='utf-8', errors='replace')

    def port(service, inside):
        return 'http://' + compose('port', service, str(inside), capture=True).stdout.strip()

    probes = []
    fault = None
    print(json.dumps(dict(project=project, status='STARTED')), flush=True)
    try:
        subprocess.run(['cargo', 'build', '-p', 'argos-client', '--bins', '--example', 'protocol_probe', '--locked'], cwd=ROOT, check=True)
        executable = TARGET / 'debug/examples/protocol_probe.exe'
        compose('config', '--quiet')
        compose('build', 'api', 'evidence', 'dashboard', 'minio', 'minio-init', 'rabbitmq-init')
        compose('up', '-d', 'postgres', 'rabbitmq', 'rabbitmq-init', 'minio', 'minio-init', 'keycloak', 'amqp-fault', 'api', 'oidc', 'evidence', 'dashboard', 'proxy')
        api = port('proxy', 8080)
        fault = FaultHttp(api)
        issuer = f'http://localhost:{oidc_port}'
        wait(api + '/api/actuator/health')
        wait(issuer + '/realms/argos-dev/.well-known/openid-configuration')
        wait(api + '/evidence/health')
        emit('ambiente-real-cliente-Windows-API-IAM-banco-broker-MinIO-evidencias-proxy')
        teacher = login(issuer, 'professor-a', env['ARGOS_DEV_PASSWORD'])
        token = login(issuer, 'participante-1', env['ARGOS_DEV_PASSWORD'])

        def request(method, path, body=None, expected=(200,)):
            response = HTTP.request(method, api + '/api/v1' + path, json=body, headers={'Authorization': 'Bearer ' + teacher}, timeout=15)
            require(response.status_code in expected, f'API do professor recusou {method} {path} (HTTP {response.status_code})')
            return response.json() if response.content and 'json' in response.headers.get('Content-Type', '') else response.content

        def new_session(minutes=60):
            presets = request('GET', '/presets')
            return request('POST', '/sessions', dict(title='T25 synthetic', class_group='T25',
                deadline=(datetime.now(timezone.utc) + timedelta(minutes=minutes)).isoformat(), preset_id=presets[0]['id']), expected=(201,))

        def events(session):
            return request('GET', '/sessions/' + session['id'] + '/events?size=200')['items']

        def event_row(session, event_id):
            return next((row for row in events(session) if row['id'] == event_id), None)

        def await_evidence(session, event, statuses, timeout=60):
            until = time.monotonic() + timeout
            row = None
            while time.monotonic() < until:
                row = event_row(session, event['id'])
                if row and row.get('evidence') and row['evidence']['status'] in statuses:
                    require(row['evidence']['id'] == event['evidence_id'] and row['evidence']['sha256'] == event['evidence_sha256'],
                        'Evidência da API diferente da declarada pelo cliente')
                    return row
                time.sleep(1)
            raise AssertionError('Estado da evidência não chegou a ' + '/'.join(statuses)
                + ' (atual: ' + str(row and row.get('evidence') and row['evidence']['status']) + ')')

        def storage_key(evidence_id):
            result = compose('exec', '-T', 'postgres', 'psql', '-U', env['POSTGRES_USER'], '-d', env['POSTGRES_DB'], '-tAc',
                f"SELECT storage_key FROM evidencias WHERE id='{evidence_id}'", capture=True)
            return result.stdout.strip()

        def alert(probe, seed):
            return probe.call('record_print', type='debugger_attached', data={}, seed=seed)

        def send_print(probe, timeout=40):
            until = time.monotonic() + timeout
            while time.monotonic() < until:
                if probe.call('flush_prints')['sent']:
                    return
                time.sleep(.5)
            raise AssertionError('Print não saiu da fila')

        def evidence_down():
            compose('stop', '--timeout', '25', 'evidence')

        def evidence_up():
            compose('start', 'evidence')
            # O nginx guarda o endereço antigo do serviço; recarregar resolve o nome de novo.
            compose('exec', '-T', 'proxy', 'nginx', '-s', 'reload')
            wait(api + '/evidence/health', timeout=60)

        # 1. Sem autorização não há print (TRN-15, CA-02).
        session = new_session()
        main_probe = Probe(executable, fault.url, output / 'main', token)
        probes.append(main_probe)
        joined = main_probe.call('enroll', request=enrollment(session['code']))['enrollment']
        main_probe.call('heartbeat')
        refused = main_probe.call('record_print', expected=False, type='debugger_attached', data={}, seed=0)
        require(refused['kind'] == 'unauthorized' and main_probe.call('view')['pending_prints'] == 0, 'Print antes da aprovação')
        emit('TRN-15-antes-da-aprovacao-nenhum-print-na-fila')

        # 2. Envio normal: hash, chave no MinIO e estado recebido (CA-01, CA-04).
        request('POST', '/participations/' + joined['participation_id'] + '/approve')
        request('POST', '/sessions/' + session['id'] + '/start')
        main_probe.call('heartbeat')
        require(main_probe.call('view')['status'] == 'Monitoring' and fault.proofs, 'Monitoramento sem token da prova')
        first = alert(main_probe, 1)
        require(first['evidence_id'] and len(first['evidence_sha256']) == 64, 'Evento sem evidência declarada')
        main_probe.call('flush')
        send_print(main_probe)
        await_evidence(session, first, {'received'})
        content = request('GET', '/evidence/' + first['evidence_id'] + '/content')
        require(content[:3] == b'\xff\xd8\xff' and hashlib.sha256(content).hexdigest() == first['evidence_sha256'], 'JPEG baixado pela API difere do enviado')
        expected_key = f"sessoes/{session['id']}/{joined['participation_id']}/{first['evidence_id']}.jpg"
        require(storage_key(first['evidence_id']) == expected_key, 'Chave do objeto fora do padrão da sessão')
        require(main_probe.call('view')['pending_prints'] == 0, 'Print recebido continuou na fila')
        emit('CA-04-CT-054-print-sintetico-recebido-hash-e-chave-sessao-participacao-id', size=first['size'])

        # 3. Serviço parado e religado (CA-05, EVD-005, EVD-006, CT-056).
        evidence_down()
        second = alert(main_probe, 2)
        main_probe.call('flush')
        require(not main_probe.call('flush_prints')['sent'] and main_probe.call('view')['pending_prints'] == 1, 'Serviço fora perdeu o print')
        await_evidence(session, second, {'pending'})
        evidence_up()
        send_print(main_probe)
        await_evidence(session, second, {'received'})
        emit('CA-05-EVD-005-006-servico-real-parado-print-na-fila-enviado-ao-religar')

        # 4. Resposta perdida depois da gravação (CA-06, EVD-021).
        fault.mode = 'lost_answer'
        before = len(fault.upstream_statuses)
        third = alert(main_probe, 3)
        main_probe.call('flush')
        require(not main_probe.call('flush_prints')['sent'], 'Resposta perdida tratada como entrega')
        fault.mode = 'pass'
        send_print(main_probe)
        require(fault.upstream_statuses[before:] == [201, 200], 'Reenvio não foi idempotente: ' + str(fault.upstream_statuses[before:]))
        await_evidence(session, third, {'received'})
        emit('CA-06-EVD-021-resposta-perdida-reenvio-200-sem-segundo-objeto')

        # 5. 429 com Retry-After (spec 7.4).
        fault.mode = 'rate_limit'
        fourth = alert(main_probe, 4)
        main_probe.call('flush')
        require(not main_probe.call('flush_prints')['sent'], '429 tratado como entrega')
        fault.mode = 'pass'
        uploads = fault.uploads
        require(not main_probe.call('flush_prints')['sent'] and fault.uploads == uploads, 'Retry-After ignorado')
        time.sleep(2.2)
        send_print(main_probe)
        await_evidence(session, fourth, {'received'})
        emit('429-Retry-After-respeitado-print-enviado-depois')

        # 6. Reinício do cliente durante a prova (CA-07).
        evidence_down()
        fifth = alert(main_probe, 5)
        main_probe.call('flush')
        main_probe.close()
        main_probe = Probe(executable, fault.url, output / 'main', token)
        probes.append(main_probe)
        main_probe.call('heartbeat')
        require(main_probe.call('view')['pending_prints'] == 1, 'Print perdido no reinício')
        evidence_up()
        send_print(main_probe)
        await_evidence(session, fifth, {'received'})
        emit('CA-07-reinicio-do-cliente-print-preservado-e-enviado')

        # 7. Imagem alterada na fila: recusa definitiva e alerta (P-04, P-10). Só no SQLite sintético.
        evidence_down()
        sixth = alert(main_probe, 6)
        main_probe.call('flush')
        main_probe.close()
        with sqlite3.connect(output / 'main/events.sqlite3') as database:
            image = bytearray(database.execute('SELECT image FROM evidences WHERE id=?', (sixth['evidence_id'],)).fetchone()[0])
            image[len(image) // 2] ^= 0xFF
            database.execute('UPDATE evidences SET image=? WHERE id=?', (bytes(image), sixth['evidence_id']))
        main_probe = Probe(executable, fault.url, output / 'main', token)
        probes.append(main_probe)
        main_probe.call('heartbeat')
        evidence_up()
        until = time.monotonic() + 30
        while main_probe.call('view')['pending_prints'] and time.monotonic() < until:
            main_probe.call('flush_prints')
            time.sleep(.5)
        require(main_probe.call('view')['pending_prints'] == 0, 'Print alterado continuou na fila')
        main_probe.call('flush')
        until = time.monotonic() + 30
        while time.monotonic() < until:
            refusal = [row for row in events(session) if row['type'] == 'client_tampering_detected'
                and row.get('data', {}).get('reason') == 'evidence_refused' and row['data'].get('evidence_id') == sixth['evidence_id']]
            if refusal:
                break
            time.sleep(1)
        else:
            raise AssertionError('Recusa definitiva sem alerta na API')
        require(refusal[0]['data'].get('status') == 422 and refusal[0]['classification'] == 'alert', 'Alerta de recusa incompleto')
        require(event_row(session, sixth['id'])['evidence']['status'] == 'pending', 'Print alterado marcado como recebido')
        emit('P-04-P-10-imagem-alterada-na-fila-422-real-imagem-apagada-e-alerta-evidence_refused')

        # 8. Auditoria: o cliente não tem credencial nem endereço do MinIO ou do RabbitMQ (CA-09, CA-11).
        main_probe.close()
        needles = variants(backend_secrets + sorted(fault.proofs) + [token.encode()])
        files = audit_files(output / 'main', needles)
        words = variants(FORBIDDEN_WORDS)
        lowered = bytes(main_probe.output).lower()
        binaries = [path.read_bytes().lower() for path in (executable, TARGET / 'debug/argos-client.exe')]
        require(files['matches'] == 0 and files['complete'], 'Segredo sintético na fila ou nos temporários do cliente')
        require(not any(needle in main_probe.output for needle in needles), 'Segredo sintético na saída do cliente')
        require(not any(word in lowered for word in words), 'Endereço do MinIO ou do RabbitMQ na saída do cliente')
        found = [word.decode('latin-1') for word in FORBIDDEN_WORDS if any(word in binary for binary in binaries)]
        require(not found, 'Executável cita MinIO ou RabbitMQ: ' + ','.join(found))
        emit('CA-09-CA-11-CT-073-sem-credencial-ou-endereco-do-MinIO-e-RabbitMQ-token-da-prova-so-em-memoria',
            files=files, proofs=len(fault.proofs))

        # 9. Fim da sessão: envio atrasado aceito e vencimento depois de 10 min reais (CA-08, EVD-016).
        request('POST', '/sessions/' + session['id'] + '/end')
        late_session = new_session()
        late_probe = Probe(executable, fault.url, output / 'late', token)
        probes.append(late_probe)
        late_join = late_probe.call('enroll', request=enrollment(late_session['code']))['enrollment']
        request('POST', '/participations/' + late_join['participation_id'] + '/approve')
        request('POST', '/sessions/' + late_session['id'] + '/start')
        evidence_down()
        deadline = datetime.now(timezone.utc) + timedelta(seconds=30)
        request('PATCH', '/sessions/' + late_session['id'] + '/deadline', dict(deadline=deadline.isoformat()))
        late_probe.call('heartbeat')
        require(late_probe.call('view')['status'] == 'Monitoring', 'Sessão curta não autorizou')
        late = alert(late_probe, 7)
        never = alert(late_probe, 8)
        late_probe.call('flush')
        require(late_probe.call('view')['pending_prints'] == 2, 'Prints anteriores ao fim fora da fila')
        time.sleep(max(0, (deadline - datetime.now(timezone.utc)).total_seconds()) + 2)
        request('POST', '/sessions/' + late_session['id'] + '/end', expected=(200, 204, 409))
        late_probe.call('heartbeat')
        after_end = late_probe.call('record_print', expected=False, type='debugger_attached', data={}, seed=9)
        require(after_end['kind'] == 'unauthorized', 'Print depois do fim')
        emit('TRN-15-depois-do-fim-nenhum-print-novo')
        evidence_up()
        send_print(late_probe)
        evidence_down()
        require(late_probe.call('view')['pending_prints'] == 1, 'Mais de um print saiu depois do fim')
        expiry = deadline + timedelta(minutes=10, seconds=15)
        while datetime.now(timezone.utc) < expiry:
            late_probe.call('flush_prints')
            time.sleep(15)
        late_probe.call('flush_prints')
        require(late_probe.call('view')['pending_prints'] == 0, 'Print não venceu depois dos 10 min')
        with sqlite3.connect(f"file:{(output / 'late/events.sqlite3').as_posix()}?mode=ro", uri=True) as database:
            state = database.execute('SELECT state, image IS NULL FROM evidences WHERE id=?', (never['evidence_id'],)).fetchone()
        require(state == (4, 1), 'Print vencido sem apagar a imagem')
        await_evidence(late_session, late, {'received_late'}, timeout=180)
        await_evidence(late_session, never, {'not_received'}, timeout=180)
        emit('CA-08-EVD-016-print-depois-do-fim-received_late-e-vencido-apos-10-min-not_received')

        emit('captura-real-da-tela-e-dois-monitores-NFR-28', 'BLOCKED', reason='P-09-roda-na-maquina-do-usuario')
        emit('recusas-401-403-409-413-415-e-503-com-Retry-After', 'BLOCKED', reason='Cobertas-pelos-testes-do-agente-com-argos-mock')
    finally:
        for probe in probes:
            probe.close()
        if fault:
            fault.close()
        (output / 'results.jsonl').write_text(''.join(json.dumps(row, ensure_ascii=True) + '\n' for row in ROWS), encoding='utf-8')
        compose('stop', '--timeout', '30', check=False)
        print(json.dumps(dict(project=project, volumes='preserved')), flush=True)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(json.dumps(dict(status='FAIL', error_type=type(error).__name__,
            reason=str(error) if isinstance(error, AssertionError) else 'Verificar-etapa-sem-imprimir-credenciais')), flush=True)
        sys.exit(1)
