"""Whole calls through the speech program, with every outside party played by the test.

The plugin's end of the link, Soniox and Fish all run in the test, on loopback: no key, no
network, no model. What is checked is what the plugin relies on: the order of the messages,
what the model is asked, what is reported as said, the sound that comes back, and how a
call is ended.
"""

import asyncio
import json
import struct

import ormsgpack
import pytest
import websockets

from axon_voice.__main__ import serve
from axon_voice.link import AUDIO, JSON, Link

TOKEN = "secret-of-this-run"
FRAME = 320  # bytes: 20 ms at 8 kHz
LOUD = struct.pack("<h", 9000) * (FRAME // 2)
SILENT = bytes(FRAME)


class Soniox:
    """Hears loud sound followed by quiet as one sentence, the next from `lines`."""

    def __init__(self, lines: list[str]):
        self.lines = list(lines)
        self.config: dict | None = None
        self.headers: dict = {}

    async def serve(self, ws):
        self.headers = dict(ws.request.headers)
        self.config = json.loads(await ws.recv())
        loud = quiet = 0
        async for message in ws:
            if not isinstance(message, bytes):
                continue  # keepalive, finalize
            if max(abs(v) for (v,) in struct.iter_unpack("<h", message[: len(message) // 2 * 2])) > 1000:
                loud, quiet = loud + len(message), 0
            else:
                quiet += len(message)
            if loud >= 8000 and quiet >= 4000 and self.lines:  # 0.5 s of voice, 0.25 s of quiet
                loud = 0
                tokens = [{"text": self.lines.pop(0), "is_final": True}, {"text": "<end>", "is_final": True}]
                await ws.send(json.dumps({"tokens": tokens}))


class Fish:
    """Answers every text with a third of a second of one constant sample at its rate."""

    def __init__(self):
        self.texts: list[str] = []
        self.request: dict | None = None
        self.headers: dict = {}

    async def serve(self, ws):
        self.headers = dict(ws.request.headers)
        async for message in ws:
            event = ormsgpack.unpackb(message)
            if event["event"] == "start":
                self.request = event["request"]
            elif event["event"] == "text":
                self.texts.append(event["text"])
                rate = self.request["sample_rate"]
                await ws.send(ormsgpack.packb({"event": "audio", "audio": struct.pack("<h", 6000) * (rate // 3)}))


class Plugin:
    """The plugin's end of the link."""

    def __init__(self):
        self.link: Link | None = None
        self.connected = asyncio.Event()
        self.sound = bytearray()  # everything the program spoke
        self.pending: list[dict] = []

    async def accept(self, reader, writer):
        self.link = Link(reader, writer)
        self.connected.set()

    async def next(self, *types: str, within: float = 10) -> dict:
        """The next JSON message of one of `types`; sound on the way is kept."""

        async def wait():
            while True:
                for i, m in enumerate(self.pending):
                    if m["type"] in types:
                        return self.pending.pop(i)
                got = await self.link.recv()
                assert got is not None, f"the program left while {types} was expected"
                kind, body = got
                if kind == AUDIO:
                    self.sound += body
                else:
                    self.pending.append(body)

        return await asyncio.wait_for(wait(), within)

    async def speak(self, frame: bytes, seconds: float):
        """Sound from the phone, at the pace of a real line."""
        for _ in range(int(seconds / 0.02)):
            await self.link.send_audio(frame)
            await asyncio.sleep(0.02)

    def voiced(self) -> float:
        """Seconds of what was spoken that is not silence."""
        samples = struct.iter_unpack("<h", bytes(self.sound[: len(self.sound) // 2 * 2]))
        return sum(1 for (v,) in samples if abs(v) > 1000) / 8000


async def world(lines: list[str]):
    soniox, fish, plugin = Soniox(lines), Fish(), Plugin()
    stt = await websockets.serve(soniox.serve, "127.0.0.1", 0)
    tts = await websockets.serve(fish.serve, "127.0.0.1", 0)
    server = await asyncio.start_server(plugin.accept, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    program = asyncio.create_task(serve(port, TOKEN))
    await asyncio.wait_for(plugin.connected.wait(), 5)
    hello = await plugin.next("hello")
    assert hello == {"type": "hello", "token": TOKEN, "version": 1}
    await plugin.next("ready", within=60)

    def start(**more) -> dict:
        return {
            "type": "start",
            "call": "c1",
            "system": "You are on the phone for Mio.",
            "connected": "(The call is connected.)",
            "quiet": "(Nobody is speaking.)",
            "stt": {"key": "k-stt", "languages": ["ja", "zh-CN", "en"], "url": f"ws://127.0.0.1:{stt.sockets[0].getsockname()[1]}"},
            "tts": {"key": "k-tts", "voice": "voice-1", "url": f"ws://127.0.0.1:{tts.sockets[0].getsockname()[1]}"},
            **more,
        }

    async def close():
        plugin.link.close()
        assert await asyncio.wait_for(program, 10) == 0
        for s in (stt, tts, server):
            s.close()

    return soniox, fish, plugin, start, close


async def answer(plugin: Plugin, ask: dict, *texts: str, hangup: bool = False):
    for text in texts:
        await plugin.link.send({"type": "text", "id": ask["id"], "text": text})
    await plugin.link.send({"type": "done", "id": ask["id"], "hangup": hangup})


def test_a_call_we_answered_is_opened_heard_answered_and_ended_by_the_model():
    async def run():
        soniox, fish, plugin, start, close = await world(["Is this Mio's number?"])
        await plugin.link.send(start(speaks_first=True))

        # We answered: the model opens, knowing only that the call is connected.
        ask = await plugin.next("ask")
        assert ask["messages"] == [
            {"role": "system", "content": "You are on the phone for Mio."},
            {"role": "user", "content": "(The call is connected.)"},
        ]
        await answer(plugin, ask, "Hello, this is ", "Mio's assistant. ", "Who is calling?")
        said = await plugin.next("said")
        assert said == {"type": "said", "who": "assistant", "text": "Hello, this is Mio's assistant. Who is calling?"}
        assert plugin.voiced() > 0.3, f"{plugin.voiced():.2f} s of voice reached the line"
        assert len(plugin.sound) % 2 == 0
        # The services got the keys, the voice and the languages they were given.
        assert fish.headers["authorization"] == "Bearer k-tts"
        assert fish.request["reference_id"] == "voice-1" and fish.request["format"] == "pcm"
        assert soniox.headers["authorization"] == "Bearer k-stt"
        assert sorted(soniox.config["language_hints"]) == ["en", "ja", "zh"]
        assert (soniox.config["sample_rate"], soniox.config["audio_format"]) == (8000, "pcm_s16le")

        # The other side speaks; when they finish the model is asked with what was said.
        await plugin.speak(LOUD, 0.7)
        await plugin.speak(SILENT, 0.5)
        heard = await plugin.next("said")
        assert heard == {"type": "said", "who": "peer", "text": "Is this Mio's number?"}
        ask = await plugin.next("ask")
        assert [m["role"] for m in ask["messages"]] == ["system", "user", "assistant", "user"]
        assert ask["messages"][2]["content"] == "Hello, this is Mio's assistant. Who is calling?"
        assert ask["messages"][3]["content"] == "Is this Mio's number?"

        # The model says goodbye: its last words are spoken, then the call is ended.
        await answer(plugin, ask, "Yes. I will tell her. Goodbye.", hangup=True)
        last = await plugin.next("said")
        assert last["text"] == "Yes. I will tell her. Goodbye."
        await plugin.next("hangup")
        assert fish.texts and "".join(fish.texts).replace(" ", "").endswith("Goodbye.")

        await plugin.link.send({"type": "stop"})
        await plugin.next("stopped")
        await close()

    asyncio.run(run())


def test_a_call_we_placed_waits_for_the_other_side_and_a_quiet_line_is_given_up():
    async def run():
        soniox, fish, plugin, start, close = await world(["Sakura Dining, hello."])
        await plugin.link.send(start(first_wait=30, quiet_seconds=1, quiet_times=1))

        # They picked up: nothing is asked of the model until they have spoken.
        await plugin.speak(SILENT, 0.6)
        assert not [m for m in plugin.pending if m["type"] == "ask"]
        await plugin.speak(LOUD, 0.7)
        await plugin.speak(SILENT, 0.5)
        ask = await plugin.next("ask")
        assert ask["messages"][1:] == [{"role": "user", "content": "Sakura Dining, hello."}]

        # The model fails once: it is asked again, with the same conversation.
        await plugin.link.send({"type": "failed", "id": ask["id"], "message": "429"})
        again = await plugin.next("ask")
        assert again["id"] != ask["id"] and again["messages"] == ask["messages"]
        await answer(plugin, again, "Hello, I would like to book a table.")
        assert (await plugin.next("said", within=5))["who"] == "peer"
        assert (await plugin.next("said"))["who"] == "assistant"

        # Nobody answers: we speak into the quiet once, then give the call up.
        ask = await plugin.next("ask")
        assert ask["messages"][-1] == {"role": "user", "content": "(Nobody is speaking.)"}
        await answer(plugin, ask, "Hello? Are you there?")
        await plugin.next("hangup")
        await close()

    asyncio.run(run())


def test_a_placed_call_nobody_opens_is_opened_by_us_and_being_cut_off_cancels_the_answer():
    async def run():
        soniox, fish, plugin, start, close = await world(["Wait, who is this?"])
        await plugin.link.send(start(first_wait=0.5))
        ask = await plugin.next("ask")
        assert ask["messages"][-1] == {"role": "user", "content": "(The call is connected.)"}

        # While the answer is still being written, the other side speaks: it is not wanted.
        await plugin.link.send({"type": "text", "id": ask["id"], "text": "Hello, this is a long explanation. "})
        await plugin.speak(LOUD, 0.7)
        await plugin.speak(SILENT, 0.5)
        cancelled = await plugin.next("cancel")
        assert cancelled["id"] == ask["id"]
        ask = await plugin.next("ask")
        assert ask["messages"][-1] == {"role": "user", "content": "Wait, who is this?"}
        await close()

    asyncio.run(run())


def test_a_wrong_start_is_reported_and_the_program_stays_for_the_next_call():
    async def run():
        soniox, fish, plugin, start, close = await world([])
        broken = start()
        del broken["stt"]["key"]
        await plugin.link.send(broken)
        error = await plugin.next("error")
        assert "KeyError" in error["message"]
        await plugin.link.send({"type": "stop"})
        await plugin.next("stopped")
        await plugin.link.send(start(speaks_first=True))
        assert (await plugin.next("ask"))["id"] == 1
        await close()

    asyncio.run(run())


if __name__ == "__main__":
    raise SystemExit(pytest.main([__file__, "-x", "-q"]))
