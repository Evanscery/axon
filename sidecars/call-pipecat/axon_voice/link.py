"""The connection to the Axon plugin that started this program.

One loopback TCP connection. Every message is one byte of kind, four bytes of length (big
endian) and the body: sound (PCM16 LE mono at 8 kHz, the format of the kernel's
`call.audio` stream) or one JSON object. The messages are listed in
plugins/call-pipecat/src/wire.rs, which is the other end.
"""

import asyncio
import json
import struct

AUDIO = 1
JSON = 2
MAX_BODY = 1 << 20


class Link:
    def __init__(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
        self._reader = reader
        self._writer = writer
        self._writing = asyncio.Lock()
        self.closed = False

    async def _write(self, kind: int, body: bytes) -> bool:
        if self.closed:
            return False
        try:
            async with self._writing:
                self._writer.write(struct.pack(">BI", kind, len(body)) + body)
                await self._writer.drain()
            return True
        except (ConnectionError, RuntimeError):
            self.closed = True
            return False

    async def send(self, message: dict) -> bool:
        return await self._write(JSON, json.dumps(message, ensure_ascii=False).encode())

    async def send_audio(self, pcm: bytes) -> bool:
        return await self._write(AUDIO, pcm)

    async def recv(self) -> tuple[int, bytes | dict] | None:
        """The next message; None when the plugin has gone."""
        try:
            kind, length = struct.unpack(">BI", await self._reader.readexactly(5))
            if length > MAX_BODY:
                raise ValueError(f"a message of {length} bytes")
            body = await self._reader.readexactly(length)
        except (asyncio.IncompleteReadError, ConnectionError, ValueError):
            self.closed = True
            return None
        return (AUDIO, body) if kind == AUDIO else (JSON, json.loads(body))

    def close(self):
        self.closed = True
        try:
            self._writer.close()
        except RuntimeError:
            pass
