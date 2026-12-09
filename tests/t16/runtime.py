"""Interoperabilidade T16 com API/Keycloak/RabbitMQ/PostgreSQL reais.

Somente dados sintéticos. A chave do heartbeat nunca sai da memória/stdin.
Este adaptador de teste não implementa T24 nem coleta dados da máquina.
"""
from datetime import datetime, timedelta, timezone
import json
import os
import re
import secrets
import subprocess
import time
from uuid import uuid4
import xml.etree.ElementTree as ET
from pathlib import Path

import evidence_helpers as helpers
import psycopg
from psycopg.rows import dict_row


def emit(name, **details):
    print(json.dumps({'test': name, 'status': 'PASS', **details}), flush=True)


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def sign(key, previous, event):
    result = subprocess.run(['/usr/local/bin/sign-event'], input=json.dumps({
        'key_base64': key, 'previous_hmac': previous, 'event': event,
    }), text=True, capture_output=True, check=False)
    require(result.returncode == 0, 'Assinador Rust recusou a fixture de teste')
    signature = result.stdout.strip()
    require(re.fullmatch('[0-9a-f]{64}', signature) is not None, 'Saída de assinatura inválida')
    return signature


def heartbeat(enrolled, access):
    return helpers.api('POST', '/connections/' + enrolled['connection_id'] + '/heartbeat', access,
        {'last_sequence': 0, 'blacklist_version': 0, 'has_credentials': False}).json()


def main():
    reports = list(Path('/tests/java-results').glob('TEST-*.xml'))
    require(bool(reports), 'Relatórios Java não encontrados')
    tests = 0
    for report in reports:
        suite = ET.parse(report).getroot()
        require(int(suite.get('errors', '0')) == 0 and int(suite.get('failures', '0')) == 0,
                'Teste de contrato Java falhou')
        tests += int(suite.get('tests', '0'))
    emit('contrato-Java-vetor-forma-canonica-JSON', tests=tests)

    vector = json.loads(Path('/tests/vetor-hmac.json').read_text(encoding='utf-8'))
    previous = '0' * 64
    for case in vector['casos']:
        previous = sign(vector['chave_base64'], previous, case['evento'])
        require(previous == case['hmac'], 'Executável Rust divergiu do vetor normativo')
    emit('executavel-Rust-reproduz-os-tres-HMACs-normativos')

    helpers.wait(helpers.API + '/actuator/health')
    helpers.wait(helpers.EVIDENCE + '/health')
    helpers.req('GET', helpers.PROXY + '/', expected=200)
    emit('ambiente-real-API-IAM-banco-broker-objetos-evidencias-dashboard-proxy')
    teacher = helpers.login('professor-a')
    access = helpers.login('participante-1')
    presets = helpers.api('GET', '/presets', teacher).json()
    require(isinstance(presets, list) and bool(presets), 'Presets reais indisponíveis')
    session = helpers.api('POST', '/sessions', teacher, {
        'title': 'Compatibilidade T16 sintética', 'class_group': 'T16',
        'deadline': (datetime.now(timezone.utc) + timedelta(hours=1)).isoformat(),
        'preset_id': presets[0]['id'],
    }, expected=201).json()
    enrolled = helpers.api('POST', '/enrollments', access, {
        'code': session['code'], 'notice_accepted_at': datetime.now(timezone.utc).isoformat(),
        'computer_id_hash': secrets.token_hex(32), 'hostname': 'T16-SYNTHETIC',
        'windows_user': '90000004', 'os': 'Windows sintético',
        'initial_state': {'programs': [], 'browser_extensions': [], 'vscode_extensions': [],
                          'monitors': [], 'network': {'interfaces': []}, 'proxy': {'enabled': False}},
    }, expected=201).json()
    helpers.api('POST', '/participations/' + enrolled['participation_id'] + '/approve', teacher)
    before_start = heartbeat(enrolled, access)
    require(not before_start.get('hmac_key') and not before_start.get('proof_token'),
            'A API entregou credenciais antes de iniciar a sessão')
    emit('sessao-criada-mesmo-aprovado-nao-recebe-chave-de-monitoramento')
    helpers.api('POST', '/sessions/' + session['id'] + '/start', teacher)
    state = heartbeat(enrolled, access)
    require(state['session_status'] == 'in_progress' and state['participation_status'] == 'approved',
            'Heartbeat não autorizou a participação real')
    key = state['hmac_key']
    emit('OIDC-PKCE-ingresso-aprovacao-inicio-heartbeat-reais')

    def event(sequence, title):
        return {
            'id': str(uuid4()), 'connection_id': enrolled['connection_id'], 'sequence': sequence,
            'occurred_at': datetime.now(timezone.utc).isoformat(),
            'type': 'window_focus_changed', 'classification': 'record',
            'blacklist_version': state['blacklist_version'],
            'data': {'window_title': title, 'process': 'synthetic.exe', 'large_integer': 9007199254740993,
                     'negative_zero': -0.0, 'nested': {'\ufb33': 1, '😀': 2}},
        }

    first = event(1, 'T16 — Avaliação "sintética"\t📝')
    first['hmac'] = sign(key, '0' * 64, first)
    helpers.api('POST', '/connections/' + enrolled['connection_id'] + '/events', access,
                {'events': [first]}, expected=202)

    # A consulta HTTP de eventos ainda é ExampleContract. Observar o commit real no
    # PostgreSQL isolado sem mudar backend nem usar a resposta de exemplo como prova.
    database = psycopg.connect(host='postgres', dbname=os.environ['POSTGRES_DB'],
        user=os.environ['POSTGRES_USER'], password=os.environ['POSTGRES_PASSWORD'],
        options='-c default_transaction_read_only=on', autocommit=True, row_factory=dict_row)
    require(database.execute('SHOW transaction_read_only').fetchone()['transaction_read_only'] == 'on',
            'Observador do teste precisa permanecer somente leitura')

    def events():
        return database.execute('SELECT id::text AS id, tipo_evento AS type, dados_evento AS data '
            'FROM eventos WHERE conexao_id = %s', (enrolled['connection_id'],)).fetchall()

    until = time.monotonic() + 20
    while time.monotonic() < until:
        rows = events()
        if any(row['id'] == first['id'] for row in rows):
            break
        time.sleep(.2)
    else:
        raise AssertionError('Evento assinado não foi persistido pelo consumidor real')
    require(not any(row['type'] == 'event_chain_broken' for row in rows),
            'A assinatura Rust foi considerada inválida pelo Java')
    emit('HMAC-Rust-validado-Java-apos-consumo-e-persistencia-reais')

    altered = event(2, 'Conteúdo antes da adulteração sintética')
    altered['hmac'] = sign(key, first['hmac'], altered)
    altered['data']['window_title'] = 'Conteúdo alterado depois de assinar'
    helpers.api('POST', '/connections/' + enrolled['connection_id'] + '/events', access,
                {'events': [altered]}, expected=202)
    until = time.monotonic() + 20
    while time.monotonic() < until:
        rows = events()
        if any(row['type'] == 'event_chain_broken' and row.get('data', {}).get('reason') == 'invalid_hmac'
               and row.get('data', {}).get('sequence') == 2 for row in rows):
            break
        time.sleep(.2)
    else:
        raise AssertionError('A API não sinalizou a adulteração sintética depois do transporte 202')
    emit('adulteracao-apos-assinar-gera-event_chain_broken-invalid_hmac')
    database.close()
    # Nenhuma chamada setup/save do helper: chave, tokens e eventos ficam só em memória.
    print(json.dumps({'test': 'coleta-fila-envio-do-cliente-completo', 'status': 'BLOCKED',
        'reason': 'T24-T25-nao-implementadas-nesta-issue-T16'}), flush=True)
    print(json.dumps({'test': 'consulta-HTTP-real-de-eventos', 'status': 'BLOCKED',
        'reason': 'Rota-ainda-ExampleContract-validacao-observada-no-PostgreSQL-real-somente-leitura'}), flush=True)
    print(json.dumps({'test': 'servico-de-relatorios-no-ambiente', 'status': 'BLOCKED',
        'reason': 'Repositorio-ainda-sem-aplicacao-executavel'}), flush=True)


if __name__ == '__main__':
    main()
