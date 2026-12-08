"""Cliente Rust nativo + serviços reais isolados. Somente dados sintéticos.

Tokens/chaves em memória e stdin, nunca em parâmetros, arquivos ou resultados.
Não muda .env, hosts, realm, rede do Windows ou volumes do ambiente do usuário.
"""
import base64
from datetime import datetime, timedelta, timezone
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import queue
import secrets
import socket
import sqlite3
import subprocess
import sys
import threading
import time
from urllib.parse import parse_qs, urlsplit

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec
import requests
from secret_audit import audit_files, audit_registry, variants

ROOT = Path(__file__).resolve().parents[2]
INFRA = ROOT.parent
HTTP = requests.Session()
HTTP.trust_env = False
ROWS = []


class FaultHttp:
    """Falhas explícitas de teste no transporte, encaminhando à API real sem logs de corpos."""
    def __init__(self, upstream):
        self.mode = 'pass'
        owner = self
        class Handler(BaseHTTPRequestHandler):
            protocol_version = 'HTTP/1.1'
            def log_message(self, *_args):
                pass
            def handle_request(self):
                try:
                    mode = owner.mode
                    body = self.rfile.read(int(self.headers.get('Content-Length', '0')))
                    if mode == 'rate_limit' and self.path.endswith('/events'):
                        self.send_response(429)
                        self.send_header('Retry-After', '2')
                        result = b'{}'
                    else:
                        if mode == 'bad_signature' and self.path.endswith('/heartbeat'):
                            value = json.loads(body)
                            value['blacklist_version'] = 0
                            body = json.dumps(value).encode()
                        headers = {key:value for key,value in self.headers.items()
                            if key.lower() not in {'host','content-length','connection','accept-encoding'}}
                        session = requests.Session()
                        session.trust_env = False
                        response = session.request(self.command, upstream+self.path, data=body,
                            headers=headers, timeout=20, allow_redirects=False)
                        result = response.content
                        if mode == 'bad_signature' and self.path.endswith('/heartbeat') and response.status_code == 200:
                            value = response.json()
                            if value.get('blacklist'):
                                value['blacklist']['signature'] = base64.urlsafe_b64encode(bytes(64)).decode().rstrip('=')
                            result = json.dumps(value).encode()
                        self.send_response(response.status_code)
                        if response.headers.get('Retry-After'):
                            self.send_header('Retry-After', response.headers['Retry-After'])
                    self.send_header('Content-Type','application/json')
                    self.send_header('Content-Length',str(len(result)))
                    self.end_headers()
                    self.wfile.write(result)
                except (OSError, ValueError, requests.RequestException):
                    self.close_connection = True
            do_GET = handle_request
            do_POST = handle_request
        self.server = ThreadingHTTPServer(('127.0.0.1',0),Handler)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever,daemon=True).start()
        self.url = 'http://127.0.0.1:'+str(self.server.server_port)
    def close(self):
        self.server.shutdown()
        self.server.server_close()


def emit(name, status='PASS', **detail):
    row = dict(test=name, status=status, **detail)
    ROWS.append(row)
    print(json.dumps(row, ensure_ascii=True), flush=True)


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def wait(url, expected=200, timeout=180):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        try:
            if HTTP.get(url, timeout=3).status_code == expected:
                return
        except requests.RequestException:
            pass
        time.sleep(1)
    raise AssertionError('Dependência real indisponível')


class LoginForm(HTMLParser):
    action = None
    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if tag == 'form' and attributes.get('id') == 'kc-form-login':
            self.action = attributes.get('action')


def login(origin, username, password):
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip('=')
    state = secrets.token_urlsafe(24)
    session = requests.Session()
    session.trust_env = False
    realm = origin + '/realms/argos-dev/protocol/openid-connect'
    callback = 'http://127.0.0.1:47777/callback'
    response = session.get(realm + '/auth', params=dict(client_id='argos-client', redirect_uri=callback,
        response_type='code', scope='openid', state=state, code_challenge=challenge, code_challenge_method='S256'), timeout=10)
    form = LoginForm()
    form.feed(response.text)
    require(bool(form.action), 'Formulário PKCE não disponível')
    # Só o simulador de navegador do teste aceita o cookie no HTTP loopback.
    for cookie in session.cookies:
        cookie.secure = False
    response = session.post(form.action, data=dict(username=username, password=password), allow_redirects=False, timeout=10)
    query = parse_qs(urlsplit(response.headers.get('Location', '')).query)
    require(query.get('state') == [state] and bool(query.get('code')), 'Login real não autorizado')
    response = session.post(realm + '/token', data=dict(grant_type='authorization_code', client_id='argos-client',
        redirect_uri=callback, code=query['code'][0], code_verifier=verifier), timeout=10)
    require(response.status_code == 200, 'Troca PKCE real falhou')
    return response.json()['access_token']


class Probe:
    def __init__(self, executable, api, directory, token):
        self.directory = directory
        self.output = bytearray()
        self.temp = directory/'temp'
        self.temp.mkdir(parents=True, exist_ok=True)
        process_env = os.environ.copy()
        process_env.update(TEMP=str(self.temp.resolve()), TMP=str(self.temp.resolve()))
        self.process = subprocess.Popen([str(executable)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, encoding='utf-8', env=process_env,
            creationflags=0x08000000 if os.name == 'nt' else 0)
        self._write(dict(api=api + '/api/v1', directory=str(directory)))
        require(self._read().get('ok'), 'Cliente nativo não iniciou')
        self.call('authenticate', token=token)

    def _write(self, value):
        self.process.stdin.write(json.dumps(value) + '\n')
        self.process.stdin.flush()

    def _read(self):
        result = queue.Queue()
        threading.Thread(target=lambda: result.put(self.process.stdout.readline()), daemon=True).start()
        line = result.get(timeout=25)
        require(bool(line), 'Cliente nativo encerrou sem resultado')
        self.output.extend(line.encode())
        return json.loads(line)

    def call(self, command, expected=True, **arguments):
        self._write(dict(command=command, **arguments))
        result = self._read()
        if expected is not None:
            require(bool(result.get('ok')) == expected, 'Resultado inesperado do núcleo Rust: ' + command)
        return result

    def close(self):
        if self.process.poll() is None:
            self._write(dict(command='quit'))
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=5)
        if not self.process.stderr.closed:
            self.output.extend(self.process.stderr.read().encode())
            self.process.stderr.close()


def enrollment(code):
    return dict(code=code, notice_accepted_at=datetime.now(timezone.utc).isoformat(),
        computer_id_hash=secrets.token_hex(32), hostname='T24-SYNTHETIC', windows_user='90000004', os='Windows synthetic',
        initial_state=dict(programs=[], browser_extensions=[], vscode_extensions=[], monitors=[],
                           network=dict(interfaces=[]), proxy=dict(enabled=False)))


def main():
    require(os.name == 'nt', 'Este ensaio exige o cliente Windows nativo')
    project = 'argos-t24-' + secrets.token_hex(4)
    output = ROOT / 'target' / project
    assets = output / 'assets'
    assets.mkdir(parents=True)
    env = os.environ.copy()
    for name in ['COMPOSE_FILE', 'COMPOSE_PROFILES']:
        env.pop(name, None)
    for line in (INFRA / '.env.example').read_text(encoding='utf-8').splitlines():
        if line.strip() and not line.lstrip().startswith('#') and '=' in line:
            key, value = line.split('=', 1)
            env[key] = value
    for key in list(env):
        if key in {'ARGOS_DEV_PASSWORD', 'RABBITMQ_DEFAULT_PASS'} or (key.startswith(('POSTGRES_', 'KEYCLOAK_', 'RABBITMQ_', 'MINIO_'))
            and (key.endswith('PASSWORD') or key.endswith('SECRET_KEY'))):
            env[key] = secrets.token_urlsafe(24)
    with socket.socket() as reservation:
        reservation.bind(('127.0.0.1', 0))
        oidc_port = reservation.getsockname()[1]
    env.update(T22_INFRA_ROOT=INFRA.as_posix(), T22_EVIDENCE_ROOT=(INFRA/'argos-evidence').as_posix(),
               T22_ASSETS=assets.as_posix(), T24_CLIENT_ROOT=ROOT.as_posix(), T24_OIDC_PORT=str(oidc_port),
               T24_HMAC_SECRET=base64.b64encode(secrets.token_bytes(32)).decode())
    env['T22_SIGNING_KEY'] = ec.generate_private_key(ec.SECP256R1()).private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()).decode()
    for source, target in [('postgres/init-keycloak-db.sh', 'init-keycloak-db.sh'), ('rabbitmq/provision.sh', 'rabbitmq-provision.sh'), ('minio/provision.sh', 'minio-provision.sh')]:
        (assets/target).write_bytes((INFRA/source).read_bytes().replace(b'\r\n', b'\n'))
    (assets/'oidc.conf').write_text(f'''server {{
        access_log off; error_log /dev/stderr crit;
        listen {oidc_port}; listen [::]:{oidc_port};
        location / {{ proxy_pass http://keycloak:8080; proxy_set_header Host $http_host; }}
    }}\n''', encoding='utf-8')
    (assets/'nginx.conf').write_text('''server {
        access_log off; error_log /dev/stderr crit;
        listen 8080;
        location = /api/actuator/health { proxy_pass http://api:8080/actuator/health; }
        location = /evidence/health { proxy_pass http://evidence:8082/health; }
        location /api/ { proxy_pass http://api:8080; }
        location /.well-known/ { proxy_pass http://api:8080; }
        location /evidence/ { client_max_body_size 3m; proxy_pass http://evidence:8082; }
        location / { proxy_pass http://dashboard:8080; }
    }\n''',encoding='utf-8')
    command = ['docker', 'compose', '--project-name', project, '--project-directory', str(INFRA), '--env-file', str(INFRA/'.env.example'),
        '-f', str(INFRA/'compose.yaml'), '-f', str(INFRA/'argos-evidence/tests/compose.integration.yaml'), '-f', str(ROOT/'tests/t24/compose.integration.yaml')]

    def compose(*args, capture=False, check=True):
        return subprocess.run(command+list(args), env=env, check=check, capture_output=capture, text=True, encoding='utf-8', errors='replace')

    def port(service, inside):
        return 'http://' + compose('port', service, str(inside), capture=True).stdout.strip()

    probes = []
    http_fault = None
    print(json.dumps(dict(project=project, status='STARTED')), flush=True)
    try:
        subprocess.run(['cargo', 'build', '-p', 'argos-client', '--example', 'protocol_probe', '--locked'], cwd=ROOT, check=True)
        executable = ROOT/'target/debug/examples/protocol_probe.exe'
        compose('config', '--quiet')
        compose('build', 'api', 'evidence', 'dashboard', 'minio', 'minio-init', 'rabbitmq-init')
        compose('up', '-d', 'postgres', 'rabbitmq', 'rabbitmq-init', 'minio', 'minio-init', 'keycloak', 'amqp-fault', 'api', 'oidc', 'evidence', 'dashboard', 'proxy')
        api = port('proxy', 8080)
        http_fault = FaultHttp(api)
        client_api = http_fault.url
        fault = port('amqp-fault', 8088)
        issuer = f'http://localhost:{oidc_port}'
        wait(api + '/api/actuator/health')
        wait(issuer + '/realms/argos-dev/.well-known/openid-configuration')
        wait(api + '/evidence/health')
        wait(api + '/')
        emit('ambiente-real-cliente-Windows-API-IAM-banco-broker-MinIO-evidencias-dashboard-proxy')
        teacher = login(issuer, 'professor-a', env['ARGOS_DEV_PASSWORD'])
        token = login(issuer, 'participante-1', env['ARGOS_DEV_PASSWORD'])
        emit('login-real-Authorization-Code-PKCE-com-issuer-unico-sem-alterar-realm')

        def request(method, path, body=None, expected=200):
            response = HTTP.request(method, api+'/api/v1'+path, json=body, headers={'Authorization': 'Bearer '+teacher}, timeout=15)
            require(response.status_code == expected, f'API do professor recusou {method} {path}')
            return response.json() if response.content else None

        def new_session():
            presets = request('GET', '/presets')
            return request('POST', '/sessions', dict(title='T24 synthetic', class_group='T24',
                deadline=(datetime.now(timezone.utc)+timedelta(hours=1)).isoformat(), preset_id=presets[0]['id']), expected=201)

        def events(session):
            return request('GET', '/sessions/'+session['id']+'/events?size=200')['items']

        def await_event(session, event_id, timeout=20):
            until = time.monotonic()+timeout
            while time.monotonic()<until:
                rows = events(session)
                if any(row['id'] == event_id for row in rows):
                    return rows
                time.sleep(.2)
            raise AssertionError('Evento nativo não apareceu na consulta real')

        def record(probe, title='Synthetic document'):
            return probe.call('record', type='window_focus_changed', data=dict(window_title=title, large_integer=9007199254740993, negative_zero=-0.0, nested={'\ufb33': 1, '😀': 2}))

        def drain(probe, timeout=25):
            until=time.monotonic()+timeout
            while time.monotonic()<until:
                result=probe.call('flush', expected=None)
                require(result.get('ok') or (result.get('kind')=='api' and result.get('http') in (0,429,502,503)), 'Falha não transitória na drenagem: '+str(result.get('kind'))+'/'+str(result.get('http')))
                if probe.call('view')['pending']==0:
                    return
                time.sleep(.4)
            raise AssertionError('Retentativa não esvaziou pendências')

        session = new_session()
        first = Probe(executable, client_api, output/'first', token)
        probes.append(first)
        invalid=first.call('enroll', request=enrollment('ZZZZZZ'), expected=False)
        require(invalid['http']==422, 'Código inválido não foi recusado')
        joined=first.call('enroll', request=enrollment(session['code']))['enrollment']
        request('POST', '/participations/'+joined['participation_id']+'/approve')
        first.call('heartbeat')
        require(first.call('view')['status']=='Waiting' and first.call('view')['pending']==0, 'Monitoramento antes do início')
        first.call('record', expected=False, type='window_focus_changed', data={})
        emit('ingresso-nativo-422-201-aprovado-antes-do-inicio-sem-monitorar')
        request('POST', '/sessions/'+session['id']+'/start')
        first.call('heartbeat')
        require(first.call('view')['blacklist_version']>0, 'Blacklist real não verificada pelo Rust')
        original=record(first)
        first.call('flush')
        rows=await_event(session, original['id'])
        require(not any(row['type']=='event_chain_broken' for row in rows), 'HMAC Rust recusado pelo consumidor Java')
        emit('blacklist-ES256-real-e-eventos-HMAC-nativos-consumidos-e-consultados-por-HTTP')

        queued_old=record(first, 'Pending on old computer')
        second=Probe(executable, client_api, output/'second', token)
        probes.append(second)
        switched=second.call('enroll', request=enrollment(session['code']))['enrollment']
        second.call('heartbeat')
        require(second.call('view')['status']=='Waiting', 'Troca pendente autorizou coleta')
        second.call('record', expected=False, type='window_focus_changed', data={})
        request('POST', '/participations/'+switched['participation_id']+'/connections/'+switched['connection_id']+'/authorize')
        first.call('heartbeat', expected=False)
        require(first.call('view')['status']=='Replaced', 'Conexão antiga não revogada')
        require(first.call('view')['pending']==1, 'Pendência da conexão antiga foi perdida')
        second.call('heartbeat')
        require(second.call('view')['status']=='Monitoring', 'Nova conexão não autorizada')
        second.call('flush')
        emit('troca-real-nova-conexao-pendente-antiga-substituida-sem-migrar-pendencias')

        http_fault.mode='bad_signature'
        second.call('heartbeat')
        require(second.call('view')['blacklist_version']>0, 'Rejeição apagou a última lista válida')
        second.call('flush')
        until=time.monotonic()+15
        while time.monotonic()<until:
            if any(row['type']=='client_tampering_detected' and row.get('data',{}).get('reason')=='blacklist_signature_invalid' for row in events(session)):
                break
            time.sleep(.2)
        else:
            raise AssertionError('Rejeição nativa não gerou alerta real')
        http_fault.mode='pass'
        emit('blacklist-real-adulterada-no-proxy-de-teste-rejeitada-alerta-HMAC-persistido')

        throttled=record(second,'Synthetic HTTP 429 response')
        http_fault.mode='rate_limit'
        require(second.call('flush',expected=False)['http']==429,'429 não exercitado')
        require(second.call('flush')['sent']==0,'Retry-After ignorado')
        http_fault.mode='pass'
        time.sleep(2.2)
        drain(second)
        await_event(session,throttled['id'])
        emit('429-injetado-no-transporte-Retry-After-respeitado-evento-enviado-a-API-real')

        before=record(second, 'Broker interruption')
        compose('stop', '--timeout', '10', 'rabbitmq')
        failed=second.call('flush', expected=False)
        require(failed['http']==503 and second.call('view')['pending']>0, 'Broker fora não preservou fila')
        compose('start', 'rabbitmq')
        time.sleep(12)
        drain(second)
        await_event(session, before['id'])
        emit('MQ-007-broker-real-parado-503-fila-duravel-e-reenvio')

        confirmation=record(second, 'Real publisher confirm suppressed')
        HTTP.get(fault+'/drop/on', timeout=5).raise_for_status()
        failed=second.call('flush', expected=False)
        stats=HTTP.get(fault+'/', timeout=5).json()
        require(failed['http']==503 and stats['dropped']>0, 'Não foi suprimido um publisher confirm real')
        require(second.call('view')['pending']>0, '503 sem confirm removeu evento')
        HTTP.get(fault+'/drop/off', timeout=5).raise_for_status()
        time.sleep(11)
        drain(second)
        rows=await_event(session, confirmation['id'])
        require(sum(row['id']==confirmation['id'] for row in rows)==1, 'Reenvio duplicou evento')
        emit('MQ-010-basic-ack-real-suprimido-503-idempotencia-apos-retentativa', dropped=stats['dropped'])

        pending=record(second, 'Pending across native process restart')
        second.close()
        second=Probe(executable, client_api, output/'second', token)
        probes.append(second)
        second.call('record', expected=False, type='window_focus_changed', data={})
        second.call('heartbeat')
        require(second.call('view')['connection_id']==switched['connection_id'], 'Reinício trocou a conexão')
        drain(second)
        rows=await_event(session, pending['id'])
        require(not any(row['type']=='event_chain_broken' for row in rows), 'Reinício normal produziu falso alerta HMAC/lacuna')
        emit('reinicio-do-processo-nativo-mesma-conexao-nova-chave-pendencias-sem-falso-alerta')

        # Chaves derivadas pelo verificador do teste, sem pedir outra entrega à conexão.
        key_material=[]
        for row in rows:
            if row['type']=='hmac_key_reissued' and row['connection_id']==switched['connection_id']:
                material=('argos-hmac-key/v1\n'+switched['connection_id']+'\n'+row['id']).encode()
                key=hmac.new(base64.b64decode(env['T24_HMAC_SECRET']), material, hashlib.sha256).digest()
                key_material += [key, base64.b64encode(key), key.hex().encode()]
        require(bool(key_material), 'Entregas HMAC não encontradas para auditoria')
        needles = variants(key_material + [token.encode()])
        require(second.call('view')['status']=='Monitoring', 'Auditoria fora da sessão autorizada')
        live_files = audit_files(output/'second', needles)
        registry = audit_registry(needles)
        require(live_files['matches']==0 and registry['matches']==0, 'Segredo sintético persistido durante sessão')
        require(not any(needle in second.output for needle in needles), 'Segredo sintético encontrado na saída do cliente')
        require(second.call('view')['status']=='Monitoring', 'Auditoria interrompeu autorização')
        second.close()
        closed_files = audit_files(output/'second', needles)
        require(closed_files['matches']==0, 'Segredo sintético persistido ao encerrar cliente')
        require(not any(needle in second.output for needle in needles), 'Segredo sintético encontrado em diagnóstico do cliente')
        complete = live_files['complete'] and closed_files['complete'] and registry['complete']
        emit('CT-089-chave-HMAC-e-bearer-ausentes-na-fila-temporarios-saida-e-Registro',
            'PASS' if complete else 'BLOCKED', active_files=live_files, closed_files=closed_files,
            registry=registry, scope='HKCU-completo-e-chaves-Argos-HKLM;TEMP-TMP-do-processo-isolados')
        second=Probe(executable, client_api, output/'second', token)
        probes.append(second)
        second.call('heartbeat')
        drain(second)

        presence_before = {row['id'] for row in events(session)}
        connection_before = second.call('view')['connection_id']
        compose('pause', 'proxy')
        pause_started = time.monotonic()
        failed=second.call('heartbeat', expected=False)
        require(failed['http']==0, 'Falha de transporte não foi exercitada')
        offline=record(second, 'Client-to-API transport unavailable')
        while time.monotonic() - pause_started < 60:
            time.sleep(1)
        outage_seconds = time.monotonic() - pause_started
        compose('unpause', 'proxy')
        wait(api+'/api/actuator/health')
        second.call('heartbeat')
        drain(second)
        rows=await_event(session, offline['id'])
        until=time.monotonic()+15
        while time.monotonic()<until:
            presence=[row for row in rows if row['id'] not in presence_before and row['connection_id']==connection_before]
            lost=[row for row in presence if row['type']=='participant_disconnected']
            back=[row for row in presence if row['type']=='participant_reconnected']
            if lost and back:
                break
            time.sleep(.2)
            rows=events(session)
        require(len(lost)==1 and len(back)==1, 'Par central de desconexão/retorno não comprovado')
        disconnected,reconnected=lost[0],back[0]
        for row in [disconnected,reconnected]:
            require(row['origin']=='server' and row.get('sequence') is None and row.get('blacklist_item') is None
                and row.get('blacklist_version') is None, 'Presença central com campos de evento do cliente')
        require(disconnected['classification']=='alert' and reconnected['classification']=='record', 'Classificação de presença incorreta')
        last_seen=datetime.fromisoformat(disconnected['data']['last_seen_at'].replace('Z','+00:00'))
        lost_at=datetime.fromisoformat(disconnected['occurred_at'].replace('Z','+00:00'))
        back_at=datetime.fromisoformat(reconnected['occurred_at'].replace('Z','+00:00'))
        require(abs((lost_at-last_seen).total_seconds()-15)<.001 and back_at>lost_at, 'Intervalo de presença central incoerente')
        require(reconnected['data']=={}, 'Retorno central com dados inesperados')
        require(second.call('view')['connection_id']==connection_before, 'Retorno exigiu nova conexão')
        participation=request('GET','/sessions/'+session['id']+'/participations')
        require(any(row['id']==switched['participation_id'] and row['status']=='approved' for row in participation), 'Queda alterou aprovação da participação')
        emit('CT-030-queda-real-60s-mesma-conexao-fila-e-par-central-desconexao-retorno',
            outage_seconds=round(outage_seconds,3), server_disconnected=disconnected['id'], server_reconnected=reconnected['id'])

        compose('stop', '--timeout', '10', 'keycloak')
        second.call('heartbeat')
        still_active=record(second, 'Keycloak unavailable with valid token')
        drain(second)
        await_event(session, still_active['id'])
        emit('CT-098-IAM-real-parado-monitoramento-e-envio-com-token-ja-validado')
        second.call('authenticate', token=token, expires_in=-1)
        require(second.call('view')['login_required'], 'Login expirado não sinalizado')
        expired_event=record(second, 'Access token expired in client')
        require(second.call('flush', expected=False)['kind']=='login', 'Token vencido usado para enviar')
        compose('start', 'keycloak')
        wait(issuer+'/realms/argos-dev/.well-known/openid-configuration')
        renewed=login(issuer,'participante-1',env['ARGOS_DEV_PASSWORD'])
        second.call('authenticate', token=renewed)
        second.call('heartbeat')
        drain(second)
        await_event(session, expired_event['id'])
        emit('CT-099-estado-de-expiracao-injetado-no-cliente-novo-login-real-preserva-conexao-e-fila')

        # Ataque somente ao SQLite sintético, com o processo fechado.
        removed=record(second, 'Synthetic tail removal')
        second.close()
        with sqlite3.connect(output/'second/events.sqlite3') as database:
            database.execute('DELETE FROM events WHERE id=?',(removed['id'],))
        second=Probe(executable, client_api, output/'second', renewed)
        probes.append(second)
        second.call('heartbeat')
        after_removal=record(second,'Counter must not regress')
        require(after_removal['sequence']>removed['sequence'], 'Contador regrediu após remoção')
        drain(second)
        until=time.monotonic()+80
        while time.monotonic()<until:
            rows=events(session)
            if any(row['type']=='event_chain_broken' and row.get('data',{}).get('reason')=='sequence_gap' for row in rows):
                break
            time.sleep(2)
        else:
            raise AssertionError('Lacuna real não sinalizada após prazo do consumidor')
        emit('CT-097-remocao-do-fim-SQLite-contador-independente-lacuna-real-detectada')

        final=record(second,'Occurred before session end')
        request('POST','/sessions/'+session['id']+'/end')
        second.call('heartbeat')
        second.call('record',expected=False,type='window_focus_changed',data={})
        drain(second)
        await_event(session,final['id'])
        emit('CT-095-fim-revoga-novos-eventos-pendencias-anteriores-aceitas-depois')

        deadline_session=new_session()
        deadline_probe=Probe(executable,client_api,output/'deadline',renewed)
        probes.append(deadline_probe)
        join=deadline_probe.call('enroll',request=enrollment(deadline_session['code']))['enrollment']
        request('POST','/participations/'+join['participation_id']+'/approve')
        request('POST','/sessions/'+deadline_session['id']+'/start')
        request('PATCH','/sessions/'+deadline_session['id']+'/deadline',dict(deadline=(datetime.now(timezone.utc)+timedelta(seconds=4)).isoformat()))
        deadline_probe.call('heartbeat')
        deadline_probe.call('start_sender')
        compose('pause','proxy')
        time.sleep(5)
        result=deadline_probe.call('record',expected=False,type='window_focus_changed',data={})
        require(result['kind']=='unauthorized','Prazo offline não encerrou autorização')
        emit('NFR-24-prazo-central-atingido-sem-caminho-HTTP-bloqueia-nova-coleta')

        emit('CT-031-reboot-real-e-retomada-offline-com-tempo-confiavel','BLOCKED',reason='Exige-Windows-de-teste-e-integracao-T32')
        emit('protecao-da-conta-de-servico-e-rollback-integral-da-fila','BLOCKED',reason='T32-fora-do-escopo')
        emit('CT-099-expiracao-natural-do-JWT-5h','BLOCKED',reason='Injetado-estado-de-expiracao-do-cliente-sem-alterar-realm')
        emit('inventario-real-em-Windows-sintetico','BLOCKED',reason='Ensaio-usa-snapshot-sintetico-para-nao-enviar-metadados-da-maquina-do-usuario')
        emit('capturas-T25-e-relatorios-completos','BLOCKED',reason='Fora-do-escopo-ou-aplicacao-ainda-indisponivel')
    finally:
        for probe in probes:
            probe.close()
        if http_fault:
            http_fault.close()
        (output/'results.jsonl').write_text(''.join(json.dumps(row,ensure_ascii=True)+'\n' for row in ROWS),encoding='utf-8')
        compose('unpause','proxy',check=False,capture=True)
        compose('stop','--timeout','30',check=False)
        print(json.dumps(dict(project=project,volumes='preserved')),flush=True)


if __name__=='__main__':
    try:
        main()
    except Exception as error:
        print(json.dumps(dict(status='FAIL',error_type=type(error).__name__,reason=str(error) if isinstance(error,AssertionError) else 'Verificar-etapa-sem-imprimir-credenciais')),flush=True)
        sys.exit(1)
