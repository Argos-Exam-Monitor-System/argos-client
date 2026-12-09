"""T32, entrega 1: saída da sessão, limpeza local e retomada sem rede, com o cliente Rust
nativo contra a API, o Keycloak, o Serviço de Evidências e o MinIO reais (SPEC-015).

Somente dados sintéticos: usuários do realm de desenvolvimento, prints desenhados pelo
adaptador e um Windows "90000004" inventado. A rede cai num proxy local entre o cliente e
a pilha, sem mexer na máquina. Tokens e chaves ficam em memória e no stdin do adaptador,
nunca em parâmetros, arquivos ou resultados. Não muda .env, hosts, realm ou volumes do
ambiente do usuário; ao fim, para os contêineres e preserva os volumes do projeto isolado.

Variáveis opcionais:
- T32_STACK_ROOT: pasta com a infra e os repositórios irmãos (padrão: a pasta acima do cliente).
- T32_OUTPUT: onde gravar a fila sintética e o results.jsonl (padrão: target/ do cliente).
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

STACK = Path(os.environ.get('T32_STACK_ROOT', ROOT.parent)).resolve()
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
OUTPUT = Path(os.environ.get('T32_OUTPUT', TARGET)).resolve()
# Usuário do Windows do pedido de ingresso sintético (`enrollment` da T24).
WINDOWS_USER = '90000004'


class Network:
    """Proxy entre o cliente e a pilha. Desligado, fecha cada conexão sem responder:
    o cliente vê falha de rede. Não registra corpos nem tokens."""

    def __init__(self, upstream):
        self.online = True
        owner = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = 'HTTP/1.1'

            def log_message(self, *_args):
                pass

            def handle_request(self):
                try:
                    if not owner.online:
                        self.close_connection = True
                        return
                    body = self.rfile.read(int(self.headers.get('Content-Length', '0')))
                    headers = {key: value for key, value in self.headers.items()
                        if key.lower() not in {'host', 'content-length', 'connection', 'accept-encoding'}}
                    session = requests.Session()
                    session.trust_env = False
                    response = session.request(self.command, upstream + self.path, data=body,
                        headers=headers, timeout=20, allow_redirects=False)
                    self.send_response(response.status_code)
                    for name in ('Retry-After', 'Content-Type'):
                        if response.headers.get(name):
                            self.send_header(name, response.headers[name])
                    self.send_header('Content-Length', str(len(response.content)))
                    self.end_headers()
                    self.wfile.write(response.content)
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


class OfflineProbe(Probe):
    """O adaptador aberto sem login, como o cliente logo depois de um reinício."""

    def __init__(self, executable, api, directory):  # noqa: D107 - mesmo início do Probe, sem login
        self.directory = directory
        self.output = bytearray()
        self.temp = directory / 'temp'
        self.temp.mkdir(parents=True, exist_ok=True)
        process_env = os.environ.copy()
        process_env.update(TEMP=str(self.temp.resolve()), TMP=str(self.temp.resolve()))
        self.process = subprocess.Popen([str(executable)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, encoding='utf-8', env=process_env,
            creationflags=0x08000000 if os.name == 'nt' else 0)
        self._write(dict(api=api + '/api/v1', directory=str(directory)))
        require(self._read().get('ok'), 'Cliente nativo não iniciou')


def main():
    require(os.name == 'nt', 'Este ensaio exige o cliente Windows nativo')
    project = 'argos-t32-' + secrets.token_hex(4)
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
    network = None
    print(json.dumps(dict(project=project, status='STARTED')), flush=True)
    try:
        subprocess.run(['cargo', 'build', '-p', 'argos-client', '--bins', '--example', 'protocol_probe', '--locked'], cwd=ROOT, check=True)
        executable = TARGET / 'debug/examples/protocol_probe.exe'
        compose('config', '--quiet')
        compose('build', 'api', 'evidence', 'dashboard', 'minio', 'minio-init', 'rabbitmq-init')
        compose('up', '-d', 'postgres', 'rabbitmq', 'rabbitmq-init', 'minio', 'minio-init', 'keycloak', 'amqp-fault', 'api', 'oidc', 'evidence', 'dashboard', 'proxy')
        api = port('proxy', 8080)
        network = Network(api)
        issuer = f'http://localhost:{oidc_port}'
        wait(api + '/api/actuator/health')
        wait(issuer + '/realms/argos-dev/.well-known/openid-configuration')
        wait(api + '/evidence/health')
        emit('ambiente-real-cliente-Windows-API-IAM-banco-broker-MinIO-evidencias-proxy')
        teacher = login(issuer, 'professor-a', env['ARGOS_DEV_PASSWORD'])
        students = {name: login(issuer, name, env['ARGOS_DEV_PASSWORD']) for name in ('participante-1', 'participante-2', 'participante-3')}

        def request(method, path, body=None, expected=(200,)):
            response = HTTP.request(method, api + '/api/v1' + path, json=body, headers={'Authorization': 'Bearer ' + teacher}, timeout=15)
            require(response.status_code in expected, f'API do professor recusou {method} {path} (HTTP {response.status_code})')
            return response.json() if response.content and 'json' in response.headers.get('Content-Type', '') else response.content

        def new_session(seconds):
            presets = request('GET', '/presets')
            return request('POST', '/sessions', dict(title='T32 synthetic', class_group='T32',
                deadline=(datetime.now(timezone.utc) + timedelta(seconds=seconds)).isoformat(), preset_id=presets[0]['id']), expected=(201,))

        def events(session):
            return request('GET', '/sessions/' + session['id'] + '/events?size=200')['items']

        def participation(session, participation_id):
            return next(row for row in request('GET', '/sessions/' + session['id'] + '/participations') if row['id'] == participation_id)

        def start_monitoring(probe, session):
            joined = probe.call('enroll', request=enrollment(session['code']))['enrollment']
            request('POST', '/participations/' + joined['participation_id'] + '/approve')
            request('POST', '/sessions/' + session['id'] + '/start')
            probe.call('heartbeat')
            require(probe.call('view')['status'] == 'Monitoring', 'Monitoramento não começou')
            return joined

        def storage_key(evidence_id):
            result = compose('exec', '-T', 'postgres', 'psql', '-U', env['POSTGRES_USER'], '-d', env['POSTGRES_DB'], '-tAc',
                f"SELECT storage_key FROM evidencias WHERE id='{evidence_id}'", capture=True)
            return result.stdout.strip()

        def send_print(probe, timeout=40):
            until = time.monotonic() + timeout
            while not probe.call('flush_prints')['sent']:
                require(time.monotonic() < until, 'Print não saiu da fila')
                time.sleep(.5)

        def check_print(session, participation_id, event, timeout=90):
            """O print chegou inteiro: estado na API, JPEG baixado com o mesmo hash e
            objeto no MinIO com a chave da sessão e da participação (SPEC-013, CA-04)."""
            until = time.monotonic() + timeout
            row = None
            while time.monotonic() < until:
                row = next((item for item in events(session) if item['id'] == event['id']), None)
                if row and row.get('evidence') and row['evidence']['status'] == 'received':
                    break
                time.sleep(1)
            status = row and row.get('evidence') and row['evidence']['status']
            require(status == 'received', f'Print não ficou received na API (atual: {status})')
            require(row['evidence']['id'] == event['evidence_id'] and row['evidence']['sha256'] == event['evidence_sha256'],
                'Evidência da API diferente da declarada pelo cliente')
            content = request('GET', '/evidence/' + event['evidence_id'] + '/content')
            require(content[:3] == b'\xff\xd8\xff' and hashlib.sha256(content).hexdigest() == event['evidence_sha256'],
                'JPEG baixado pela API difere do enviado')
            expected = f"sessoes/{session['id']}/{participation_id}/{event['evidence_id']}.jpg"
            require(storage_key(event['evidence_id']) == expected, 'Chave do objeto no MinIO fora do padrão da sessão')
            return len(content)

        def plain(probe, title):
            return probe.call('record', type='window_focus_changed', data={'window_title': title})

        def send_all(probe, timeout=40):
            until = time.monotonic() + timeout
            while time.monotonic() < until:
                probe.call('flush', expected=None)
                if probe.call('view')['pending'] == 0:
                    return
                time.sleep(.5)
            raise AssertionError('Eventos pendentes não saíram')

        def arrived(session, ids, timeout=40):
            until = time.monotonic() + timeout
            while time.monotonic() < until:
                rows = events(session)
                if all(any(row['id'] == event_id for row in rows) for event_id in ids):
                    return rows
                time.sleep(1)
            raise AssertionError('Eventos não chegaram à API')

        def offline_restart(probe, name):
            """Fecha o cliente, corta a rede e abre outro, sem login."""
            probe.close()
            network.online = False
            reopened = OfflineProbe(executable, network.url, output / name)
            probes.append(reopened)
            return reopened

        def back_online(probe, token):
            network.online = True
            probe.call('authenticate', token=token)
            probe.call('heartbeat')

        # 1. Saída voluntária (CT-079, PT-PD-05, P-01, P-02): pendentes primeiro, depois a saída.
        session_a = new_session(3600)
        leaver = Probe(executable, network.url, output / 'leave', students['participante-1'])
        probes.append(leaver)
        joined_a = start_monitoring(leaver, session_a)
        alert = leaver.call('record_print', type='debugger_attached', data={}, seed=1)
        queued = [alert['id'], plain(leaver, 'Synthetic one')['id'], plain(leaver, 'Synthetic two')['id']]
        require(leaver.call('view')['pending'] >= 3, 'Eventos já tinham saído antes da saída')
        leaver.call('leave')
        left_at = time.monotonic()
        require(leaver.call('view')['status'] == 'Finished', 'Cliente seguiu monitorando depois da saída')
        refused = leaver.call('record', expected=False, type='window_focus_changed', data={'window_title': 'Synthetic after'})
        require(refused['kind'] == 'unauthorized', 'Coleta depois da saída')
        rows = arrived(session_a, queued)
        require(any(row['type'] == 'participant_left' for row in rows), 'API não registrou participant_left')
        require(participation(session_a, joined_a['participation_id'])['status'] == 'ended', 'Participação não terminou')
        emit('CT-079-PT-PD-05-pendentes-enviados-antes-da-saida-participacao-encerrada')
        # O print do alerta segue saindo depois da saída (P-02) e chega inteiro ao MinIO.
        send_print(leaver)
        size = check_print(session_a, joined_a['participation_id'], alert)
        emit('P-02-CA-04-print-enviado-depois-da-saida-received-hash-e-chave-no-MinIO', size=size)

        # 2. Limpeza local (RNF-27, P-03): só com tudo enviado, com o WAL esvaziado.
        removed = leaver.call('purge')['removed']
        require(removed >= 5, f'Limpeza apagou menos que o esperado ({removed})')
        require((output / 'leave/events.sqlite3-wal').stat().st_size == 0, 'WAL não foi esvaziado')
        leaver.close()
        with sqlite3.connect(output / 'leave/events.sqlite3') as database:
            counts = database.execute('SELECT (SELECT count(*) FROM events), (SELECT count(*) FROM evidences), (SELECT count(*) FROM stream_state)').fetchone()
        require(counts == (0, 0, 1), f'Fila depois da limpeza: {counts}')
        emit('NFR-27-P-03-limpeza-com-secure-delete-e-WAL-vazio-registro-da-conexao-mantido', removed=removed)

        # 3. Saída sem rede: nada muda e o monitoramento continua (RN-C).
        session_b = new_session(3600)
        roamer = Probe(executable, network.url, output / 'offline', students['participante-2'])
        probes.append(roamer)
        joined_b = start_monitoring(roamer, session_b)
        plain(roamer, 'Synthetic before')
        network.online = False
        failed = roamer.call('leave', expected=False)
        require(failed['kind'] == 'api' and failed['http'] == 0, 'Saída sem rede não falhou como falta de rede')
        require(roamer.call('view')['status'] == 'Monitoring', 'Saída sem rede parou o monitoramento')
        plain(roamer, 'Synthetic still')
        network.online = True
        send_all(roamer)
        require(participation(session_b, joined_b['participation_id'])['status'] == 'approved', 'Saída sem rede encerrou a participação')
        emit('RN-C-saida-sem-rede-nada-muda-monitoramento-continua')

        # 4. Reinício sem rede (PT-PD-06 rede, RF-22, P-04): retoma sem HMAC, sequência contínua.
        roamer = offline_restart(roamer, 'offline')
        resumed = roamer.call('resume_offline', windows_user=WINDOWS_USER)['resumed']
        require(resumed, 'Coleta não retomou sem rede')
        view = roamer.call('view')
        require(view['status'] == 'Monitoring' and view['login_required'], 'Retomada sem rede com estado errado')
        unsigned = [plain(roamer, 'Synthetic offline one'),
            roamer.call('record_print', type='debugger_attached', data={}, seed=2),
            plain(roamer, 'Synthetic offline two')]
        offline_print = unsigned[1]
        require(offline_print['evidence_id'], 'Alerta sem rede ficou sem print')
        require(roamer.call('view')['pending_prints'] == 1, 'Print sem rede fora da fila')
        require(all(event.get('hmac') is None for event in unsigned), 'Evento sem rede saiu assinado')
        require(roamer.call('flush', expected=False)['kind'] == 'login', 'Envio sem login')
        back_online(roamer, students['participante-2'])
        signed = plain(roamer, 'Synthetic signed again')
        require(signed['hmac'] and signed['sequence'] == unsigned[-1]['sequence'] + 1, 'Chave nova fora da sequência')
        send_all(roamer)
        rows = arrived(session_b, [event['id'] for event in unsigned] + [signed['id']])
        restarted = [row for row in rows if row['type'] == 'client_restarted_offline']
        require(len(restarted) == 1, f'client_restarted_offline: {len(restarted)}')
        data = restarted[0].get('data', {})
        require(data.get('unsigned_events') == 4 and data.get('to_sequence') == unsigned[-1]['sequence'],
            'Trecho sem HMAC diferente do esperado: ' + json.dumps(data))
        require(not any(row['type'] == 'event_chain_broken' for row in rows), 'Retomada gerou event_chain_broken')
        emit('PT-PD-06-RF-22-reinicio-sem-rede-eventos-sem-HMAC-sequencia-continua-client_restarted_offline',
            unsigned=data.get('unsigned_events'))
        # O print capturado sem rede sai quando ela volta, com o token da prova novo.
        send_print(roamer)
        size = check_print(session_b, joined_b['participation_id'], offline_print)
        require(roamer.call('view')['pending_prints'] == 0, 'Print enviado continuou na fila')
        emit('P-04-CA-04-print-capturado-sem-rede-enviado-na-volta-received-hash-e-chave-no-MinIO', size=size)
        roamer.close()

        # 5. CT-100, prazo estendido sem rede: para no prazo antigo e volta com a rede.
        short = 45
        session_c = new_session(short)
        late = Probe(executable, network.url, output / 'extended', students['participante-3'])
        probes.append(late)
        start_monitoring(late, session_c)
        late = offline_restart(late, 'extended')
        require(late.call('resume_offline', windows_user=WINDOWS_USER)['resumed'], 'Coleta não retomou sem rede')
        before_deadline = plain(late, 'Synthetic before the old deadline')
        old_deadline = datetime.fromisoformat(session_c['deadline'].replace('Z', '+00:00'))
        request('PATCH', '/sessions/' + session_c['id'] + '/deadline',
            dict(deadline=(datetime.now(timezone.utc) + timedelta(minutes=10)).isoformat()))
        time.sleep(max(0, (old_deadline - datetime.now(timezone.utc)).total_seconds()) + 2)
        stopped = late.call('record', expected=False, type='window_focus_changed', data={'window_title': 'Synthetic too late'})
        require(stopped['kind'] == 'unauthorized', 'Coleta sem rede passou do prazo antigo')
        back_online(late, students['participante-3'])
        require(late.call('view')['status'] == 'Monitoring', 'Prazo estendido não retomou a coleta')
        after_extension = plain(late, 'Synthetic after the extension')
        send_all(late)
        arrived(session_c, [before_deadline['id'], after_extension['id']])
        emit('CT-100-prazo-estendido-sem-rede-para-no-antigo-e-volta-com-a-rede')
        late.close()
        request('POST', '/sessions/' + session_c['id'] + '/end', expected=(200, 204, 409))

        # 6. CT-100, prazo antecipado sem rede: coleta até o antigo; a API recusa o que veio depois.
        session_d = new_session(3600)
        early = Probe(executable, network.url, output / 'early', students['participante-3'])
        probes.append(early)
        start_monitoring(early, session_d)
        early = offline_restart(early, 'early')
        require(early.call('resume_offline', windows_user=WINDOWS_USER)['resumed'], 'Coleta não retomou sem rede')
        kept = plain(early, 'Synthetic before the new deadline')
        request('PATCH', '/sessions/' + session_d['id'] + '/deadline',
            dict(deadline=(datetime.now(timezone.utc) + timedelta(seconds=15)).isoformat()))
        # O fechamento automático roda a cada 10 s; o evento seguinte fica bem depois dele.
        time.sleep(40)
        dropped = plain(early, 'Synthetic after the new deadline')
        back_online(early, students['participante-3'])
        require(early.call('view')['status'] == 'Finished', 'Fim antecipado não chegou ao cliente')
        send_all(early)
        rows = arrived(session_d, [kept['id']])
        require(not any(row['id'] == dropped['id'] for row in rows), 'API aceitou evento depois do fim antecipado')
        emit('CT-100-prazo-antecipado-sem-rede-API-recusa-o-que-veio-depois-do-fim')
        early.close()

        # A saída do item 1 não gerou alerta de desconexão (PT-PD-05).
        time.sleep(max(0, 20 - (time.monotonic() - left_at)))
        rows = events(session_a)
        require(not any(row['type'] == 'participant_disconnected' for row in rows), 'Saída voluntária virou desconexão')
        emit('PT-PD-05-saida-voluntaria-sem-alerta-de-desconexao')

        # 7. Nenhum token, chave ou senha sintética na fila, nos temporários ou na saída do cliente.
        needles = variants([teacher.encode(), env['T24_HMAC_SECRET'].encode(), env['ARGOS_DEV_PASSWORD'].encode()]
            + [token.encode() for token in students.values()])
        for name in ('leave', 'offline', 'extended', 'early'):
            files = audit_files(output / name, needles)
            require(files['matches'] == 0 and files['complete'], 'Segredo sintético na fila de ' + name)
        require(not any(needle in bytes(probe.output) for probe in probes for needle in needles), 'Segredo sintético na saída do cliente')
        emit('privacidade-sem-token-chave-ou-senha-na-fila-ou-na-saida-do-cliente')
    except Exception as error:  # noqa: BLE001 - o relatório registra a falha sem rastro sensível
        emit('ensaio', status='FAIL', reason=str(error)[:300])
        raise
    finally:
        for probe in probes:
            try:
                probe.close()
            except Exception:  # noqa: BLE001
                pass
        if network:
            network.close()
        compose('stop', check=False)
        (output / 'results.jsonl').write_text(''.join(json.dumps(row, ensure_ascii=False) + '\n' for row in ROWS), encoding='utf-8')


if __name__ == '__main__':
    main()
