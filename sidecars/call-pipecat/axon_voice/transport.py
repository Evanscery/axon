"""The call's sound, to and from the plugin, as a Pipecat transport."""

import asyncio
import time

from pipecat.frames.frames import InputAudioRawFrame, OutputAudioRawFrame, StartFrame
from pipecat.transports.base_input import BaseInputTransport
from pipecat.transports.base_output import BaseOutputTransport
from pipecat.transports.base_transport import BaseTransport, TransportParams

from axon_voice.link import Link

RATE = 8000  # of the line, both ways
# How far ahead of the clock sound is handed over. What is ahead cannot be taken back when
# the other side cuts in, so it is kept to two packets.
LEAD = 0.04


def params() -> TransportParams:
    return TransportParams(
        audio_in_enabled=True,
        audio_in_sample_rate=RATE,
        audio_out_enabled=True,
        audio_out_sample_rate=RATE,
        audio_out_10ms_chunks=2,
    )


class LinkInput(BaseInputTransport):
    def __init__(self, started: asyncio.Event, **kwargs):
        super().__init__(params(), **kwargs)
        self._started = started

    async def start(self, frame: StartFrame):
        await super().start(frame)
        await self.set_transport_ready(frame)
        self._started.set()

    async def heard(self, pcm: bytes):
        if self._started.is_set():
            await self.push_audio_frame(InputAudioRawFrame(audio=pcm, sample_rate=RATE, num_channels=1))


class LinkOutput(BaseOutputTransport):
    def __init__(self, link: Link, **kwargs):
        super().__init__(params(), **kwargs)
        self._link = link
        self._due = 0.0  # when the sound handed over so far has been played

    async def start(self, frame: StartFrame):
        await super().start(frame)
        await self.set_transport_ready(frame)

    async def write_audio_frame(self, frame: OutputAudioRawFrame) -> bool:
        if not await self._link.send_audio(frame.audio):
            return False
        now = time.monotonic()
        self._due = max(self._due, now) + len(frame.audio) / (2 * self.sample_rate)
        if (wait := self._due - now - LEAD) > 0:
            await asyncio.sleep(wait)
        return True


class LinkTransport(BaseTransport):
    def __init__(self, link: Link):
        super().__init__()
        self.started = asyncio.Event()
        self._input = LinkInput(self.started, name="line-in")
        self._output = LinkOutput(link, name="line-out")

    def input(self) -> LinkInput:
        return self._input

    def output(self) -> LinkOutput:
        return self._output
