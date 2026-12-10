"""Ensaio autorizado em HTTPS com contas de teste e o nucleo Rust real.

Recebe um JSON pelo stdin com teacher/participant, cada um com username/password.
Credenciais e tokens ficam em memoria; o relatorio contem apenas verificacoes.
Cria e encerra uma sessao propria. Nao coleta tela/inventario, nao muda o Windows,
nao publica releases e nao acessa a fila do usuario instalado.
"""
import argparse
import base64
from datetime import datetime, timedelta, timezone
import hashlib
import getpass
from html.parser import HTMLParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import sys
import time
from urllib.parse import parse_qs, urlencode, urlsplit
import webbrowser

import requests

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tests' / 't24'))
sys.path.insert(0, str(ROOT / 'tests' / 't32'))
from run_real_api import Probe, enrollment, require  # noqa: E402
from run_real_exit import Network  # noqa: E402
from secret_audit import audit_files, variants  # noqa: E402

WINDOWS_USER = 'T32-SYNTHETIC'


class LoginForm(HTMLParser):
    action = None

    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if tag == 'form' and attributes.get('id') == 'kc-form-login':
            self.action = attributes.get('action')


def login(origin, credentials, role):
    issuer = origin + '/auth/realms/argos'
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip('=')
    state = secrets.token_urlsafe(24)
    callback = 'http://127.0.0.1:47777/callback'
    with requests.Session() as session:
        session.trust_env = False
        metadata = session.get(issuer + '/.well-known/openid-configuration', timeout=15)
        require(metadata.status_code == 200 and metadata.json().get('issuer') == issuer, 'Emissor OIDC incorreto')
        endpoints = metadata.json()
        for name in ('authorization_endpoint', 'token_endpoint'):
            require(endpoints[name].startswith(issuer + '/'), 'Endpoint OIDC fora do emissor autorizado')
        response = session.get(endpoints['authorization_endpoint'], params=dict(
            client_id='argos-client', redirect_uri=callback, response_type='code', scope='openid',
            state=state, code_challenge=challenge, code_challenge_method='S256'), timeout=15)
        form = LoginForm()
        form.feed(response.text)
        require(bool(form.action) and form.action.startswith(issuer + '/'), 'Formulario PKCE local indisponivel')
        response = session.post(form.action, data=dict(username=credentials['username'], password=credentials['password']),
                                allow_redirects=False, timeout=15)
        location = urlsplit(response.headers.get('Location', ''))
        query = parse_qs(location.query)
        require(response.status_code in (302, 303) and location.scheme == 'http' and location.hostname == '127.0.0.1'
                and query.get('state') == [state] and bool(query.get('code')), 'Login PKCE de ' + role + ' nao autorizado')
        response = session.post(endpoints['token_endpoint'], data=dict(
            grant_type='authorization_code', client_id='argos-client', redirect_uri=callback,
            code=query['code'][0], code_verifier=verifier), timeout=15)
        require(response.status_code == 200, 'Troca PKCE falhou para ' + role)
        token = response.json()['access_token']
        claims = json.loads(base64.urlsafe_b64decode(token.split('.')[1] + '==='))
        require(claims.get('iss') == issuer and claims.get('azp') == 'argos-client'
                and role in claims.get('realm_access', {}).get('roles', []), 'Papel ou client incorreto')
        return token


def browser_login(origin, expected_username):
    issuer = origin + '/auth/realms/argos'
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip('=')
    state = secrets.token_urlsafe(24)
    received = {}

    class Callback(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def do_GET(self):
            target = urlsplit(self.path)
            query = parse_qs(target.query)
            valid = (target.path == '/callback' and len(query.get('state', [])) == 1
                     and secrets.compare_digest(query['state'][0], state))
            if valid and len(query.get('code', [])) == 1:
                received['code'] = query['code'][0]
            elif valid:
                received['error'] = True
            message = b'Login recebido. Volte ao ARGOS/Codex.' if valid else b'Retorno de login invalido.'
            self.send_response(200 if valid else 400)
            self.send_header('Content-Type', 'text/plain; charset=utf-8')
            self.send_header('Cache-Control', 'no-store')
            self.send_header('Content-Length', str(len(message)))
            self.end_headers()
            self.wfile.write(message)

    with requests.Session() as session, ThreadingHTTPServer(('127.0.0.1', 0), Callback) as server:
        session.trust_env = False
        server.timeout = 1
        server.daemon_threads = True
        callback = f'http://127.0.0.1:{server.server_port}/callback'
        metadata = session.get(issuer + '/.well-known/openid-configuration', timeout=15)
        require(metadata.status_code == 200 and metadata.json().get('issuer') == issuer, 'Emissor OIDC incorreto')
        endpoints = metadata.json()
        require(all(endpoints[name].startswith(issuer + '/') for name in ('authorization_endpoint', 'token_endpoint')),
                'Endpoint OIDC fora do emissor autorizado')
        authorization = endpoints['authorization_endpoint'] + '?' + urlencode(dict(
            client_id='argos-client', redirect_uri=callback, response_type='code', scope='openid',
            state=state, code_challenge=challenge, code_challenge_method='S256', kc_idp_hint='suap', prompt='login'))
        require(webbrowser.open(authorization, new=2), 'Nao foi possivel abrir o navegador para o SUAP')
        print(json.dumps(dict(status='waiting_for_participant_browser_login')), flush=True)
        deadline = time.monotonic() + 300
        while not received and time.monotonic() < deadline:
            server.handle_request()
        require(bool(received.get('code')), 'Login SUAP nao concluido no navegador')
        response = session.post(endpoints['token_endpoint'], data=dict(
            grant_type='authorization_code', client_id='argos-client', redirect_uri=callback,
            code=received.pop('code'), code_verifier=verifier), timeout=15)
        require(response.status_code == 200, 'Troca PKCE do SUAP falhou')
        token = response.json()['access_token']
        claims = json.loads(base64.urlsafe_b64decode(token.split('.')[1] + '==='))
        require(claims.get('iss') == issuer and claims.get('azp') == 'argos-client'
                and 'participante' in claims.get('realm_access', {}).get('roles', []), 'Papel ou client incorreto no SUAP')
        require(expected_username in (claims.get('preferred_username'), claims.get('matricula')),
                'Conta autenticada difere do participante de teste informado')
        return token


class CoordinatedProbe(Probe):
    def __init__(self, executable, api, directory, lock, token=None):
        self.directory = directory
        self.output = bytearray()
        self.temp = directory / 'temp'
        self.temp.mkdir(parents=True, exist_ok=True)
        environment = os.environ.copy()
        environment.update(TEMP=str(self.temp), TMP=str(self.temp))
        self.process = subprocess.Popen([str(executable)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, encoding='utf-8', env=environment,
            creationflags=0x08000000 if os.name == 'nt' else 0)
        self._write(dict(api=api + '/api/v1', directory=str(directory), update_lock=str(lock), windows_user=WINDOWS_USER))
        require(self._read().get('ok'), 'Adaptador coordenado nao iniciou')
        if token:
            self.call('authenticate', token=token)


def check_cleanup(directory):
    database = directory / 'events.sqlite3'
    with sqlite3.connect(database.resolve().as_uri() + '?mode=ro', uri=True) as connection:
        counts = {name: connection.execute('SELECT COUNT(*) FROM ' + name).fetchone()[0]
                  for name in ('events', 'evidences', 'stream_state')}
        ended = all(json.loads(row[0]).get('ended') for row in connection.execute('SELECT context FROM stream_state'))
    wal = directory / 'events.sqlite3-wal'
    markers = (b'T32 synthetic before offline', b'T32 synthetic offline restart', b'T32 synthetic online again')
    remains = any(marker in file.read_bytes() for file in directory.glob('events.sqlite3*')
                  if file.is_file() for marker in markers)
    result = dict(counts=counts, ended=ended, wal_bytes=wal.stat().st_size if wal.exists() else 0,
                  payload_markers_in_sqlite_or_wal=remains)
    require(counts == dict(events=0, evidences=0, stream_state=1) and ended and result['wal_bytes'] == 0 and not remains,
            'Limpeza nao esvaziou eventos, evidencias, WAL ou conteudo confirmado')
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--participant-browser', action='store_true')
    args = parser.parse_args()
    output = args.output.resolve()
    require(not output.exists(), 'Use uma pasta de resultado nova para preservar evidencias anteriores')
    output.mkdir(parents=True)
    report = dict(status='running', checked_at_utc=datetime.now(timezone.utc).isoformat(), checks=[])
    # No terminal, getpass evita eco; em um pipe, nada e exibido pelo leitor.
    credentials = json.loads(getpass.getpass('Credenciais de teste (entrada oculta): ')
                             if sys.stdin.isatty() else sys.stdin.readline())
    origin = 'https://argos.murlok.dev'
    lock = Path(os.environ['ProgramData']) / 'Argos' / 'update.lock'
    executable = ROOT / 'target' / 'release' / 'examples' / 'protocol_probe.exe'
    probes = []
    network = None
    session_data = None
    teacher = None
    secret_values = [account['password'].encode() for account in credentials.values() if account.get('password')]
    http = requests.Session()
    http.trust_env = False

    def passed(name):
        report['checks'].append(dict(name=name, passed=True))
        print(json.dumps(dict(check=name, status='passed')), flush=True)

    def api(method, path, body=None, expected=(200,)):
        response = http.request(method, origin + '/api/v1' + path, json=body,
                                headers={'Authorization': 'Bearer ' + teacher}, timeout=15)
        require(response.status_code in expected, f'API recusou {method} {path.split("?")[0]}: HTTP {response.status_code}')
        return response.json() if response.content and 'json' in response.headers.get('Content-Type', '') else response.content

    def rows():
        return api('GET', '/sessions/' + session_data['id'] + '/events?size=200')['items']

    def until(check, message, timeout=45):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            result = check()
            if result:
                return result
            time.sleep(1)
        raise AssertionError(message)

    try:
        teacher = login(origin, credentials['teacher'], 'professor')
        passed('login_PKCE_professor')
        participant = (browser_login(origin, credentials['participant']['username']) if args.participant_browser
                       else login(origin, credentials['participant'], 'participante'))
        secret_values.extend((teacher.encode(), participant.encode()))
        passed('login_PKCE_participante')
        jwks = http.get(origin + '/.well-known/jwks.json', timeout=15)
        require(jwks.status_code == 200 and jwks.headers.get('Content-Type', '').startswith('application/json')
                and len(jwks.json().get('keys', [])) > 0, 'JWKS publico invalido')
        passed('JWKS_publico_JSON')
        page = api('GET', '/presets?author=system&size=1')
        require(isinstance(page, dict) and isinstance(page.get('items'), list), 'Resposta de presets fora do OpenAPI atual')
        presets = page['items']
        require(bool(presets), 'Sem preset de sistema para a sessao sintetica')
        session_data = api('POST', '/sessions', dict(title='T32 MSI SYNTHETIC ' + secrets.token_hex(4),
            class_group='T32-HOMOLOGACAO', deadline=(datetime.now(timezone.utc) + timedelta(minutes=20)).isoformat(),
            preset_id=presets[0]['id']), expected=(201,))
        report['session_id'] = session_data['id']
        network = Network(origin)
        probe = CoordinatedProbe(executable, network.url, output / 'queue', lock, participant)
        probes.append(probe)
        request = enrollment(session_data['code'])
        request.update(hostname='T32-MSI-SYNTHETIC', windows_user=WINDOWS_USER, os='Windows synthetic')
        joined = probe.call('enroll', request=request)['enrollment']
        api('POST', '/participations/' + joined['participation_id'] + '/approve')
        api('POST', '/sessions/' + session_data['id'] + '/start')
        probe.call('heartbeat')
        view = probe.call('view')
        require(view['status'] == 'Monitoring' and view['blacklist_version'] > 0, 'Monitoramento ou blacklist verificada indisponivel')
        report['blacklist_version'] = view['blacklist_version']
        passed('ingresso_heartbeat_e_blacklist_verificada_pelo_Rust')
        event = probe.call('record', type='window_focus_changed', data={'window_title': 'T32 synthetic before offline'})
        image = probe.call('record_print', type='debugger_attached', data={}, seed=32)
        require(bool(image.get('evidence_id')) and image['size'] > 0, 'Alerta nao gerou print sintetico')
        network.online = False
        failed = probe.call('leave', expected=False)
        require(failed['kind'] == 'api' and failed['http'] == 0 and probe.call('view')['status'] == 'Monitoring',
                'Saida sem rede alterou o monitoramento')
        passed('saida_sem_rede_preserva_monitoramento')
        probe.close()
        probe = CoordinatedProbe(executable, network.url, output / 'queue', lock)
        probes.append(probe)
        require(probe.call('resume_offline', windows_user=WINDOWS_USER)['resumed'], 'Nao retomou sem rede')
        unsigned = probe.call('record', type='window_focus_changed', data={'window_title': 'T32 synthetic offline restart'})
        require(unsigned['hmac'] is None and unsigned['sequence'] > image['sequence'], 'Sequencia ou HMAC offline incorreto')
        passed('reinicio_do_adaptador_sem_rede_e_sequencia_continua')
        network.online = True
        probe.call('authenticate', token=participant)
        probe.call('heartbeat')
        signed = probe.call('record', type='window_focus_changed', data={'window_title': 'T32 synthetic online again'})
        require(bool(signed['hmac']) and signed['sequence'] > unsigned['sequence'], 'Nova chave HMAC indisponivel')

        def flush():
            probe.call('flush', expected=None)
            return probe.call('view')['pending'] == 0

        until(flush, 'Eventos nao sairam da fila')
        ids = {item['id'] for item in (event, image, unsigned, signed)}
        received = until(lambda: (found if ids.issubset({row['id'] for row in found}) else None)
                         if (found := rows()) else None, 'Eventos sinteticos nao chegaram')
        require(any(row['type'] == 'client_restarted_offline' for row in received), 'API nao registrou retomada offline')
        passed('eventos_online_offline_aceitos_e_retomada_registrada_na_API')
        until(lambda: probe.call('flush_prints')['sent'] > 0, 'Print sintetico nao saiu da fila')

        def evidence_received():
            return next((row for row in rows() if row['id'] == image['id'] and row.get('evidence')
                         and row['evidence']['status'] == 'received'), None)

        until(evidence_received, 'API nao confirmou recebimento da imagem', timeout=90)
        content = api('GET', '/evidence/' + image['evidence_id'] + '/content')
        require(content[:3] == b'\xff\xd8\xff' and hashlib.sha256(content).hexdigest() == image['evidence_sha256'],
                'Imagem recebida difere do JPEG sintetico enviado')
        report['synthetic_jpeg_bytes'] = len(content)
        passed('evidencia_sintetica_aceita_e_SHA256_conferido')
        probe.call('leave')
        require(probe.call('view')['status'] == 'Finished', 'Cliente nao terminou depois da saida')
        refused = probe.call('record', expected=False, type='window_focus_changed', data={'window_title': 'T32 synthetic after end'})
        require(refused['kind'] == 'unauthorized', 'Coleta permitida depois do fim')
        until(lambda: any(row['type'] == 'participant_left' for row in rows()), 'Saida nao registrada na API')
        passed('saida_online_confirmada_e_coleta_posterior_recusada')
        require(probe.call('view')['pending'] == probe.call('view')['pending_prints'] == 0, 'Fila ainda possui pendencias')
        probe.call('purge')
        probe.close()
        report['cleanup'] = check_cleanup(output / 'queue')
        needles = variants(secret_values)
        audit = audit_files(output, needles)
        require(audit['complete'] and audit['matches'] == 0, 'Auditoria de credenciais e tokens em disco falhou')
        require(all(not any(needle in probe.output for needle in needles) for probe in probes), 'Adaptador imprimiu segredo')
        report['secret_audit'] = audit
        passed('limpeza_e_ausencia_de_credenciais_tokens_nos_artefatos')
        report['status'] = 'passed'
    except Exception as error:
        report['status'] = 'failed'
        report['error_type'] = type(error).__name__
        if isinstance(error, AssertionError):
            report['failed_check'] = str(error)
        print(json.dumps(dict(status='failed', error_type=type(error).__name__,
                              failed_check=report.get('failed_check'))), flush=True)
    finally:
        for probe in probes:
            probe.close()
        if network:
            network.close()
        if session_data and teacher:
            try:
                api('POST', '/sessions/' + session_data['id'] + '/end', expected=(200, 204, 409))
                report['synthetic_session_ended'] = True
            except Exception:
                report['synthetic_session_ended'] = False
                report['status'] = 'failed'
        http.close()
        (output / 'results.json').write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    return 0 if report['status'] == 'passed' else 1


if __name__ == '__main__':
    sys.exit(main())
