"""Relay de teste: só no projeto isolado. Suprime basic.ack do broker, sem simular a API.

Não imprime tráfego, credenciais ou payloads AMQP. Controle publicado apenas em loopback.
"""
import asyncio
import json
import struct

drop_confirms = False
dropped = 0


async def copy_client(reader, writer):
    while chunk := await reader.read(65536):
        writer.write(chunk)
        await writer.drain()


async def copy_broker(reader, writer):
    global dropped
    while True:
        header = await reader.readexactly(7)
        kind, _channel, size = struct.unpack('!BHI', header)
        if size > 16 * 1024 * 1024:
            raise ValueError('Frame excessivo')
        payload = await reader.readexactly(size + 1)
        if drop_confirms and kind == 1 and payload[:4] == struct.pack('!HH', 60, 80):
            dropped += 1
            continue
        writer.write(header + payload)
        await writer.drain()


async def relay(reader, writer):
    upstream = None
    jobs = []
    try:
        remote, upstream = await asyncio.open_connection('rabbitmq', 5672)
        jobs = [asyncio.create_task(copy_client(reader, upstream)),
                asyncio.create_task(copy_broker(remote, writer))]
        await asyncio.wait(jobs, return_when=asyncio.FIRST_COMPLETED)
    except (OSError, ValueError, asyncio.IncompleteReadError):
        pass
    finally:
        for job in jobs:
            job.cancel()
        await asyncio.gather(*jobs, return_exceptions=True)
        writer.close()
        if upstream:
            upstream.close()


async def control(reader, writer):
    global drop_confirms
    try:
        request = await asyncio.wait_for(reader.readuntil(b'\r\n\r\n'), 5)
        path = request.split(b' ', 2)[1]
        if path == b'/drop/on':
            drop_confirms = True
        elif path == b'/drop/off':
            drop_confirms = False
        body = json.dumps({'drop_confirms': drop_confirms, 'dropped': dropped}).encode()
        writer.write(b'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ' +
                     str(len(body)).encode() + b'\r\nConnection: close\r\n\r\n' + body)
        await writer.drain()
    except (OSError, ValueError, asyncio.IncompleteReadError, asyncio.LimitOverrunError, TimeoutError):
        pass
    finally:
        writer.close()


async def main():
    broker = await asyncio.start_server(relay, '0.0.0.0', 5672)
    admin = await asyncio.start_server(control, '0.0.0.0', 8088)
    async with broker, admin:
        await asyncio.gather(broker.serve_forever(), admin.serve_forever())


asyncio.run(main())
